//! Ties it together: bar click -> microphone -> speech to text -> Claude -> back to listening.

use anyhow::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use std::sync::Arc;
use std::thread;

use crate::audio::{Gate, Heard, Recorder};
use crate::claude::{Killer, Session};
use crate::lang::pick;
use crate::speaker::{self, Speaker};
use crate::stt::Stt;
use crate::ui::{self, State};

enum Job {
    Audio(Vec<f32>),
    Text(String),
    /// The owner's speech, to learn their voice from.
    Enroll(Vec<Vec<f32>>),
}

/// Speech being collected to learn the owner's voice from.
struct Enrollment {
    utterances: Vec<Vec<f32>>,
    seconds: f32,
    /// The microphone was switched on for this, so it is switched off again afterwards.
    started_recorder: bool,
}

/// Where `kissdive tell` leaves a command for the running bar.
pub fn command_path() -> std::path::PathBuf {
    std::env::temp_dir().join("kissdive").join("command.txt")
}

enum Event {
    Click,
    SpeechStarted,
    Utterance(Vec<f32>),
    /// A command that arrived as text from `kissdive tell`.
    Typed(String),
    /// "Enrol my voice" was picked from the menu.
    Enroll,
    /// "Only listen to my voice" was switched from the menu.
    OwnerOnly,
    /// A command finished; the text is what to show.
    Done(String),
    /// What was said so far is not a whole sentence; keep listening for the rest.
    Pending(String),
    Failed(String),
}

pub fn run() -> Result<()> {
    if crate::win::already_running() {
        return Ok(());
    }
    crate::tts::init_setting();
    ui::init_setting();
    speaker::init();
    // True while the answer is being read aloud; a click then only cuts the speech short.
    let speaking = Arc::new(AtomicBool::new(false));
    let stop_speech = Arc::new(AtomicBool::new(false));
    let (tx, rx) = channel::<Event>();
    let (job_tx, job_rx) = channel::<Job>();
    let killer = Killer::default();
    let busy = Arc::new(AtomicBool::new(false));
    // True from the moment speech starts until that utterance has been handed over.
    let hearing = Arc::new(AtomicBool::new(false));

    // Speech recognition and Claude run here, so the main loop stays free to take a cancel click.
    {
        let tx = tx.clone();
        let killer = killer.clone();
        let (speaking, stop_speech) = (speaking.clone(), stop_speech.clone());
        let (busy, hearing) = (busy.clone(), hearing.clone());
        thread::spawn(move || {
            let mut voice: Option<crate::tts::Voice> = None;
            let mut stt: Option<Stt> = None;
            let mut voice_model: Option<Speaker> = None;
            let mut session: Option<Session> = None;
            // What the fast path did since Claude was last asked; Claude is told with the next command.
            let mut notes: Vec<String> = Vec::new();
            // The start of a sentence that was cut off by a pause, and until when to wait for the rest.
            let mut pending: Option<(String, Instant)> = None;
            loop {
                let job = match pending.as_ref().map(|(_, deadline)| *deadline) {
                    None => match job_rx.recv() {
                        Ok(job) => job,
                        Err(_) => break,
                    },
                    Some(deadline) => match job_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                        Ok(job) => job,
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) if hearing.load(Ordering::Relaxed) => {
                            // The user is in the middle of the next piece; give them time to finish it.
                            pending = pending.map(|(text, _)| (text, Instant::now() + Duration::from_millis(500)));
                            continue;
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            // Nothing more came. Take what there is.
                            busy.store(true, Ordering::Relaxed);
                            Job::Text(pending.take().map(|(text, _)| text).unwrap_or_default())
                        }
                    },
                };
                let job = match job {
                    Job::Enroll(utterances) => {
                        let _ = tx.send(match learn_voice(&mut voice_model, &utterances) {
                            Ok(()) => Event::Done(pick("목소리를 등록했습니다. 이제 내 목소리만 듣습니다", "Your voice is learned. From now on only you are listened to").to_string()),
                            Err(e) => Event::Failed(format!("{e:#}")),
                        });
                        continue;
                    }
                    Job::Audio(samples) => {
                        if is_another_voice(&mut voice_model, &samples) {
                            // Like noise: keep waiting for the rest of a sentence if there is one.
                            let _ = tx.send(match pending.take() {
                                Some((before, _)) => {
                                    pending = Some((before.clone(), Instant::now() + WAIT_FOR_REST));
                                    Event::Pending(before)
                                }
                                None => Event::Done(pick("다른 목소리라 넘겼습니다", "Another voice, so it was skipped").to_string()),
                            });
                            continue;
                        }
                        let text = match hear(&mut stt, &samples) {
                            Ok(text) => text,
                            Err(e) => {
                                let _ = tx.send(Event::Failed(format!("{e:#}")));
                                continue;
                            }
                        };
                        if text.is_empty() {
                            // Noise. Keep waiting for the rest of a sentence if there is one.
                            let _ = tx.send(match pending.take() {
                                Some((before, _)) => {
                                    pending = Some((before.clone(), Instant::now() + WAIT_FOR_REST));
                                    Event::Pending(before)
                                }
                                None => Event::Done(String::new()),
                            });
                            continue;
                        }
                        let whole = match pending.take() {
                            Some((before, _)) => format!("{before} {text}"),
                            None => text,
                        };
                        if unfinished(&whole) {
                            pending = Some((whole.clone(), Instant::now() + WAIT_FOR_REST));
                            let _ = tx.send(Event::Pending(whole));
                            continue;
                        }
                        Job::Text(whole)
                    }
                    typed => typed,
                };
                let outcome = run_command(&mut session, &mut notes, &killer, &job);
                let _ = tx.send(match outcome {
                    Ok(outcome) => {
                        if let Some(answer) = &outcome.answer {
                            crate::overlay::show_answer(answer);
                            if crate::tts::VOICE_ON.load(Ordering::Relaxed) {
                                if voice.is_none() {
                                    voice = crate::tts::Voice::new().map_err(|e| crate::log::line(format!("kissdive: {e:#}"))).ok();
                                }
                                if let Some(voice) = &voice {
                                    stop_speech.store(false, Ordering::Relaxed);
                                    speaking.store(true, Ordering::Relaxed);
                                    ui::set_state(State::Speaking, answer);
                                    if let Err(e) = voice.say(answer, &stop_speech) {
                                        crate::log::line(format!("kissdive: {e:#}"));
                                    }
                                    // Let the room go quiet before the microphone opens again.
                                    thread::sleep(std::time::Duration::from_millis(250));
                                    speaking.store(false, Ordering::Relaxed);
                                }
                            }
                        }
                        Event::Done(outcome.shown)
                    }
                    Err(e) => {
                        // Start a fresh Claude next time; this one may be dead or mid-command.
                        killer.kill();
                        session = None;
                        notes.clear();
                        Event::Failed(format!("{e:#}"))
                    }
                });
            }
        });
    }

    {
        let tx = tx.clone();
        let busy = busy.clone();
        thread::spawn(move || {
            let mut recorder: Option<Recorder> = None;
            let mut cancelled = false;
            let mut enrolling: Option<Enrollment> = None;
            for event in rx {
                match event {
                    Event::Click if speaking.load(Ordering::Relaxed) => {
                        stop_speech.store(true, Ordering::Relaxed);
                    }
                    Event::Click if busy.load(Ordering::Relaxed) => {
                        crate::overlay::clear();
                        cancelled = true;
                        killer.kill();
                    }
                    Event::Click if enrolling.is_some() => {
                        if enrolling.take().is_some_and(|e| e.started_recorder) {
                            recorder = None;
                        }
                        ui::set_state(listening_or_idle(&recorder), pick("목소리 등록을 그만뒀습니다", "Stopped learning your voice"));
                    }
                    Event::Click if recorder.is_some() => {
                        crate::overlay::clear();
                        recorder = None;
                        ui::set_state(State::Idle, "");
                    }
                    Event::Click => match start_recorder(&tx, &busy, &speaking) {
                        Ok(r) => {
                            recorder = Some(r);
                            ui::set_state(State::Listening, "");
                        }
                        Err(e) => {
                            crate::log::line(format!("kissdive: {e:#}"));
                            ui::set_state(State::Error, &format!("{e:#}"));
                        }
                    },
                    // Someone started talking over the answer: stop talking and listen.
                    Event::SpeechStarted if speaking.load(Ordering::Relaxed) => {
                        hearing.store(true, Ordering::Relaxed);
                        crate::log::line("kissdive: interrupted while speaking".to_string());
                        stop_speech.store(true, Ordering::Relaxed);
                        ui::set_state(State::Hearing, "");
                    }
                    Event::SpeechStarted => {
                        hearing.store(true, Ordering::Relaxed);
                        ui::set_state(State::Hearing, "");
                    }
                    Event::Pending(text) => {
                        busy.store(false, Ordering::Relaxed);
                        ui::set_state(listening_or_idle(&recorder), &format!("{text} …"));
                    }
                    Event::Enroll if busy.load(Ordering::Relaxed) || enrolling.is_some() => {}
                    Event::Enroll => {
                        let started_recorder = recorder.is_none();
                        if started_recorder {
                            match start_recorder(&tx, &busy, &speaking) {
                                Ok(r) => recorder = Some(r),
                                Err(e) => {
                                    crate::log::line(format!("kissdive: {e:#}"));
                                    ui::set_state(State::Error, &format!("{e:#}"));
                                    continue;
                                }
                            }
                        }
                        enrolling = Some(Enrollment { utterances: Vec::new(), seconds: 0.0, started_recorder });
                        crate::log::line("kissdive: enrolling the owner's voice".to_string());
                        ui::set_state(State::Listening, &enroll_caption(0.0));
                    }
                    Event::OwnerOnly if !speaker::enrolled() => {
                        // There is no voice to tell apart yet; learn it first.
                        let _ = tx.send(Event::Enroll);
                    }
                    Event::OwnerOnly => {
                        let on = !speaker::owner_only();
                        match speaker::set_owner_only(on) {
                            Ok(()) => {
                                crate::log::line(format!("kissdive: owner's voice only: {on}"));
                                let caption = if on {
                                    pick("이제 내 목소리만 듣습니다", "Only your voice is listened to now")
                                } else {
                                    pick("이제 모든 목소리를 듣습니다", "Every voice is listened to now")
                                };
                                ui::set_state(listening_or_idle(&recorder), caption);
                            }
                            Err(e) => {
                                crate::log::line(format!("kissdive: {e:#}"));
                                ui::set_state(State::Error, &format!("{e:#}"));
                            }
                        }
                    }
                    Event::Utterance(samples) if enrolling.is_some() => {
                        hearing.store(false, Ordering::Relaxed);
                        let Some(mut enrollment) = enrolling.take() else {
                            continue;
                        };
                        enrollment.seconds += samples.len() as f32 / crate::audio::WHISPER_RATE as f32;
                        enrollment.utterances.push(samples);
                        if enrollment.seconds < speaker::ENROLL_SECONDS {
                            ui::set_state(State::Listening, &enroll_caption(enrollment.seconds));
                            enrolling = Some(enrollment);
                            continue;
                        }
                        if enrollment.started_recorder {
                            recorder = None;
                        }
                        busy.store(true, Ordering::Relaxed);
                        cancelled = false;
                        ui::set_state(State::Working, pick("목소리를 익히는 중…", "Learning your voice…"));
                        let _ = job_tx.send(Job::Enroll(enrollment.utterances));
                    }
                    Event::Utterance(samples) => {
                        hearing.store(false, Ordering::Relaxed);
                        busy.store(true, Ordering::Relaxed);
                        cancelled = false;
                        // Old drawings would get into the screenshots Claude takes next.
                        crate::overlay::clear();
                        ui::set_state(State::Transcribing, "");
                        let _ = job_tx.send(Job::Audio(samples));
                    }
                    Event::Typed(_) if busy.load(Ordering::Relaxed) => {}
                    Event::Typed(text) => {
                        busy.store(true, Ordering::Relaxed);
                        cancelled = false;
                        crate::overlay::clear();
                        ui::set_state(State::Working, &text);
                        let _ = job_tx.send(Job::Text(text));
                    }
                    Event::Done(text) => {
                        busy.store(false, Ordering::Relaxed);
                        crate::log::line(format!("kissdive: {text}"));
                        ui::set_state(listening_or_idle(&recorder), &text);
                    }
                    Event::Failed(text) => {
                        busy.store(false, Ordering::Relaxed);
                        if cancelled {
                            crate::log::line(format!("kissdive: cancelled"));
                            ui::set_state(listening_or_idle(&recorder), pick("중단했습니다", "Cancelled"));
                        } else {
                            crate::log::line(format!("kissdive: {text}"));
                            ui::set_state(State::Error, &text);
                        }
                    }
                }
            }
        });
    }

    // First run: fetch the speech model straight away, and say so if Claude Code is missing,
    // instead of leaving both to be discovered at the first command.
    thread::spawn(|| {
        if !crate::stt::model_path().exists() {
            crate::log::line("kissdive: downloading the speech model".to_string());
            ui::set_state(State::Loading, pick("음성 모델 받는 중 (약 1.1GB, 처음 한 번만)", "Getting the speech model (about 1.1 GB, once)"));
            match crate::stt::ensure_model(&|done, total| {
                ui::set_state(State::Loading, &crate::stt::download_caption(done, total));
            }) {
                Ok(_) => ui::set_state(State::Idle, pick("준비됐습니다", "Ready")),
                Err(e) => {
                    crate::log::line(format!("kissdive: {e:#}"));
                    ui::set_state(State::Error, &format!("{e:#}"));
                    return;
                }
            }
        }
        if !crate::claude::installed() {
            crate::log::line("kissdive: Claude Code was not found".to_string());
            ui::set_state(State::Error, pick("Claude Code가 필요합니다", "Claude Code is needed"));
            crate::overlay::show_answer(pick(
                "Claude Code를 찾지 못했습니다. claude.com/claude-code 에서 설치하고 로그인한 뒤 KissDive를 다시 실행해 주세요. 단순 명령(엔터, 복사, 앱 열기)은 지금도 됩니다.",
                "Claude Code was not found. Install it from claude.com/claude-code, log in, then start KissDive again. Simple commands (enter, copy, opening an app) work even now.",
            ));
        }
    });

    // Commands typed with `kissdive tell` come in through a file.
    {
        let tx = tx.clone();
        let _ = std::fs::remove_file(command_path());
        thread::spawn(move || loop {
            thread::sleep(std::time::Duration::from_millis(150));
            if let Ok(text) = std::fs::read_to_string(command_path()) {
                let _ = std::fs::remove_file(command_path());
                let text = text.trim().to_string();
                if !text.is_empty() && tx.send(Event::Typed(text)).is_err() {
                    return;
                }
            }
        });
    }

    crate::log::line(format!("kissdive: started, language {}. Click the bar or the tray icon to start listening.", crate::lang::code()));
    {
        let tx = tx.clone();
        ui::on_choice(move |choice| {
            let _ = match choice {
                ui::Choice::EnrollVoice => tx.send(Event::Enroll),
                ui::Choice::ToggleOwnerOnly => tx.send(Event::OwnerOnly),
                ui::Choice::ToggleLanguage => {
                    let new = crate::lang::toggle();
                    crate::log::line(format!("kissdive: language {new:?}"));
                    // Paints the bar again, now in the new language.
                    ui::set_state(ui::state(), pick("이제 한국어로 듣고 답합니다", "Listening and answering in English now"));
                    Ok(())
                }
                // The platform's menu carries the others out itself.
                _ => Ok(()),
            };
        });
    }
    ui::run(move || {
        let _ = tx.send(Event::Click);
    })
}

/// How long to wait for the rest of a sentence that was cut off by a pause.
const WAIT_FOR_REST: Duration = Duration::from_millis(2500);

/// True when what was heard does not read as a whole sentence yet. Whisper closes a finished
/// sentence with a mark, so text without one ("오르카 인풋에", "클릭하는") is usually a piece of a
/// longer sentence. Short commands the fast path knows ("엔터") are whole as they are.
fn unfinished(text: &str) -> bool {
    let text = text.trim();
    !text.ends_with(['.', '?', '!', '。', '？', '！']) && crate::fast::match_command(text).is_none()
}

/// The words on the bar while the owner's voice is being collected.
fn enroll_caption(seconds: f32) -> String {
    let goal = speaker::ENROLL_SECONDS;
    if seconds <= 0.0 {
        pick(
            format!("목소리 등록: 평소 말투로 아무 말이나 {goal:.0}초쯤 해 주세요"),
            format!("Learning your voice: say anything, the way you usually talk, for about {goal:.0} s"),
        )
    } else {
        pick(
            format!("목소리 등록 중 {:.0} / {goal:.0}초 · 계속 말해 주세요", seconds.min(goal)),
            format!("Learning your voice {:.0} / {goal:.0} s · keep talking", seconds.min(goal)),
        )
    }
}

/// Load the voice model on first use, showing the download on the bar.
fn voice_model(model: &mut Option<Speaker>) -> Result<&Speaker> {
    if model.is_none() {
        *model = Some(Speaker::load(&|done, total| {
            ui::set_state(State::Loading, &speaker::download_caption(done, total));
        })?);
    }
    model.as_ref().ok_or_else(|| anyhow::anyhow!("the voice model is not loaded"))
}

fn learn_voice(model: &mut Option<Speaker>, utterances: &[Vec<f32>]) -> Result<()> {
    voice_model(model)?.enroll(utterances)?;
    crate::log::line(format!("kissdive: enrolled the owner's voice from {} utterances", utterances.len()));
    Ok(())
}

/// True when only the owner is listened to and this is someone else. When the voice cannot be
/// checked (the model would not load), the utterance is let through rather than lost.
fn is_another_voice(model: &mut Option<Speaker>, samples: &[f32]) -> bool {
    if !speaker::owner_only() {
        return false;
    }
    match voice_model(model) {
        Ok(model) => {
            let verdict = model.check(samples);
            crate::log::line(format!("kissdive: voice {verdict:?}"));
            verdict.is_other()
        }
        Err(e) => {
            crate::log::line(format!("kissdive: voice not checked: {e:#}"));
            false
        }
    }
}

/// Put before a command while answers are switched off.
const ACT_ONLY: &str = "(Answers are switched off: the user wants actions only. Do what is asked with the \
tools and write nothing: no explanation, no report, no question back. If it is unclear, do the most \
likely thing; if it cannot be done or is only a question, do nothing, though pointing at the screen \
with draw is still fine. End your turn with the single word ok.)";

/// What a finished command leaves behind.
struct Outcome {
    /// One line for the bar.
    shown: String,
    /// Claude's answer, shown in the panel on the screen.
    answer: Option<String>,
}

fn listening_or_idle(recorder: &Option<Recorder>) -> State {
    if recorder.is_some() { State::Listening } else { State::Idle }
}

fn start_recorder(
    tx: &Sender<Event>,
    busy: &Arc<AtomicBool>,
    speaking: &Arc<AtomicBool>,
) -> Result<Recorder> {
    let tx = tx.clone();
    let (busy, speaking) = (busy.clone(), speaking.clone());
    let gate = move || {
        if speaking.load(Ordering::Relaxed) {
            Gate::Strict
        } else if busy.load(Ordering::Relaxed) {
            Gate::Closed
        } else {
            Gate::Open
        }
    };
    Recorder::start(gate, None, move |heard| {
        let _ = tx.send(match heard {
            Heard::Started => Event::SpeechStarted,
            Heard::Utterance(samples) => Event::Utterance(samples),
        });
    })
}

fn run_command(
    session: &mut Option<Session>,
    notes: &mut Vec<String>,
    killer: &Killer,
    job: &Job,
) -> Result<Outcome> {
    let text = match job {
        Job::Text(text) => {
            crate::log::line(format!("kissdive: command \"{text}\""));
            text.clone()
        }
        // Spoken pieces are turned into text before they get here.
        Job::Audio(_) | Job::Enroll(_) => String::new(),
    };
    if text.is_empty() {
        return Ok(Outcome { shown: String::new(), answer: None });
    }

    if let Some(action) = crate::fast::match_command(&text) {
        let started = std::time::Instant::now();
        let shown = crate::fast::run(&action)?;
        crate::log::line(format!("kissdive: fast {action:?} ({} ms)", started.elapsed().as_millis()));
        notes.push(format!("\"{text}\" -> {shown}"));
        if notes.len() > 8 {
            notes.remove(0);
        }
        return Ok(Outcome { shown: format!("{text} {shown}"), answer: None });
    }

    ui::set_state(State::Working, &text);
    if session.is_none() {
        *session = Some(Session::spawn(killer)?);
    }
    let started = std::time::Instant::now();
    let said = text.clone();
    let mut message = if notes.is_empty() {
        text.clone()
    } else {
        format!(
            "(Already done for the user since your last turn, directly, without you: {}. Do not repeat these.)\n\n{text}",
            notes.join("; ")
        )
    };
    // The language can change between two commands as well.
    static WAS_ENGLISH: AtomicBool = AtomicBool::new(false);
    let english = crate::lang::lang() == crate::lang::Lang::En;
    if english {
        message = format!("(The user's language is set to English: answer in English.)\n\n{message}");
    } else if WAS_ENGLISH.load(Ordering::Relaxed) {
        message = format!("(The user's language is set to Korean again: answer in Korean.)\n\n{message}");
    }
    WAS_ENGLISH.store(english, Ordering::Relaxed);
    // The setting can change between two commands, so Claude is told with each one.
    static WAS_QUIET: AtomicBool = AtomicBool::new(false);
    let quiet = !ui::ANSWERS_ON.load(Ordering::Relaxed);
    if quiet {
        message = format!("{ACT_ONLY}\n\n{message}");
    } else if WAS_QUIET.load(Ordering::Relaxed) {
        message = format!("(Answers are switched on again: answer as usual.)\n\n{message}");
    }
    WAS_QUIET.store(quiet, Ordering::Relaxed);
    notes.clear();
    let answer = session.as_mut().unwrap().ask(&message, |tool| {
        crate::log::line(format!("kissdive:   tool {tool}"));
        ui::set_state(State::Working, &format!("{said} → {tool}"));
    })?;
    crate::log::line(format!("kissdive: done in {} ms", started.elapsed().as_millis()));
    if quiet {
        // Whatever Claude wrote anyway is dropped: the bar only shows what was asked.
        return Ok(Outcome { shown: text, answer: None });
    }
    Ok(Outcome { shown: answer.clone(), answer: Some(answer) })
}

fn hear(stt: &mut Option<Stt>, samples: &[f32]) -> Result<String> {
    if stt.is_none() {
        crate::stt::ensure_model(&|done, total| {
            ui::set_state(State::Loading, &crate::stt::download_caption(done, total));
        })?;
        ui::set_state(State::Loading, pick("음성 모델 불러오는 중", "Loading the speech model"));
        *stt = Some(Stt::load()?);
        ui::set_state(State::Transcribing, "");
    }
    let started = std::time::Instant::now();
    let text = stt.as_ref().unwrap().transcribe(samples)?;
    crate::log::line(format!("kissdive: heard \"{text}\" ({} ms)", started.elapsed().as_millis()));
    keep_recording(samples, &text);
    Ok(text)
}

/// Keep the last recordings and what was made of them, to find out why something was misheard.
fn keep_recording(samples: &[f32], text: &str) {
    use std::io::Write;
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = crate::platform::data_dir().join("heard");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    // Thirty slots, reused in a circle.
    let n = COUNT.fetch_add(1, Ordering::Relaxed) % 30;
    let _ = crate::audio::write_wav(&dir.join(format!("{n:02}.wav")), samples, crate::audio::WHISPER_RATE);
    if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("heard.log")) {
        let _ = writeln!(log, "{n:02}.wav\t{text}");
    }
}

#[cfg(test)]
mod tests {
    use super::unfinished;

    #[test]
    fn pieces_of_a_sentence_wait_for_the_rest() {
        for text in ["이제", "오르카 인풋에", "클릭하는", "음, 이제 좀"] {
            assert!(unfinished(text), "{text}");
        }
    }

    #[test]
    fn whole_sentences_and_known_short_commands_go_ahead() {
        for text in ["오르카 앱을 포커스 맞춰주세요.", "이게 뭐야?", "엔터", "계산기 열어줘", "창 닫아"] {
            assert!(!unfinished(text), "{text}");
        }
    }
}
