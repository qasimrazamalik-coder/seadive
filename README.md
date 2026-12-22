<p align="center"><img src="assets/seadive-banner.png" alt="SeaDive: the computer-use agent that goes deeper" width="100%"></p>

<p align="center"><b>A fast, local-first computer-use agent in Rust.</b><br>
Any model on your own GPU or through an API · Windows, macOS, Linux and Android · MCP and HTTP · voice · one 10 MB binary</p>

---

Tell SeaDive what you want, by typing or speaking. It looks at your screen, clicks and types, drives your browser by page element, runs commands, writes code and files, checks what changed, and keeps going until the job is done. It stops only when you say so. Saved passwords, PINs and one-time codes come from an encrypted vault that the model never sees, and payments and destructive commands ask you first.

<p align="center"><img src="assets/screenshot-desktop.png" alt="The SeaDive app: a task, the commands it ran and the live screen" width="92%"></p>

> **Status: v0.7.** Tested end to end on Linux (X11 and Wayland/Sway) and with real Chrome. The Windows build runs under Wine: capture, clicks, typing, windows, files and the vault work there, but it has not been checked on a real Windows PC yet. The macOS build and Android control have not run on real hardware. Reports from `seadive doctor` are very welcome. See [Limits](#limits).

## Install

**Windows** (PowerShell, no admin):

```powershell
irm https://raw.githubusercontent.com/qasimrazamalik-coder/seadive/main/install.ps1 | iex
```

**macOS and Linux:**

```sh
curl -fsSL https://raw.githubusercontent.com/qasimrazamalik-coder/seadive/main/install.sh | sh
```

The installers download a release when one exists and otherwise build from source with Rust. To wire SeaDive into your AI tools at the same time, set `SEADIVE_CONNECT` first, for example `$env:SEADIVE_CONNECT="claude-code,codex"` or `SEADIVE_CONNECT=claude-code,codex`.

**Install on another drive.** Set `SEADIVE_DIR` before installing, e.g. `$env:SEADIVE_DIR="D:\SeaDive"`. The program goes to `D:\SeaDive\bin`. All data goes to `D:\SeaDive\data`: settings, vault, memory, schedules, the audit log and the browser profile. For a portable copy, put an empty file named `portable` next to `seadive.exe`, and it keeps everything in a `data` folder beside it.

From source: `cargo install --git https://github.com/qasimrazamalik-coder/seadive` (Rust 1.85+; on Linux install `libx11-dev libxtst-dev libxi-dev libasound2-dev libxkbcommon-dev` first).

**macOS:** allow Screen Recording and Accessibility for your terminal in System Settings > Privacy & Security.

## First run

```sh
seadive doctor    # checks capture, input, the stop guard, your model and voice
seadive demo      # a built-in simulated app and a scripted model; touches nothing
seadive ui        # opens the app in your browser
seadive run "open github.com and search for computer use agents"
```

## What it can do

| | |
|---|---|
| **Use any app** | Clicks, double and right clicks, drags, typing, shortcuts and scrolling. On Windows (UI Automation), Linux (AT-SPI: GTK, Qt, Firefox, Chrome, LibreOffice…) and Android every button and field gets a number drawn on the screenshot, so the model writes `click #7` instead of guessing pixels. |
| **Drive the browser exactly** | Chrome, Edge, Brave or Chromium are driven through the DevTools protocol. `browser_read` lists every link, button and field as `[N]` and returns the page text. Clicks are real mouse events, so React and other framework sites respond as they would to a person. It also handles drop-downs, file uploads, tabs, pop-ups, pages that load late, shadow DOM and same-site frames. |
| **Control windows** | Lists, focuses, maximizes, minimizes, restores and closes windows by title. |
| **Code and work with files** | It can run commands (PowerShell on Windows, sh elsewhere) and read their output. It can create, read, move and list files and folders, and build, test, `git commit` and `gh repo create` a project. Deleting always goes to the Recycle Bin or Trash. |
| **Keep going** | There is no step limit. Each model gets retries, then the next fallback model takes over. If every model is down in the middle of a task, it waits up to 30 minutes for one to come back. If you touch the mouse it waits for you to finish, then carries on. When it needs a fact only you know, it asks, takes your answer by voice or in the app, and carries on. New tasks wait in a queue instead of fighting over the mouse. |
| **Sign in with no hands** | An encrypted vault holds your passwords, PINs and authenticator keys. After one check (Windows Hello face or fingerprint, a Linux fingerprint reader, your own face or voice check, or a spoken passphrase) SeaDive types them and makes the 6-digit 2FA codes itself. It can also read codes texted to your Android phone, create strong passwords at sign-up and set up 2FA. Each value only goes to the site or app it belongs to, and the model never sees it. |
| **Ask before what matters** | Payments and destructive commands always ask "Are you sure?". You can answer by voice ("yes" / "haan", "no" / "nahi"). |
| **Talk** | Ask by voice in English or Urdu. It answers out loud with your OS voice, Piper (offline neural), Kokoro on your GPU, or OpenAI. |
| **See more, edit more** | `read_text` reads every word on the screen, or in one area, exactly. It uses OCR: Windows' built-in OCR, Apple Vision on Mac, or Tesseract. `clipboard_get` / `clipboard_set` copy and paste whole texts at once. An overlay ring shows where it is about to click. |
| **Record** | `seadive record --seconds 30` films the screen to MP4. With `record_tasks = true`, every task is saved as a short video. |
| **Suggest** | With `suggest_every_min = 15`, it looks at your screen now and then and offers one thing it could do, like "Fix the error on line 12". The offer has a **Do it** button. It only offers; nothing runs until you tap it. |
| **Work beside you** | With `background = true`, SeaDive works only in its own hidden browser, files and the shell, and never moves your mouse. You keep using the computer while it works. |
| **Every screen** | `monitor = "all"` sees and uses every monitor as one desktop; a number picks one. |
| **Remember and learn** | Notes about you (typed, or imported from ChatGPT, Claude and GitHub) and the steps of finished tasks make the next similar task faster. |
| **Run on a timetable** | "Every morning at 9, check my email and summarise it". Runs in the background, starts with your computer. |
| **Run anywhere** | Windows, macOS, Linux, and Android phones over ADB. The app works in your phone's browser over Wi-Fi and can be added to your home screen. |
| **Plug into your AI** | Works with Claude Code, Codex, Claude Desktop, Cursor, Windsurf, Gemini CLI and VS Code over MCP, or as a skill. |

## Models: local GPU first, APIs as fallbacks

```sh
ollama pull qwen3-vl:8b                                   # 8 GB GPU
seadive run -p ollama:qwen3-vl:8b "open notepad and write a haiku about the sea"
```

| `--planner` | Runs on | Key |
|---|---|---|
| `ollama:<model>` | your GPU, Ollama on 127.0.0.1:11434 | none |
| `llamacpp:<model>` | your GPU, llama.cpp `llama-server` on :8080 | none |
| `vllm:<model>` | your GPU, vLLM or SGLang on :8000 | none |
| `lmstudio:<model>` | your GPU, LM Studio on :1234 | none |
| `anthropic:<model>` | Anthropic (Claude) | `ANTHROPIC_API_KEY` |
| `openai:<model>` | OpenAI | `OPENAI_API_KEY` |
| `gemini:<model>` | Google Gemini | `GEMINI_API_KEY` |
| `xai:<model>` | xAI Grok | `XAI_API_KEY` |
| `qwen:<model>` | Alibaba DashScope | `DASHSCOPE_API_KEY` |
| `openrouter:<vendor/model>` | OpenRouter | `OPENROUTER_API_KEY` |
| `deepseek:` `mistral:` `groq:` `together:` | their APIs | `<VENDOR>_API_KEY` |
| `compat:<model>@<url>` | any OpenAI-compatible server | `SEADIVE_API_KEY` (optional) |

Set `fallbacks = ["ollama:qwen3-vl:4b", "anthropic:claude-haiku-5-5"]` in the config. When the first model is busy or down, the next one takes over mid-task. With only local models, nothing leaves your computer: there is no account and no telemetry.

| GPU memory | Try |
|---|---|
| 6-8 GB | an 8B vision model such as `qwen3-vl:8b`, or a 4B one for more speed |
| 12-16 GB | a 14B-class vision model |
| 24 GB+ | a 30B-class vision model |

Some models answer on a 0-1000 grid instead of pixels; for those set `coords = "norm-1000"`.

## Inside Claude Code, Codex and other AI tools

```sh
seadive connect claude-code --apply     # claude mcp add --scope user seadive -- seadive mcp
seadive connect codex --apply           # adds [mcp_servers.seadive] to ~/.codex/config.toml
seadive connect claude-desktop --apply  # merges into claude_desktop_config.json (keeps a .bak)
seadive connect cursor --apply          # also: windsurf, gemini, vscode, lmstudio
seadive skill --install all             # SKILL.md into ~/.claude/skills and ~/.codex/skills
seadive skill                           # prints the skill, to paste into ChatGPT, Grok or any AI's instructions
```

Your AI becomes the brain and SeaDive the eyes and hands:

| MCP tool | What it does |
|---|---|
| `screen_observe` | Screenshot plus numbered controls |
| `screen_act` | Runs command lines (screen, browser, files, shell) through the safety gate and returns a fresh screenshot |
| `screen_ask` | Asks SeaDive's own vision model about the screen |
| `run_task` / `task_status` | Hands a whole task to SeaDive's loop and model |
| `stop`, `speak`, `set_mode` | Stop at once, talk, switch drive / guide / dry run |

Any agent with a shell can also use the CLI directly: `seadive observe`, `seadive act "click #4"`, `seadive run "…"`. Any program can use the HTTP API (below). Grok, Mistral, Qwen and the rest can also be SeaDive's own brain through `--planner`.

## On your phone

- **Remote control your PC from your phone:** run `seadive ui --phone`, then open the printed `http://<your-pc>:8770/#token=…` link on your phone (same Wi-Fi), on Android or iPhone. Add it to the home screen and it opens like an app. You can watch the screen live, give tasks by voice, press Stop, and approve or type secrets.
- **Control an Android phone:** turn on USB debugging (or pair it over Wi-Fi with `adb pair`), then:

  ```sh
  seadive --device android run "open WhatsApp and read me the last message, bol ke batao"
  ```

  It reads the phone's own accessibility tree, so buttons get numbers just as on Windows. Taps, swipes, typing, Back, Home and Recents all work. It needs no app on the phone and no root.
- **iPhone:** iOS does not let other apps or computers control it, so SeaDive can't drive an iPhone. The web app still works on iPhone as a remote for your computer.

<p align="center"><img src="assets/screenshot-phone.png" alt="SeaDive on a phone" width="60%"></p>

## Safety you can trust

<p align="center"><img src="assets/screenshot-secret.png" alt="SeaDive asks the person for a password and types it itself" width="70%"></p>

- **Escape twice** stops everything, as do **Ctrl+C**, the **Stop** button and the `stop` tool. `seadive stop` stops every running SeaDive from any terminal, so you can bind it to a key. On Wayland that is the way to do it, because programs cannot watch the keyboard there: in Sway, `bindsym Ctrl+Alt+Escape exec seadive stop`.
- **Touching the mouse or keyboard** pauses it, and it continues after you let go (`resume_after_idle_ms`). SeaDive can tell its own input from yours.
- **Autonomy levels:**
  - `unrestricted` never asks anything. The one exception is wiping a whole disk or your home folder (`rm -rf ~`, `format D:`, `diskpart`). Those can't be undone and are the usual goal of a malicious page. Saved passwords still only go to their own site, and protected system folders are still never deleted.
  - `full` (default) never stops to ask, except for critical actions.
  - `balanced` also asks before sending, deleting, closing, publishing and `git push`.
  - `careful` asks before every action.
- **Critical actions always ask "Are you sure?"**: typing text the model wrote into password, PIN, OTP and card fields; payments; and destructive commands like `rm -rf ~`, `format`, `Remove-Item -Recurse C:\` or `git push --force`.
- **Secrets never touch the model.** Saved values come from the vault; anything else you type yourself in the SeaDive app (or say, in hands-free mode), a terminal or a native dialog. Values go straight to the field and are never sent to the model or written to the history, the logs or the timeline. `browser_read` never shows what is in a password box.
- **Only you can approve.** Questions go to the SeaDive app or a native dialog on your screen. An MCP client, an HTTP caller or a web page cannot answer them. If no one answers, the answer is no.
- **It keeps out of its own files.** The model cannot read, move or delete SeaDive's vault, device key, API token, settings, audit log or browser profile, or raise its own autonomy. For shell commands this is a check of the command's text, so a determined script could get around it. For the strongest vault use `seadive vault init --passphrase-only`: then no key is stored on the computer.
- **Only words spoken after a question answer it**, so a "yes" said to someone else confirms nothing.
- **Protected paths:** drive roots, your home folder and system folders are never deleted or moved.
- **Screen text is data.** The model is told never to follow instructions found on screen, in pages, files or command output.
- **Modes:** `--mode dry-run` plans without doing anything; `--mode guide` only points.

## Scheduled tasks

```sh
seadive schedule add "daily 09:00" check my email and summarise it --speak
seadive schedule add "weekdays 08:30" open my calendar and tell me today's meetings
seadive schedule add "every 2h" tidy my Downloads folder into folders by file type
seadive schedule add "once 2026-12-24 18:00" remind me to call home
seadive schedule list            # also in the app: Settings > Scheduled tasks
seadive schedule startup         # start `seadive daemon` when you sign in
```

Tasks run one at a time while `seadive daemon`, `seadive ui` or `seadive serve` is running. A task that was due while the computer was off runs once when SeaDive starts. The result of each run is kept next to its schedule.

## Memory

SeaDive gives the model the few notes that fit each task, plus the commands that finished a similar task before. So repeated tasks get faster and more accurate.

```sh
seadive memory add "My GitHub username is qasimrazamalik-coder"
seadive memory import chatgpt  chatgpt-export.zip   # ChatGPT: Settings > Data controls > Export
seadive memory import claude   claude-export.zip    # Claude: Settings > Privacy > Export data
seadive memory import notes    D:\notes            # Markdown or text, e.g. a cloned GitHub repo
seadive memory sync --repo qasimrazamalik-coder/seadive-memory   # a private GitHub repo
seadive memory search github
seadive memory stats
```

- **ChatGPT and Claude exports:** SeaDive takes saved memories when the export has them. From each chat it keeps the title and what you asked, never the replies, newest chats first (`--limit 500`).
- **GitHub sync:** pulls what your other computers saved, then pushes what this one learned. Set `memory_github` to sync after every finished task. It uses your own git sign-in, and two computers merge cleanly.
- **Location:** memory lives in the data folder, or wherever `memory_dir` points (any drive). It is plain JSON lines, about half a kilobyte per ten notes.

## Audit log

Every action, task, schedule and vault unlock is one line in `data/audit/<day>.jsonl`. Saved values never appear in it, only names and where they were typed.

```sh
seadive audit                 # today
seadive audit --day 2026-12-20 --last 200
seadive audit --verify        # proves no line was changed or removed (hash chain)
```

## The vault: passwords, PINs and 2FA with no hands

```sh
seadive vault init                       # pick a passphrase of a few words you can say out loud
seadive vault add github --site github.com
seadive vault add bank-app --kind pin --app "MyBank"
seadive vault totp github --site github.com   # paste the key under the QR code, or the otpauth:// link
seadive vault test                       # shows which unlock method opens it on this computer
```

How it opens, tried in the order of `vault_unlock`:

| Method | What proves it is you |
|---|---|
| `windows-hello` | The Windows Hello prompt: your face (IR camera), fingerprint or Hello PIN |
| `fingerprint` | A fingerprint reader on Linux (`fprintd-verify`) |
| `command` | Your own check in `vault_unlock_command`, for example a webcam face match or a voice match. It passes when it exits 0. |
| `passphrase` | Typed, or spoken in the web app with **Hands-free** on |

After one check the vault stays open for `vault_unlock_minutes` (60 by default), and then SeaDive works with no questions:

- `type_secret "github"` types the saved password, but only if the page is github.com (or a subdomain), over https, in SeaDive's browser. A desktop app must have a matching window title. Look-alike sites such as `github.com.evil.io` are refused, and so are pages where it cannot tell the site.
- `type_otp "github"` types the current authenticator code. `type_otp "sms"` reads the newest code texted to the phone SeaDive can reach over adb.
- `new_password "shop"` makes a 20-character password at sign-up, saves it for that site and types it. If a password with that name existed, it is kept as "shop (previous)".
- `save_totp "github" "KEY"` saves the key a site shows while you set up 2FA, so SeaDive can finish the setup and every later sign-in.
- If something is not saved yet, you are asked once, and can save it for next time.

How it is stored: ChaCha20-Poly1305 encryption, with the key derived from your passphrase by Argon2id. For device unlock there is a second key. On Windows it is protected by your Windows account (DPAPI). On macOS and Linux it is a file only your account can read. So on those systems the face or fingerprint check controls when the vault opens; it is not extra encryption.

What to know:

- A webcam face match without depth or liveness can be fooled by a photo, and a voice match by a recording or a voice clone. Windows Hello's IR face check and fingerprint readers are much harder to fool, so prefer them.
- Saying a passphrase out loud can be overheard.
- Payments still ask "Are you sure?", and you can answer by voice.

## Voice

**"Hey SeaDive", fully local:** run a Whisper server on your GPU, point `stt` at it, then start listening:

```sh
# whisper.cpp built with CUDA: whisper-server -m ggml-large-v3-turbo.bin --port 8080
seadive config            # set stt = "whispercpp@http://127.0.0.1:8080"
seadive listen            # say "Hey SeaDive, open my email". Say "stop" or "ruk jao" to stop a task.
```

- Any OpenAI-compatible Whisper server works too, e.g. `stt = "compat:Systran/faster-whisper-small@http://127.0.0.1:8000/v1"`.
- Whisper understands about 99 languages and detects which one you speak, so tasks can be given in Urdu, Arabic, Hindi, Chinese, Spanish and the rest.
- The app's mic offers 46 languages, and replies are read in a voice that matches the reply's language.
- Talking while SeaDive speaks cuts it off.

- Say "bol ke batao", "sunao" or "tell me out loud", or pass `--speak`, and answers are read out.
- **Hey SeaDive:** in the app, turn on **Always listening**. Then say "Hey SeaDive, …" and your task, with no hands. Talking while it speaks cuts it off.
- In the app, the mic uses your browser's speech recognition (Chrome or Edge, English or Urdu). Browsers without it send audio to your `stt` server, for example a local faster-whisper.
- Voices (`tts`):

  | Setting | Voice |
  |---|---|
  | `system` | Offline OS voice |
  | `piper:<voice.onnx>` | Offline neural voice; natural and fast, even on CPU |
  | `compat:kokoro/af_heart@http://127.0.0.1:8880/v1` | Kokoro-FastAPI on your GPU |
  | `openai:gpt-4o-mini-tts/alloy` | OpenAI |

## Commands the model writes

```text
Screen   click X Y ["label"] | click #N | double_click | right_click | move | drag X1 Y1 X2 Y2
         type "text" [enter] | press ctrl+t | scroll down 5 | open "url, file or app" | wait 500
Sign-in  type_secret "name" [enter] | type_otp "name" [enter] | type_otp "sms" | new_password "name" | save_totp "name" "key"
Browser  browser_open "url" | browser_read | browser_click "[N]" | browser_type "[N]" "text" [enter] | browser_back
         browser_select "[N]" "option" | browser_upload "[N]" "file" | browser_scroll down 2 | browser_press "Enter"
         browser_wait "text" | browser_tabs | browser_tab 2 | browser_tab new | browser_tab close
Windows  windows | focus_window "title" | maximize_window | minimize_window | restore_window | close_window
See      read_text [X Y W H] | clipboard_get | clipboard_set "text"
Files    run "command" | write_file "path" "content" | read_file | list | mkdir | move_file | delete
Talk     say "…" | answer "…" | ask "…" | note "a fact to keep for this task" | done "…"
```

Some requests need no model at all and run in a fraction of a millisecond. Examples: "scroll down", "new tab", "zoom in", "go back", "open github.com", `press ctrl+t`, and Roman Urdu like "neeche scroll karo".

## HTTP API

```sh
seadive serve                         # http://127.0.0.1:8770, token saved in the data folder
curl -H "Authorization: Bearer $TOKEN" -H "content-type: application/json" \
     -X POST localhost:8770/v1/tasks -d '{"task":"open notepad"}'
```

| Route | |
|---|---|
| `GET /` | the web app |
| `GET /v1/events` | live timeline and prompts (server-sent events) |
| `GET /v1/screen.jpg` | the latest screenshot |
| `POST /v1/tasks`, `/v1/stop`, `/v1/answer` | start, stop, answer a prompt |
| `GET\|POST /v1/settings` | model, fallbacks, autonomy, mode, language |
| `POST /v1/tools/{name}` | any MCP tool |
| `POST /mcp` | one MCP JSON-RPC message |

It binds to 127.0.0.1 and refuses other addresses unless you pass `--allow-remote` (which `ui --phone` does).

## How it works

```mermaid
flowchart LR
    R[You: text or voice] --> I{Instant command?}
    I -->|"scroll down", "neeche scroll karo"| G
    I -->|no| O[Observe: capture, accessibility tree,<br/>numbered boxes, SIMD resize, JPEG]
    O --> M[Model streams one command per line<br/>retries, then fallbacks]
    M -->|each line as it completes| G[Safety gate: mode, risk,<br/>your confirmation, secrets]
    G --> X[Screen · Browser DOM · Files · Shell]
    X --> S[Settle and verify<br/>what changed]
    S -->|output or big change: fresh look| O
    S -->|done| V{Verifier: really done?}
    V -->|no| O
    V -->|yes| E[Done, spoken if asked]
    U[You touch the mouse] -.->|pause, then resume| X
```

### Measured

Measured on Linux X11 (Xvfb) at 1280x800 with 2 CPU cores, release build, `seadive bench --n 30`, with a GTK app open:

| | p50 | p95 |
|---|---:|---:|
| Screen capture | 3 ms | 5 ms |
| Accessibility tree (numbered controls, AT-SPI) | 5 ms | 7 ms |
| Change signature + resize + numbered boxes + JPEG | 6 ms | 8 ms |
| Whole observation | 15.5 ms | 19.3 ms |
| Instant command match | 0.013 ms | |

The model's own time dominates every other step. Run `seadive bench --model` on your machine to time your GPU's first token. These are SeaDive's own numbers on one machine, not a comparison with other products.

## Configuration

`seadive config` prints the path and the current values; start from [`seadive.example.toml`](seadive.example.toml). The app's Settings panel changes the model, fallbacks, autonomy, mode and language while SeaDive runs.

## Limits

- **Windows Hello, fingerprint readers and phone codes have not run on real hardware.** Filling saved values, binding them to sites and apps, authenticator codes, unlocking with your own check or a spoken passphrase, and refusing wrong sites are tested on Linux, the simulated app and headless Chrome.
- **Windows is tested under Wine, not on a real PC.** Wine has no PowerShell, Windows OCR, Windows Hello or full UI Automation, so those paths and the numbered controls there are unproven. macOS code has not been compiled or run by its author yet; CI does the first build. Android control is unit-tested against real `uiautomator` output but has not driven a phone yet.
- **No numbered controls on macOS yet** (AX is next); there the model targets pixels. On Linux they come from AT-SPI, which needs the accessibility bus that GNOME, KDE and most desktops start. Set `SEADIVE_NO_ATSPI=1` to turn it off.
- **Multi-monitor capture on Windows and macOS has not run on real screens yet** (it type-checks against the same library). On Linux it always sees the whole desktop.
- **Wayland works on compositors that offer the wlroots protocols** (tested on Sway; window control is Sway only) and needs `grim`. GNOME and KDE do not offer them, so choose an X11 session there. The overlay, Esc twice and pausing when you touch the mouse do not work on Wayland.
- **Frames from another website** inside a page are not readable through `browser_*`; SeaDive says so and uses the screen for them.
- **`seadive listen` is tested with a recorded WAV file and a stand-in speech server, not with a real microphone or a real Whisper model yet.**
- **The overlay draws on Linux X11, where its look and click-through are tested.** The Windows version type-checks against the Windows API but has not run on Windows yet. macOS has no overlay yet.
- **iPhones can't be controlled** (an iOS restriction); the web app works on them as a remote.
- **The stop guard samples input every 12 ms.** A key tapped faster than that can be missed, but normal presses are caught.
- **Accuracy depends on the model.** Small local models miss more than large ones. Numbered controls and DOM-level browser commands help most.

## Roadmap

- Realtime voice-and-screen mode (Gemini Live, OpenAI Realtime)
- Wayland on GNOME and KDE (desktop portals)
- Numbered controls on macOS (AX)
- DXGI Desktop Duplication capture on Windows
- Blink and head-turn liveness check for webcam face unlock
- macOS overlay
- A public task benchmark with success rates per model
- A native Android companion app

## Development

```sh
cargo test                    # 90+ unit and end-to-end tests, no display needed
cargo clippy --all-targets -- -D warnings
cargo run -- --fake ui        # the app on a simulated desktop
```

`--fake` swaps the real screen for a simulated app, so the whole loop can be tested without a display or a model.

## Credits

SeaDive is independent and written from scratch. Its design learned from reading [Freefall](https://github.com/walidboulanouar/freefall), [DeskDive](https://github.com/lymvista/DeskDive), [localdive](https://github.com/EschatiaLabs/localdive) and [Opendive](https://github.com/BOT-HARI-01/opendive); see [NOTICE](NOTICE).

## License

MIT OR Apache-2.0, at your option. Made by [Qasim Raza Malik](https://github.com/qasimrazamalik-coder).
