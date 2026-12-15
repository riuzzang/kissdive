// No console window. Text modes below attach to the terminal they were started from.
#![windows_subsystem = "windows"]

mod audio;
mod claude;
mod coords;
mod daemon;
mod echo;
mod fast;
mod input;
mod log;
mod mcp;
mod overlay;
mod screen;
mod stt;
mod tray;
mod tts;
mod ui;
mod win;

use anyhow::Result;

fn main() -> Result<()> {
    win::init_dpi();
    let mode = std::env::args().nth(1).unwrap_or_default();
    if !matches!(mode.as_str(), "" | "mcp") {
        win::attach_parent_console();
    }
    match mode.as_str() {
        "mcp" => mcp::serve(),
        // Check the speech model on a recording: kissdive stt file.wav (16 kHz mono 16-bit).
        "stt" => {
            let path = std::env::args().nth(2).unwrap_or_default();
            let bytes = std::fs::read(&path)?;
            let samples: Vec<f32> = bytes
                .get(44..)
                .unwrap_or_default()
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                .collect();
            let stt = stt::Stt::load()?;
            let started = std::time::Instant::now();
            println!("{}", stt.transcribe(&samples)?);
            eprintln!("{} ms", started.elapsed().as_millis());
            Ok(())
        }
        // Run one command given as text, without the microphone: kissdive say "계산기 열어줘".
        "say" => {
            let text = std::env::args().skip(2).collect::<Vec<_>>().join(" ");
            let killer = claude::Killer::default();
            let mut session = claude::Session::spawn(&killer)?;
            let answer = session.ask(&text, |tool| eprintln!("tool {tool}"));
            killer.kill();
            let answer = answer?;
            // If the bar is running, it shows this in its panel.
            let _ = overlay::publish_answer(&answer);
            println!("{answer}");
            Ok(())
        }
        // Hand a typed command to the bar that is already running: kissdive tell "계산기 열어줘".
        "tell" => {
            let text = std::env::args().skip(2).collect::<Vec<_>>().join(" ");
            let path = daemon::command_path();
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(path, text)?;
            Ok(())
        }
        // Try the voice on its own: kissdive speak "안녕하세요".
        "speak" => {
            let text = std::env::args().skip(2).collect::<Vec<_>>().join(" ");
            tts::Voice::new()?.say(&text, &std::sync::atomic::AtomicBool::new(false))
        }
        // Measure how well the PC's own sound is kept out of the microphone:
        // kissdive echotest "말할 문장". Speaks the sentence through the speakers while recording.
        "echotest" => echo_test(&std::env::args().skip(2).collect::<Vec<_>>().join(" ")),
        "" => daemon::run(),
        _ => {
            eprintln!("usage: kissdive [mcp | stt <file.wav> | say <text> | tell <text> | speak <text> | echotest <text>]");
            Ok(())
        }
    }
}

fn echo_test(text: &str) -> Result<()> {
    use audio::{Cutter, Gate, Heard, Recorder, WHISPER_RATE};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Seen {
        raw: Vec<f32>,
        clean: Vec<f32>,
        raw_utterances: Vec<Vec<f32>>,
        clean_utterances: Vec<Vec<f32>>,
    }
    let seen = Arc::new(Mutex::new(Seen::default()));
    let (tap_seen, heard_seen) = (seen.clone(), seen.clone());
    // The same speech detector, run on the untouched microphone sound for comparison.
    let mut raw_cutter = Cutter::new(WHISPER_RATE);
    let recorder = Recorder::start(
        || Gate::Open,
        Some(Box::new(move |raw, clean| {
            let mut seen = tap_seen.lock().unwrap();
            seen.raw.extend_from_slice(raw);
            seen.clean.extend_from_slice(clean);
            for s in raw {
                if let Some(Heard::Utterance(u)) = raw_cutter.push(*s) {
                    seen.raw_utterances.push(u);
                }
            }
        })),
        move |heard| {
            if let Heard::Utterance(u) = heard {
                heard_seen.lock().unwrap().clean_utterances.push(u);
            }
        },
    )?;

    let wait = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    wait(1500);
    let from = seen.lock().unwrap().raw.len();
    tts::Voice::new()?.say(text, &std::sync::atomic::AtomicBool::new(false))?;
    let to = seen.lock().unwrap().raw.len();
    wait(2500);
    drop(recorder);

    let seen = seen.lock().unwrap();
    let rms = |x: &[f32]| (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt();
    let db = |x: f32| 20.0 * x.max(1e-9).log10();
    // The cleaned sound runs a little behind, so compare over the same stretch shifted by the delay.
    let shift = echo::FRAME * 8;
    let (raw, clean) = (&seen.raw[from..to], &seen.clean[(from + shift).min(seen.clean.len())..(to + shift).min(seen.clean.len())]);
    println!("while the PC was speaking ({:.1} s):", raw.len() as f32 / WHISPER_RATE as f32);
    println!("  microphone as heard : {:6.1} dB", db(rms(raw)));
    println!("  PC sound removed    : {:6.1} dB  ({:.1} dB quieter)", db(rms(clean)), db(rms(raw)) - db(rms(clean)));
    println!("  quiet room before   : {:6.1} dB", db(rms(&seen.raw[..from])));

    let dir = std::env::temp_dir().join("kissdive");
    std::fs::create_dir_all(&dir)?;
    audio::write_wav(&dir.join("echotest_raw.wav"), &seen.raw, WHISPER_RATE)?;
    audio::write_wav(&dir.join("echotest_clean.wav"), &seen.clean, WHISPER_RATE)?;
    println!("recordings: {}", dir.join("echotest_*.wav").display());

    let stt = stt::Stt::load()?;
    for (name, utterances) in [("as heard", &seen.raw_utterances), ("PC sound removed", &seen.clean_utterances)] {
        println!("taken as speech, {name}: {} time(s)", utterances.len());
        for u in utterances.iter() {
            println!("    would have been heard as: \"{}\"", stt.transcribe(u)?);
        }
    }
    Ok(())
}
