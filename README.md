<img src="assets/icon.png" width="96" alt="The KissDive icon: a red kiss mark">

# KissDive

**Talk to your Windows PC. It does what you say, and draws the answer on your screen when you ask.**

Speech is recognised on your own GPU with Whisper. For anything that needs eyes or judgement,
[Claude Code](https://claude.com/claude-code) looks at the screen and works the mouse and keyboard.
No API key: it uses the Claude Code you already have installed and logged in.

[한국어 README](README.ko.md)

![KissDive opening the calculator, working out 12 × 3, then circling the divide button when asked where it is](docs/demo.gif)

<sub>Unedited apart from a 1.3× speed-up. The four commands ("open the calculator", "work out 12 × 3", "where is the divide button?", "close it") were typed in with `kissdive tell` so the recording needs no sound; spoken commands take the same path once recognised. Yes, it mis-clicks once, notices, and redoes it.</sub>

> **Status: early.** Built in an evening, Windows only, and it speaks **Korean and English** only. It works on the author's machine. Expect rough edges.

> **macOS support has only just started.** It builds on an Apple Silicon Mac, and typed commands, reading and
> operating the screen, drawing on the screen and speech recognition have been checked there. Listening through the
> microphone and echo cancelling have not been tuned in real use yet. See [Using it on macOS](#using-it-on-macos).
> What follows describes Windows unless it says otherwise.

## What it does

- **A bar at the top of the screen.** Click it and talk. Click again to stop.
- **Simple commands run at once, without the model.** "엔터", "복사", "창 닫아", "계산기 열어줘",
  "소리 키워줘", "안녕하세요라고 입력해줘" are matched by rule and done right after they are heard.
- **Everything else goes to Claude Code.** "크롬에서 두 번째 탭 닫고 유튜브에서 고양이 검색해줘"
  — it reads the window's controls, takes a screenshot if it has to, then clicks and types.
- **Ask, and it points.** "저장 버튼 어디 있어?" gets boxes, arrows and labels drawn over the real
  screen, with the answer in a panel. Clicks pass straight through the drawing.
- **It talks back.** Answers are spoken as well as shown, it remembers what was said before ("no, the
  other one"), and when a request is unclear it asks instead of guessing.
- **It knows its own voice from yours.** The PC's own sound (a video, music, KissDive talking) is
  cancelled out of the microphone, so it does not take a YouTube video for a command, and you can
  talk over it to interrupt.
- **You can always see the pointer.** A kiss mark follows the mouse so you can watch what it is doing.
- **Click the bar while it works to stop it.**

## How it works

```
microphone ─► cut into utterances ─► Whisper large-v3 (local, GPU)
                                          │ text
                         ┌────────────────┴────────────────┐
                    rule matches?                       anything else
                         │                                  │
                 press keys / launch app          Claude Code, headless, one
                 / type the text                  long-lived session
                                                            │ MCP (stdio)
                                              kissdive's own tools: ui_tree,
                                              screenshot, click, type_text,
                                              press_key, scroll, sequence,
                                              list_windows, focus_window,
                                              launch_app, draw
```

One Rust binary does all of it. Run plainly, it is the bar. Started as `kissdive mcp` by Claude Code,
it is the MCP server that gives Claude its eyes and hands.

Two things keep it quick:

- Claude is told to read the window's UI Automation tree first (names and positions of controls, as
  text) and to take a screenshot only when that is not enough.
- Claude Code is started with kissdive's own short system prompt and none of your settings, plugins
  or skills, which cut about a third off each command in testing.

Rough timings on an RTX 5060 Ti: speech recognition 0.4–1.5 s, a rule command is done right after
that, a command through Claude takes 2–6 s, a multi-step one longer.

## Install

There is no ready-made download yet, so for now you build it yourself.

1. Install Claude Code and log in ([how](#connecting-claude-code)).
2. Build the program: [Windows](#build-from-source), [macOS](#using-it-on-macos).
3. Run it ([how](#run)).

On the first run the bar shows the speech model downloading (about 1.1 GB, once). After that, click the
bar and talk.

- You need a graphics card with Vulkan support (any recent NVIDIA, AMD or Intel one). Without it the
  speech recognition falls back to the CPU and is far too slow.
- Nothing is installed into Windows. To remove it, delete the build folder and `%LOCALAPPDATA%\kissdive`.

## Connecting Claude Code

KissDive has no connection settings of its own. It starts the `claude` command by itself and uses
whatever account that is logged in with, so all there is to do is install Claude Code and log in once.

1. **Install it.** In PowerShell (no administrator rights needed):
   ```powershell
   irm https://claude.ai/install.ps1 | iex
   ```
   or `winget install Anthropic.ClaudeCode`, or `npm install -g @anthropic-ai/claude-code@latest`.
2. **Log in.** Open a new terminal, run `claude`, and finish the login in the browser that opens.
   A Claude Pro, Max, Team or Enterprise subscription works, and so does a Claude Console (API billing)
   account. The free claude.ai plan cannot use Claude Code.
3. **Check it.** `claude --version` should print a version number. If the command is not found, open a
   new terminal; if it still is not, run `claude doctor` or see the
   [install troubleshooting page](https://code.claude.com/docs/en/troubleshoot-install).
4. **Start KissDive** (or quit and start it again if it was already running).

Things to know:

- **Commands count against that account**, like any other Claude Code use.
- **If `ANTHROPIC_API_KEY` is set on your PC, Claude Code uses that key** instead of your subscription,
  and KissDive's commands are billed to it. Remove the variable if that is not what you want.
- Simple commands that never reach Claude (Enter, copy, open an app, dictation) work without any of this.
- When Claude Code is missing, KissDive says so on the screen at start-up.

Official instructions: [setup](https://code.claude.com/docs/en/setup),
[authentication](https://code.claude.com/docs/en/authentication).

## Requirements

- Windows 10 or 11, a microphone
- A GPU with Vulkan support (without one Whisper runs on the CPU and is far too slow)
- Claude Code installed and logged in ([how](#connecting-claude-code))

## Build from source

You need [Rust](https://rustup.rs), CMake, LLVM (for libclang) and the Vulkan SDK:

```powershell
winget install Kitware.CMake LLVM.LLVM KhronosGroup.VulkanSDK
```

Open a new terminal afterwards so the new environment variables are picked up.

```powershell
git clone https://github.com/riuzzang/kissdive.git
cd kissdive
cargo build --release --target-dir C:\skv
```

`--target-dir` with a short path matters: the Whisper Vulkan build nests folders deep enough to hit
Windows' 260 character path limit when built under a normal project folder. If bindgen cannot find
libclang, set `LIBCLANG_PATH` to `C:\Program Files\LLVM\bin`.

`tools\package.ps1` builds the release and packs it into a zip under `dist`, to copy to another PC.
A program packed this way is not code-signed, so Windows warns about it on that PC ("Windows protected
your PC"); choose *More info* → *Run anyway*.

## Using it on macOS

You need an Apple Silicon Mac, macOS 14.2 or later, and Claude Code installed and logged in.

```sh
brew install cmake          # Rust from https://rustup.rs
git clone https://github.com/riuzzang/kissdive.git
cd kissdive
sh tools/package.sh         # dist/KissDive.app and dist/KissDive-…-macos-arm64.zip
open dist/KissDive.app
```

On first run macOS asks for three permissions. Switch KissDive on under *System Settings → Privacy & Security*.

| Permission | Used for |
|---|---|
| Microphone | hearing spoken commands |
| Accessibility | reading a window's elements, moving the mouse and keyboard |
| Screen & System Audio Recording | screenshots, removing the Mac's own sound from the microphone |

What differs from Windows:

- Speech recognition runs on Metal instead of Vulkan. Nothing extra to install.
- The bar sits just under the menu bar, and a ◉ icon in the menu bar takes the place of the tray icon.
- Rule commands such as "복사" and "창 닫아" press the Mac's shortcuts (⌘C, ⌘W …), and "계산기", "메모장",
  "탐색기" open Calculator, TextEdit and Finder. "사파리", "파인더" and "시스템 설정" are understood too.
- The default voice is the Korean voice that comes with macOS (Yuna).
- The model, the log and the recent recordings are in `~/Library/Application Support/kissdive`.
- Without a certificate `tools/package.sh` signs ad hoc, and macOS then asks for the permissions again after
  every rebuild. If your keychain has a signing certificate, name it in `KISSDIVE_SIGN_IDENTITY`.
- Run straight from a terminal (`dist/KissDive.app/Contents/MacOS/KissDive say "계산기 열어줘"`), the
  permissions have to be given to that terminal app, not to KissDive.

## Speech model

KissDive downloads its model by itself on the first run. To use another one, or to fetch it by hand,
put a Whisper model in ggml format into `%LOCALAPPDATA%\kissdive\models`:

```powershell
mkdir $env:LOCALAPPDATA\kissdive\models
curl.exe -L -o $env:LOCALAPPDATA\kissdive\models\ggml-large-v3-q5_0.bin `
  https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-q5_0.bin
```

That is about 1.1 GB. `ggml-large-v3-turbo-q5_0.bin` (about 570 MB) also works and is faster, but it
mishears short Korean phrases more often.

## Run

```powershell
C:\skv\release\kissdive.exe
```

A bar appears at the top centre of the screen.

| Do this | What happens |
|---|---|
| Click the bar | Starts listening. Speak; a short pause ends the command. |
| Hold the bar and drag | Moves it. It stays on the screen and comes back to the same place next time. |
| Click while it is listening | Stops listening. |
| Click while it is working | Stops the running command. |
| Click, or start talking, while it is speaking | Cuts the speech short. |
| Right-click the bar or the tray icon | Menu: listen, hide the bar, answers on/off, voice on/off, Korean/English, open the log, quit. |
| Click the tray icon | Same as clicking the bar. |

The first command is slow (the model loads and Claude Code starts). After that the session stays up.

Other ways to run the same binary:

```powershell
kissdive tell "계산기 열어줘"    # type a command to the bar that is already running
kissdive say "계산기 열어줘"     # one command as text on its own, no bar, no microphone
kissdive stt recording.wav       # test recognition on a 16 kHz mono 16-bit WAV
```

### Settings

KissDive is set up with environment variables. Every one is optional.

To set one for good, run `setx` in a terminal, then quit KissDive from its menu and start it again
(a program only sees variables that existed when it started):

```powershell
setx KISSDIVE_VOICE off
setx ELEVENLABS_API_KEY_FILE "C:\Users\you\elevenlabs.env"
```

To remove one: `reg delete HKCU\Environment /v KISSDIVE_VOICE /f`, or use *Edit environment variables
for your account* in the Start menu, which also lists what is set. To try a value just once, set it in
the terminal you start KissDive from: `$env:KISSDIVE_VOICE = "off"; .\KissDive.exe`.

For the ElevenLabs key, prefer `ELEVENLABS_API_KEY_FILE` (the path of a file that holds the key) over
`ELEVENLABS_API_KEY` (the key itself): that way the key sits in one file you control and not in
your Windows settings. The file is either the key alone on one line, or a `.env` file with a line
`ELEVENLABS_API_KEY=...`. Never put a key in a file you commit or share.

| Environment variable | Meaning | Default |
|---|---|---|
| `KISSDIVE_MODEL` | Claude model used for commands | `claude-haiku-5-5` |
| `KISSDIVE_MODEL_PATH` | Full path to a Whisper ggml model | best one found in the models folder |
| `KISSDIVE_LANG` | `ko` or `en`: the language it listens in, answers in and shows (see below) | the computer's language |
| `KISSDIVE_ANSWERS` | `off` to start with answers turned off: it only acts (see below) | on |
| `KISSDIVE_VOICE` | `off` to start with spoken answers turned off (quicker, see below) | on |
| `KISSDIVE_AEC` | `off` to stop cancelling the PC's own sound from the microphone | on |
| `KISSDIVE_MIN_LEVEL_DB` | Speech quieter than this is ignored; lower it if you speak softly and are not heard | `-31` |
| `ELEVENLABS_API_KEY` | Speak with an ElevenLabs voice instead of the Windows one | not set |
| `ELEVENLABS_API_KEY_FILE` | A file holding that key (the bare key, or a `.env` with `ELEVENLABS_API_KEY=`) | not set |
| `KISSDIVE_VOICE_ID` | Which ElevenLabs voice | a Korean female voice |
| `KISSDIVE_TTS_MODEL` | Which ElevenLabs model | `eleven_flash_v2_5` |

### Language

KissDive works in Korean or English: what it listens for, the quick commands, Claude's answers, the
voice that reads them, and the words on the bar and in the menu all follow the one setting.

- It starts in Korean when the computer is set to Korean, in English otherwise.
- Switch from the menu ("English로 바꾸기" / "한국어로 바꾸기 (Korean)"). The choice is remembered.
- `KISSDIVE_LANG=ko` or `KISSDIVE_LANG=en` overrides both.

Speech is recognised in the language that is switched on, so English spoken while it is set to Korean
comes out wrong, and the other way round. The quick commands themselves are understood in both
("엔터", "Enter", "계산기 열어줘", "Open the calculator", "Type hello world").

In English the built-in voice is the computer's English one. With an ElevenLabs key the same voice
reads both languages; set `KISSDIVE_VOICE_ID` if you want a different one for English.

### Voice

Out of the box answers are spoken by the Korean or English voice that ships with Windows; nothing leaves the PC.
Set `ELEVENLABS_API_KEY` for a natural voice: the answer text is then sent to ElevenLabs and uses
your ElevenLabs credits. If the request fails, the Windows voice speaks instead.

**Turning spoken answers off makes it quicker.** With the voice on, each answer is fetched (with
ElevenLabs) and then read out before the next command is taken, which adds the length of the sentence
to every turn. With it off (tray menu, or `KISSDIVE_VOICE=off`) the answer only appears in the panel
and KissDive is ready for the next command at once.

**Turning answers off makes it act without a word.** With "답변 끄기 (행동만)" in the menu, or
`KISSDIVE_ANSWERS=off`, nothing is said, shown in the answer panel or asked back: KissDive does what
it is told and the bar shows the command it carried out. When a command is unclear it does the most
likely thing instead of asking, and a plain question gets no reply, so switch answers back on to ask
something.

### Only my voice

Pick **내 목소리 등록** (enrol my voice) from the menu and talk for about 15 seconds, saying anything in your usual
way. From then on speech that is not the enrolled voice (someone next to you, a voice in a video) is not taken as
a command. **내 목소리만 듣기 끄기** switches it off, **내 목소리 다시 등록** learns the voice again.

- The first enrolment downloads a voice model once (about 25 MB). The comparing all happens on this computer.
- The enrolled voice is kept as a list of numbers in `voice.json` in the data folder. No recording is kept.
- Speech shorter than half a second cannot be told apart and is let through.
- If your own speech keeps being dropped, lower `KISSDIVE_VOICE_MATCH` (default `0.35`); if other people get
  through, raise it. The log has a score for every utterance, like `voice Owner(0.53)`.
- Commands typed with `kissdive tell` are not checked.
- `kissdive enroll a.wav b.wav` enrols from recordings, and `kissdive voice a.wav b.wav` shows how alike
  recordings are (16 kHz mono 16-bit WAV).

### Echo cancelling

KissDive records what the PC is playing (WASAPI loopback) and removes it from the microphone signal
with WebRTC's echo canceller. In a test on the author's desk its own speech came back through the
microphone 28 dB quieter after cancelling. Loud speakers or an echoing room leave more behind; a
headset avoids the problem altogether. `KISSDIVE_AEC=off` turns it off.
`kissdive echotest "some sentence"` measures it on your machine.

## Read this before you use it

kissdive gives a language model your mouse and keyboard. That is the point, and it is also the risk.

- **It can do anything you can do by clicking and typing.** Claude is told not to delete, send,
  buy or change settings unless you clearly asked, but that is an instruction, not a lock. There are
  no confirmation prompts yet.
- **What is on your screen is sent to Anthropic** when Claude takes a screenshot or reads a window's
  controls, under your Claude account. Do not use it with things on screen you would not paste into
  Claude yourself.
- **Text on the screen could try to steer it** (prompt injection from a web page, a mail, a chat).
  Claude is told to treat screen text as content only. Do not rely on that alone.
- **Your speech stays on your machine.** Recognition is local. What was recognised and what was done
  is written to `%LOCALAPPDATA%\kissdive\kissdive.log`. The last 30 utterances are kept as
  WAV files with their transcripts in `%LOCALAPPDATA%\kissdive\heard` so mishearings can be
  diagnosed; delete that folder whenever you like.
- **Commands use your Claude plan's usage**, like any other Claude Code session.
- Windows that run as administrator, and UAC prompts, cannot be controlled from a normal process.

## Known limits

- Only Korean and English. One language at a time: it does not follow you when you switch mid-sentence.
- Several screens on Windows: it works on the screen with the window in front, and can look at another
  one when needed. This was written and tested with one screen only; on a Mac the drawing still shows
  on the main screen only.
- Apps that expose little to UI Automation (many Electron apps) need screenshots, which is slower
  and less exact.
- A pause in the middle of a sentence can split it into two commands.
- Other people talking near the microphone are still heard as commands; only the PC's own sound is removed.

## Roadmap

- Confirmation before risky actions, a global stop hotkey, an action log
- Fewer round trips: screen context sent with the command, several actions per tool call
- Smarter end-of-speech detection
- A wake word
- More languages, a config file

## Layout

| File | What it holds |
|---|---|
| `src/daemon.rs` | The loop: click, listen, recognise, rule or Claude, show the result |
| `src/audio.rs` | Microphone capture and cutting speech into utterances |
| `src/echo.rs` | Loopback capture and echo cancelling |
| `src/stt.rs` | Whisper |
| `src/fast.rs` | The rule list for commands that skip the model |
| `src/claude.rs` | The headless Claude Code session and its system prompt |
| `src/mcp.rs` | The MCP server and tool definitions |
| `src/win.rs`, `src/input.rs`, `src/screen.rs`, `src/coords.rs` | Windows, UI tree, mouse and keyboard, screenshots, coordinate conversion |
| `src/ui.rs`, `src/tray.rs`, `src/overlay.rs` | The bar, the tray icon and menu, the kiss mark by the pointer, and drawing on the screen |
| `src/tts.rs`, `src/log.rs` | Spoken answers, the log file |

Tests: `cargo test --release --target-dir C:\skv`
