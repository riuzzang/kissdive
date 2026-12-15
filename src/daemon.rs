//! Ties it together: bar click -> microphone -> speech to text -> Claude -> back to listening.

use anyhow::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use std::sync::Arc;
use std::thread;

use crate::audio::{Gate, Heard, Recorder};
use crate::claude::{Killer, Session};
use crate::stt::Stt;
use crate::ui::{self, State};

enum Job {
    Audio(Vec<f32>),
    Text(String),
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
                    Job::Audio(samples) => {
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
                            ui::set_state(listening_or_idle(&recorder), "중단했습니다");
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
            ui::set_state(State::Loading, "음성 모델 받는 중 (약 1.1GB, 처음 한 번만)");
            match crate::stt::ensure_model(&|done, total| {
                ui::set_state(State::Loading, &crate::stt::download_caption(done, total));
            }) {
                Ok(_) => ui::set_state(State::Idle, "준비됐습니다"),
                Err(e) => {
                    crate::log::line(format!("kissdive: {e:#}"));
                    ui::set_state(State::Error, &format!("{e:#}"));
                    return;
                }
            }
        }
        if !crate::claude::installed() {
            crate::log::line("kissdive: Claude Code was not found".to_string());
            ui::set_state(State::Error, "Claude Code가 필요합니다");
            crate::overlay::show_answer(
                "Claude Code를 찾지 못했습니다. claude.com/claude-code 에서 설치하고 로그인한 뒤 KissDive를 다시 실행해 주세요. 단순 명령(엔터, 복사, 앱 열기)은 지금도 됩니다.",
            );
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

    crate::log::line(format!("kissdive: 시작했습니다. 막대나 트레이 아이콘을 클릭하면 듣기 시작합니다."));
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
        Job::Audio(_) => String::new(),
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
    let message = if notes.is_empty() {
        text.clone()
    } else {
        format!(
            "(Already done for the user since your last turn, directly, without you: {}. Do not repeat these.)\n\n{text}",
            notes.join("; ")
        )
    };
    notes.clear();
    let answer = session.as_mut().unwrap().ask(&message, |tool| {
        crate::log::line(format!("kissdive:   tool {tool}"));
        ui::set_state(State::Working, &format!("{said} → {tool}"));
    })?;
    crate::log::line(format!("kissdive: done in {} ms", started.elapsed().as_millis()));
    Ok(Outcome { shown: answer.clone(), answer: Some(answer) })
}

fn hear(stt: &mut Option<Stt>, samples: &[f32]) -> Result<String> {
    if stt.is_none() {
        crate::stt::ensure_model(&|done, total| {
            ui::set_state(State::Loading, &crate::stt::download_caption(done, total));
        })?;
        ui::set_state(State::Loading, "음성 모델 불러오는 중");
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
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    let dir = std::path::Path::new(&base).join("kissdive").join("heard");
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
