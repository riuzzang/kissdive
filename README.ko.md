<img src="assets/icon.png" width="96" alt="The KissDive icon: a red kiss mark">

# KissDive

**윈도우 PC에 말로 시키세요. 시킨 일을 하고, 물어보면 화면 위에 직접 그려서 답합니다.**

음성 인식은 내 그래픽카드에서 Whisper로 돌립니다. 화면을 보고 판단해야 하는 일은
[Claude Code](https://claude.com/claude-code)가 화면을 보고 마우스와 키보드를 움직입니다.
API 키는 필요 없습니다. 이미 설치해서 로그인해 둔 Claude Code를 그대로 씁니다.

[English README](README.md)

![계산기를 열고 12 × 3을 계산한 뒤, 나누기 버튼이 어디 있냐는 질문에 원을 그려 답하는 모습](docs/demo.gif)

<sub>1.3배속 외에는 편집하지 않았습니다. 명령 네 개("계산기 열어줘", "계산기에서 12 곱하기 3 계산해줘", "나누기 버튼이 어디 있어?", "계산기 닫아줘")는 소리 없이 녹화하려고 `kissdive tell`로 글자로 넣었습니다. 음성 명령도 인식된 뒤에는 같은 길을 탑니다. 중간에 한 번 잘못 누르고, 알아채서 다시 계산합니다.</sub>

> **상태: 초기 버전.** 하루 저녁에 만들었고, 윈도우 전용이며, 언어는 **한국어와 영어**만 됩니다.
> 만든 사람의 PC에서 동작을 확인한 수준이라 거친 부분이 있습니다.

> **macOS 지원은 막 시작한 단계입니다.** Apple Silicon Mac에서 빌드되고 글자 명령, 화면 읽기와 조작,
> 화면에 그리기, 음성 인식까지 확인했습니다. 마이크로 듣기와 에코 제거는 아직 실제로 써 보며 다듬지 못했습니다.
> [macOS에서 쓰기](#macos에서-쓰기)를 보세요. 아래 설명은 따로 적지 않으면 윈도우 기준입니다.

## 하는 일

- **화면 위 가운데 막대.** 클릭하고 말하면 됩니다. 다시 클릭하면 멈춥니다.
- **단순한 명령은 모델 없이 바로 실행.** "엔터", "복사", "창 닫아", "계산기 열어줘", "소리 키워줘",
  "안녕하세요라고 입력해줘" 같은 말은 규칙으로 알아듣고 인식 직후 실행합니다.
- **나머지는 Claude Code가 처리.** "크롬에서 두 번째 탭 닫고 유튜브에서 고양이 검색해줘"라고 하면
  창의 요소를 읽고, 필요하면 스크린샷을 찍은 뒤 클릭하고 입력합니다.
- **물어보면 짚어 줍니다.** "저장 버튼 어디 있어?"라고 물으면 실제 화면 위에 상자, 화살표, 이름표를
  그리고 답변을 패널에 띄웁니다. 그림 위에서도 클릭은 그대로 통과합니다.
- **말로 대답합니다.** 답을 화면에 띄우면서 소리로도 읽어 주고, 앞에서 한 말을 기억하며("아니 그거 말고"),
  요청이 모호하면 추측하지 않고 되묻습니다.
- **자기 소리와 사람 목소리를 구분합니다.** PC에서 나는 소리(영상, 음악, KissDive의 목소리)를 마이크 소리에서
  지워서, 유튜브 영상의 말을 명령으로 듣지 않고, 말하는 도중에 끼어들어 끊을 수 있습니다.
- **포인터가 항상 보입니다.** 마우스를 따라다니는 키스 마크가 있어 무엇을 하는지 눈으로 볼 수 있습니다.
- **실행 중에 막대를 클릭하면 중단됩니다.**

## 동작 구조

```
마이크 ─► 말 단위로 자르기 ─► Whisper large-v3 (로컬, GPU)
                                   │ 글자
                    ┌──────────────┴──────────────┐
               규칙에 맞음                      그 밖의 모든 말
                    │                             │
          키 누르기 / 앱 열기              Claude Code (화면 없이 실행,
          / 글자 입력                      세션 하나를 계속 유지)
                                                  │ MCP (stdio)
                                      kissdive가 제공하는 도구: ui_tree,
                                      screenshot, click, type_text,
                                      press_key, scroll, sequence,
                                      list_windows, focus_window,
                                      launch_app, draw
```

Rust 실행 파일 하나가 전부 합니다. 그냥 실행하면 막대가 되고, Claude Code가 `kissdive mcp`로
띄우면 Claude에게 눈과 손을 주는 MCP 서버가 됩니다.

빠르게 하려고 한 일은 두 가지입니다.

- Claude가 먼저 창의 UI 요소 목록(버튼 이름과 위치, 글자로 된 정보)을 읽고, 그것으로 부족할 때만
  스크린샷을 찍게 했습니다.
- Claude Code를 kissdive 전용의 짧은 지침만으로 띄우고, 사용자 설정·플러그인·스킬은 싣지 않습니다.
  시험에서 명령당 시간이 3분의 1쯤 줄었습니다.

RTX 5060 Ti 기준 대략의 시간: 음성 인식 0.4~1.5초, 규칙 명령은 그 직후 실행, Claude를 거치는
명령은 2~6초, 여러 단계 명령은 더 걸립니다.

## 설치

받아서 바로 실행하는 파일은 아직 없습니다. 지금은 직접 빌드해야 합니다.

1. Claude Code를 설치하고 로그인합니다 ([방법](#claude-code-연결)).
2. 프로그램을 빌드합니다: [윈도우](#소스에서-빌드), [macOS](#macos에서-쓰기).
3. 실행합니다 ([방법](#실행)).

처음 실행하면 막대에 음성 모델을 받는 진행률이 표시됩니다 (약 1.1GB, 한 번만). 끝나면 막대를 클릭하고 말하면 됩니다.

- Vulkan을 지원하는 그래픽카드가 필요합니다 (최근의 NVIDIA, AMD, Intel 그래픽이면 됩니다). 없으면 음성 인식이
  CPU로 돌아서 쓸 수 없을 만큼 느립니다.
- 윈도우에 설치되는 것은 없습니다. 지우려면 빌드 폴더와 `%LOCALAPPDATA%\kissdive`를 삭제하면 됩니다.

## Claude Code 연결

KissDive에는 따로 연결 설정이 없습니다. KissDive가 `claude` 명령을 스스로 띄우고 거기에 로그인된 계정을 그대로
쓰므로, Claude Code를 설치하고 한 번 로그인해 두는 것이 전부입니다.

1. **설치합니다.** PowerShell에서 (관리자 권한 필요 없음):
   ```powershell
   irm https://claude.ai/install.ps1 | iex
   ```
   또는 `winget install Anthropic.ClaudeCode`, 또는 `npm install -g @anthropic-ai/claude-code@latest`.
2. **로그인합니다.** 새 터미널을 열고 `claude`를 실행한 뒤, 열리는 브라우저에서 로그인을 마칩니다.
   Claude Pro, Max, Team, Enterprise 구독이면 되고, Claude Console(API 과금) 계정도 됩니다.
   무료 claude.ai 요금제로는 Claude Code를 쓸 수 없습니다.
3. **확인합니다.** `claude --version`을 실행해 버전 번호가 나오면 됩니다. 명령을 찾지 못하면 새 터미널을 열어 보고,
   그래도 안 되면 `claude doctor`를 실행하거나
   [설치 문제 해결 문서](https://code.claude.com/docs/en/troubleshoot-install)를 보세요.
4. **KissDive를 실행합니다** (이미 실행 중이었다면 종료했다가 다시 실행).

알아 둘 점:

- **명령은 그 계정의 사용량을 씁니다.** 다른 Claude Code 사용과 같습니다.
- **PC에 `ANTHROPIC_API_KEY`가 설정돼 있으면 Claude Code가 구독 대신 그 키를 씁니다.** 그러면 KissDive의 명령도
  그 키로 과금됩니다. 원하지 않으면 그 환경 변수를 지우세요.
- Claude까지 가지 않는 단순 명령(엔터, 복사, 앱 열기, 받아쓰기)은 이 설정 없이도 됩니다.
- Claude Code가 없으면 KissDive가 시작할 때 화면에 알려 줍니다.

공식 안내: [설치](https://code.claude.com/docs/en/setup), [인증](https://code.claude.com/docs/en/authentication).

## 필요한 것

- 윈도우 10 또는 11, 마이크
- Vulkan을 지원하는 그래픽카드 (없으면 Whisper가 CPU로 돌아서 쓸 수 없을 만큼 느립니다)
- Claude Code 설치와 로그인 ([방법](#claude-code-연결))

## 소스에서 빌드

[Rust](https://rustup.rs), CMake, LLVM(libclang), Vulkan SDK가 필요합니다.

```powershell
winget install Kitware.CMake LLVM.LLVM KhronosGroup.VulkanSDK
```

설치 뒤에는 새 터미널을 열어야 새 환경 변수가 적용됩니다.

```powershell
git clone https://github.com/riuzzang/kissdive.git
cd kissdive
cargo build --release --target-dir C:\skv
```

`--target-dir`에 짧은 경로를 주는 것이 중요합니다. Whisper의 Vulkan 빌드는 폴더가 깊게 만들어져서,
보통의 프로젝트 폴더 아래에서 빌드하면 윈도우의 260자 경로 제한에 걸립니다. bindgen이 libclang을
못 찾으면 `LIBCLANG_PATH`를 `C:\Program Files\LLVM\bin`으로 지정하세요.

`tools\package.ps1`은 릴리스를 빌드하고 `dist` 폴더에 zip으로 묶습니다. 다른 PC로 옮길 때 씁니다.
이렇게 묶은 프로그램은 코드 서명이 없어서 그 PC에서 윈도우가 경고를 띄웁니다 ("Windows의 PC 보호").
*추가 정보* → *실행*을 누르면 됩니다.

## macOS에서 쓰기

Apple Silicon Mac, macOS 14.2 이상, 그리고 Claude Code 설치와 로그인이 필요합니다.

```sh
brew install cmake          # Rust는 https://rustup.rs
git clone https://github.com/riuzzang/kissdive.git
cd kissdive
sh tools/package.sh         # dist/KissDive.app 과 dist/KissDive-…-macos-arm64.zip
open dist/KissDive.app
```

처음 실행하면 macOS가 세 가지 권한을 묻습니다. *시스템 설정 → 개인정보 보호 및 보안*에서 KissDive를 켜면 됩니다.

| 권한 | 쓰는 곳 |
|---|---|
| 마이크 | 음성 명령 듣기 |
| 손쉬운 사용 | 창의 요소 읽기, 마우스와 키보드 조작 |
| 화면 및 시스템 오디오 녹음 | 스크린샷, Mac에서 나는 소리를 마이크 소리에서 지우기 |

윈도우와 다른 점:

- 음성 인식은 Vulkan 대신 Metal로 돕니다. 따로 설치할 것이 없습니다.
- 막대는 메뉴 막대 바로 아래에 뜨고, 트레이 아이콘 대신 메뉴 막대에 ◉ 아이콘이 생깁니다.
- "복사", "창 닫아" 같은 규칙 명령은 Mac의 단축키(⌘C, ⌘W …)로 실행되고, "계산기", "메모장", "탐색기"는
  계산기, 텍스트 편집기, Finder를 엽니다. "사파리", "파인더", "시스템 설정"도 알아듣습니다.
- 기본 목소리는 macOS의 한국어 음성(유나)입니다.
- 모델, 기록, 최근 발화는 `~/Library/Application Support/kissdive`에 있습니다.
- `tools/package.sh`는 인증서가 없으면 임시 서명을 합니다. 이 경우 다시 빌드할 때마다 macOS가 권한을 다시
  묻습니다. 키체인에 서명 인증서가 있으면 `KISSDIVE_SIGN_IDENTITY`로 지정하세요.
- 터미널에서 `dist/KissDive.app/Contents/MacOS/KissDive say "계산기 열어줘"`처럼 직접 실행하면 권한은
  KissDive가 아니라 그 터미널 앱에 주어야 합니다.

## 음성 모델

KissDive는 처음 실행할 때 모델을 스스로 받습니다. 다른 모델을 쓰거나 직접 받으려면 ggml 형식의 Whisper 모델을
`%LOCALAPPDATA%\kissdive\models`에 넣습니다.

```powershell
mkdir $env:LOCALAPPDATA\kissdive\models
curl.exe -L -o $env:LOCALAPPDATA\kissdive\models\ggml-large-v3-q5_0.bin `
  https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-q5_0.bin
```

약 1.1GB입니다. `ggml-large-v3-turbo-q5_0.bin`(약 570MB)도 쓸 수 있고 더 빠르지만, 짧은 한국어
명령을 더 자주 잘못 알아듣습니다.

## 실행

```powershell
C:\skv\release\kissdive.exe
```

화면 위 가운데에 막대가 나타납니다.

| 동작 | 결과 |
|---|---|
| 막대 클릭 | 듣기 시작. 말하고 잠깐 쉬면 명령이 넘어갑니다. |
| 막대를 누른 채 끌기 | 막대를 옮깁니다. 화면 밖으로는 나가지 않고, 다음 실행 때 같은 자리에 뜹니다. |
| 듣는 중에 클릭 | 듣기를 멈춥니다. |
| 실행 중에 클릭 | 실행 중인 명령을 중단합니다. |
| 말하는 중에 클릭하거나 말을 시작 | 말을 끊습니다. |
| 막대나 트레이 아이콘 오른쪽 클릭 | 메뉴: 듣기, 막대 숨기기, 답변 켜기/끄기, 음성 답변 켜기/끄기, 한국어/영어 전환, 기록 파일 열기, 종료 |
| 트레이 아이콘 클릭 | 막대 클릭과 같습니다. |

첫 명령은 느립니다(모델을 불러오고 Claude Code를 띄웁니다). 그 뒤로는 세션이 유지됩니다.

같은 실행 파일의 다른 쓰임:

```powershell
kissdive tell "계산기 열어줘"    # 이미 떠 있는 막대에 글자로 명령 보내기
kissdive say "계산기 열어줘"     # 막대와 마이크 없이 글자 명령 하나만 실행
kissdive stt recording.wav       # 16kHz 모노 16비트 WAV로 음성 인식 시험
```

### 설정

KissDive는 환경 변수로 설정합니다. 전부 선택 사항입니다.

계속 적용되게 하려면 터미널에서 `setx`를 실행한 뒤, 메뉴에서 KissDive를 종료하고 다시 실행합니다
(프로그램은 시작할 때 있던 환경 변수만 봅니다).

```powershell
setx KISSDIVE_VOICE off
setx ELEVENLABS_API_KEY_FILE "C:\Users\you\elevenlabs.env"
```

지우려면 `reg delete HKCU\Environment /v KISSDIVE_VOICE /f`를 실행하거나, 시작 메뉴에서 *계정의 환경 변수 편집*을
열면 됩니다. 거기서 지금 설정된 값도 볼 수 있습니다. 한 번만 시험하려면 KissDive를 실행하는 터미널에서 지정합니다:
`$env:KISSDIVE_VOICE = "off"; .\KissDive.exe`.

ElevenLabs 키는 `ELEVENLABS_API_KEY`(키 자체)보다 `ELEVENLABS_API_KEY_FILE`(키가 든 파일의 경로)을 권합니다.
키가 내가 관리하는 파일 하나에만 있고 윈도우 설정에는 들어가지 않습니다. 파일은 키만 한 줄로 적거나,
`ELEVENLABS_API_KEY=...` 줄이 있는 `.env` 파일이면 됩니다. 커밋하거나 공유하는 파일에는 키를 넣지 마세요.

| 환경 변수 | 뜻 | 기본값 |
|---|---|---|
| `KISSDIVE_MODEL` | 명령 처리에 쓰는 Claude 모델 | `claude-haiku-5-5` |
| `KISSDIVE_MODEL_PATH` | Whisper ggml 모델의 전체 경로 | 모델 폴더에서 찾은 가장 좋은 것 |
| `KISSDIVE_LANG` | `ko` 또는 `en`: 듣고, 답하고, 화면에 보여 주는 언어 (아래 참고) | 컴퓨터의 언어 |
| `KISSDIVE_ANSWERS` | `off`면 답변을 끈 채로 시작: 행동만 함 (아래 참고) | 켜짐 |
| `KISSDIVE_VOICE` | `off`면 음성 답변을 끈 채로 시작 (더 빠름, 아래 참고) | 켜짐 |
| `KISSDIVE_AEC` | `off`면 PC 소리를 마이크에서 지우지 않음 | 켜짐 |
| `KISSDIVE_MIN_LEVEL_DB` | 이보다 작은 말소리는 무시. 작게 말해서 안 들리면 값을 낮춤 | `-31` |
| `ELEVENLABS_API_KEY` | 윈도우 음성 대신 ElevenLabs 음성으로 말하기 | 없음 |
| `ELEVENLABS_API_KEY_FILE` | 그 키가 들어 있는 파일 (키만 있거나, `ELEVENLABS_API_KEY=`가 있는 `.env`) | 없음 |
| `KISSDIVE_VOICE_ID` | 사용할 ElevenLabs 음성 | 한국어 여성 음성 |
| `KISSDIVE_TTS_MODEL` | 사용할 ElevenLabs 모델 | `eleven_flash_v2_5` |

### 언어

KissDive는 한국어 또는 영어로 동작합니다. 알아듣는 말, 빠른 명령, Claude의 답변, 답을 읽는 목소리,
막대와 메뉴의 글자가 모두 이 설정 하나를 따릅니다.

- 컴퓨터가 한국어로 설정돼 있으면 한국어로, 아니면 영어로 시작합니다.
- 메뉴에서 바꿉니다 ("English로 바꾸기" / "한국어로 바꾸기 (Korean)"). 고른 언어는 기억됩니다.
- `KISSDIVE_LANG=ko` 또는 `KISSDIVE_LANG=en`으로 실행하면 위 두 가지보다 우선합니다.

음성은 켜져 있는 언어로 인식합니다. 한국어로 설정된 상태에서 영어로 말하면 엉뚱하게 받아쓰고, 반대도
마찬가지입니다. 빠른 명령 자체는 두 언어 모두 알아듣습니다 ("엔터", "Enter", "계산기 열어줘",
"Open the calculator", "Type hello world").

영어일 때 기본 목소리는 컴퓨터의 영어 음성입니다. ElevenLabs 키가 있으면 같은 목소리가 두 언어를 모두
읽습니다. 영어에 다른 목소리를 쓰려면 `KISSDIVE_VOICE_ID`를 지정하세요.

### 목소리

기본은 윈도우에 들어 있는 한국어 또는 영어 음성으로 답을 읽으며, PC 밖으로 나가는 것이 없습니다.
`ELEVENLABS_API_KEY`를 설정하면 자연스러운 음성으로 말합니다. 이때 답변 문장이 ElevenLabs로 전송되고
내 ElevenLabs 크레딧을 씁니다. 요청이 실패하면 윈도우 음성으로 대신 말합니다.

**음성 답변을 끄면 더 빨라집니다.** 음성이 켜져 있으면 답변마다 소리를 받아 오고(ElevenLabs) 끝까지 읽은 뒤에
다음 명령을 받기 때문에, 매번 그 문장을 읽는 시간만큼 더 걸립니다. 끄면(트레이 메뉴 또는 `KISSDIVE_VOICE=off`)
답변은 화면 패널에만 뜨고 곧바로 다음 명령을 받습니다.

**답변을 끄면 말없이 행동만 합니다.** 메뉴의 "답변 끄기 (행동만)" 또는 `KISSDIVE_ANSWERS=off`로 끄면
소리로도, 답변 패널로도 답하지 않고 되묻지도 않습니다. 시킨 일만 하고, 막대에는 처리한 명령이 표시됩니다.
말이 모호하면 묻는 대신 가장 그럴듯한 쪽으로 하고, 단순한 질문에는 답이 없습니다. 무언가 물어보려면
답변을 다시 켜세요.

### 내 목소리만 듣기

메뉴에서 **내 목소리 등록**을 고르고 평소 말투로 아무 말이나 15초쯤 하면 목소리를 익힙니다. 그 뒤로는 등록한
목소리가 아닌 말(옆 사람, 영상 속 목소리)은 명령으로 받지 않고 넘깁니다. **내 목소리만 듣기 끄기**로 끌 수 있고,
**내 목소리 다시 등록**으로 새로 익힐 수 있습니다.

- 처음 등록할 때 목소리 구분 모델(약 25MB)을 한 번 받습니다. 비교는 전부 이 컴퓨터 안에서 합니다.
- 등록한 목소리는 데이터 폴더의 `voice.json`에 숫자 목록으로 저장됩니다. 녹음 자체는 남기지 않습니다.
- 0.5초보다 짧은 말은 누구 목소리인지 가릴 수 없어 그대로 통과시킵니다.
- 내 말이 자꾸 걸러지면 `KISSDIVE_VOICE_MATCH`를 낮추고(기본 `0.35`), 남의 말이 통과하면 높입니다.
  기록 파일에 발화마다 `voice Owner(0.53)`처럼 점수가 남습니다.
- `kissdive tell`로 넣는 글자 명령은 검사하지 않습니다.
- `kissdive enroll a.wav b.wav`로 녹음 파일에서 등록할 수 있고, `kissdive voice a.wav b.wav`로 녹음끼리
  얼마나 닮았는지 볼 수 있습니다 (16kHz 모노 16비트 WAV).

### 에코 제거

KissDive는 PC가 재생 중인 소리를 따로 받아서(WASAPI 루프백) WebRTC의 에코 제거기로 마이크 소리에서 지웁니다.
만든 사람의 책상에서 시험했을 때, 자기 목소리가 마이크로 되돌아온 소리가 제거 후 28dB 작아졌습니다.
스피커 음량이 크거나 방 울림이 심하면 더 많이 남고, 헤드셋을 쓰면 문제 자체가 없습니다.
`KISSDIVE_AEC=off`로 끌 수 있고, `kissdive echotest "아무 문장"`으로 내 PC에서 직접 잴 수 있습니다.

## 쓰기 전에 꼭 읽어 주세요

kissdive는 언어 모델에게 내 마우스와 키보드를 줍니다. 그것이 목적이고, 동시에 위험입니다.

- **클릭과 입력으로 할 수 있는 일은 무엇이든 할 수 있습니다.** 분명히 시키지 않으면 삭제, 전송,
  구매, 설정 변경을 하지 말라고 Claude에게 일러 두었지만, 그것은 지침이지 잠금장치가 아닙니다.
  실행 전 확인 절차는 아직 없습니다.
- **화면 내용이 Anthropic으로 전송됩니다.** Claude가 스크린샷을 찍거나 창의 요소를 읽을 때,
  내 Claude 계정으로 보내집니다. Claude에 직접 붙여넣지 않을 내용이 화면에 있을 때는 쓰지 마세요.
- **화면 속 글자가 Claude를 조종하려 들 수 있습니다** (웹페이지, 메일, 채팅을 통한 프롬프트 주입).
  화면의 글자는 내용으로만 취급하라고 일러 두었지만 그것만 믿지는 마세요.
- **음성은 PC 밖으로 나가지 않습니다.** 인식은 로컬에서 합니다. 인식된 문장과 한 일은
  `%LOCALAPPDATA%\kissdive\kissdive.log`에 기록됩니다. 잘못 알아들은 원인을 찾을 수 있도록
  최근 30개 발화를 WAV 파일과 인식 결과로 `%LOCALAPPDATA%\kissdive\heard`에 남깁니다. 언제든
  그 폴더를 지워도 됩니다.
- **명령은 내 Claude 요금제의 사용량을 씁니다.** 다른 Claude Code 세션과 같습니다.
- 관리자 권한으로 실행된 창과 UAC 확인 창은 일반 프로세스에서 조작할 수 없습니다.

## 알려진 한계

- 한국어와 영어만 됩니다. 한 번에 한 언어만 듣기 때문에, 말하는 도중에 언어를 바꾸면 따라가지 못합니다.
- 윈도우에서 모니터가 여러 대면 앞에 있는 창이 놓인 화면에서 일하고, 필요하면 다른 화면도 봅니다.
  모니터 한 대로만 만들고 시험했습니다. 맥에서는 그리기가 아직 주 화면에만 나옵니다.
- UI 요소 정보를 거의 주지 않는 앱(Electron 앱 다수)은 스크린샷으로 봐야 해서 느리고 덜 정확합니다.
- 문장 중간에 쉬면 명령이 둘로 나뉠 수 있습니다.
- 마이크 근처에서 다른 사람이 하는 말은 여전히 명령으로 듣습니다. 지우는 것은 PC에서 나는 소리뿐입니다.

## 앞으로 할 일

- 위험한 동작 전 확인, 어디서든 통하는 중단 단축키, 동작 기록
- 왕복 줄이기: 명령과 함께 화면 정보 보내기, 도구 호출 한 번에 여러 동작
- 말이 끝났는지 더 똑똑하게 판단하기
- 호출어
- 다른 언어, 설정 파일

## 파일 구성

| 파일 | 내용 |
|---|---|
| `src/daemon.rs` | 전체 흐름: 클릭, 듣기, 인식, 규칙 또는 Claude, 결과 표시 |
| `src/audio.rs` | 마이크 녹음과 말 단위로 자르기 |
| `src/echo.rs` | 재생음 받아 오기와 에코 제거 |
| `src/stt.rs` | Whisper |
| `src/fast.rs` | 모델을 거치지 않는 명령의 규칙 목록 |
| `src/claude.rs` | 화면 없이 띄우는 Claude Code 세션과 지침 |
| `src/mcp.rs` | MCP 서버와 도구 정의 |
| `src/win.rs`, `src/input.rs`, `src/screen.rs`, `src/coords.rs` | 창, UI 요소, 마우스·키보드, 스크린샷, 좌표 변환 |
| `src/ui.rs`, `src/tray.rs`, `src/overlay.rs` | 막대, 트레이 아이콘과 메뉴, 포인터 옆 키스 마크, 화면에 그리기 |
| `src/tts.rs`, `src/log.rs` | 음성 답변, 기록 파일 |

테스트: `cargo test --release --target-dir C:\skv`
