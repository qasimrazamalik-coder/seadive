# Shaheen

**A fast, local-first computer-use agent in Rust. Any model, on your GPU or through an API. MCP and HTTP built in.**

Tell it what you want. It looks at your screen, clicks and types, checks what changed, and keeps going until the task is done. It can also read the screen and answer you out loud.

```text
$ shaheen demo        # a built-in simulated app and a scripted model
· step 1: thinking (3 controls on screen)
› click #1 "Search"
  done 6% of the screen changed (18 ms + settle 78 ms)
› type "shaheen computer use" enter
  done 41% of the screen changed (0 ms + settle 78 ms)
· step 2: thinking (3 controls on screen)
› answer "Results for shaheen computer use are on screen."
› done "searched for shaheen computer use"
done searched for shaheen computer use (2 steps, 0.2 s)
```

- **One small binary.** Rust, about 8 MB, no Python, no Electron, no CUDA needed in the agent itself.
- **Any model.** Ollama, llama.cpp, vLLM and LM Studio on your own GPU, or Anthropic, OpenAI, OpenRouter, Gemini, Qwen, DeepSeek, Groq, or any OpenAI-compatible server. One `vendor:model` string picks it.
- **100% local when you want it.** With a local model, screenshots never leave your computer. No telemetry, no account.
- **Works inside your AI tools.** Claude Code, Claude Desktop, Codex and Cursor get eyes and hands on your computer over MCP. Anything else can use the HTTP API.
- **Speaks.** Ask it to "bol ke batao" or "tell me out loud" and it answers with your OS voice or a local TTS server.
- **You stay in charge.** Escape twice stops it. Moving your mouse pauses it. Risky actions wait for a click on a dialog that only you can answer, never an MCP client.

> Status: v0.1. Tested end to end on Linux (X11). Windows and macOS builds are compiled by CI, but the author has not yet run them on a real machine. See [Limits](#limits).

## Install

From source (Rust 1.80 or newer):

```sh
cargo install --git https://github.com/qasimrazamalik-coder/shaheen
```

On Linux, install `libx11-dev libxtst-dev libxi-dev` first. Prebuilt Windows, macOS and Linux binaries appear on the Releases page when a version is tagged.

Then:

```sh
shaheen doctor   # checks capture, input, the stop guard, your model and voice
shaheen demo     # watch it solve a task in a built-in simulated app, no model needed
```

**macOS:** grant Screen Recording and Accessibility to your terminal (or to Shaheen) in System Settings > Privacy & Security.
**Windows:** to control an app running as administrator, run Shaheen as administrator too.

## Run it 100% local on your GPU

1. Install [Ollama](https://ollama.com) and pull a vision model that fits your GPU:

   | GPU memory | Try |
   |---|---|
   | 6-8 GB | `ollama pull qwen3-vl:8b` (or a 4B variant for more speed) |
   | 12-16 GB | a 14B-class vision model |
   | 24 GB+ | a 30B-class vision model |

2. Run a task:

   ```sh
   shaheen run -p ollama:qwen3-vl:8b "open notepad and write a short poem about falcons"
   ```

Ollama, llama.cpp and vLLM run the model on your NVIDIA or AMD GPU. Shaheen only talks to them over `127.0.0.1`. Some models answer with coordinates on a 0-1000 grid instead of pixels; for those, set `coords = "norm-1000"` in the config.

## Or use an API

```sh
export ANTHROPIC_API_KEY=...        # PowerShell: $env:ANTHROPIC_API_KEY="..."
shaheen run -p anthropic:claude-sonnet-5-5 "find the cheapest flight to Dubai next Friday"
```

| `--planner` | Server | Key |
|---|---|---|
| `ollama:<model>` | Ollama, 127.0.0.1:11434 | none |
| `llamacpp:<model>` | llama.cpp `llama-server`, 127.0.0.1:8080 | none |
| `vllm:<model>` | vLLM or SGLang, 127.0.0.1:8000 | none |
| `lmstudio:<model>` | LM Studio, 127.0.0.1:1234 | none |
| `anthropic:<model>` | Anthropic | `ANTHROPIC_API_KEY` |
| `openai:<model>` | OpenAI | `OPENAI_API_KEY` |
| `openrouter:<vendor/model>` | OpenRouter | `OPENROUTER_API_KEY` |
| `gemini:<model>` | Gemini (OpenAI-compatible endpoint) | `GEMINI_API_KEY` |
| `qwen:<model>` | Alibaba DashScope | `DASHSCOPE_API_KEY` |
| `deepseek:<model>` | DeepSeek | `DEEPSEEK_API_KEY` |
| `groq:<model>` | Groq | `GROQ_API_KEY` |
| `compat:<model>@<url>` | any OpenAI-compatible server | `SHAHEEN_API_KEY` (optional) |

Keys are read from the environment when needed and never written to disk. Local base URLs can be changed with `OLLAMA_BASE_URL`, `LLAMACPP_BASE_URL`, `VLLM_BASE_URL` and `LMSTUDIO_BASE_URL`.

## Use it from Claude Code, Codex, Cursor or Claude Desktop

```sh
shaheen connect claude-code --apply   # runs: claude mcp add shaheen -- <path> mcp
shaheen connect codex --apply         # adds [mcp_servers.shaheen] to ~/.codex/config.toml
shaheen connect cursor                # prints the JSON to paste
shaheen connect claude-desktop        # prints the JSON to paste
```

Your coding agent then becomes the brain and Shaheen the eyes and hands. MCP tools:

| Tool | What it does |
|---|---|
| `screen_observe` | Screenshot plus a numbered list of controls |
| `screen_act` | Runs command lines through the safety gate, returns a fresh screenshot |
| `screen_ask` | Asks Shaheen's own model a question about the screen |
| `run_task` / `task_status` | Hands a whole task to Shaheen's loop and model; returns a task id |
| `stop` | Stops the task and any speech |
| `speak` | Says text out loud |
| `set_mode` | `drive`, `guide` or `dry-run` |

## HTTP API

```sh
export SHAHEEN_TOKEN=$(openssl rand -hex 24)
shaheen serve                                  # http://127.0.0.1:8770
curl -H "Authorization: Bearer $SHAHEEN_TOKEN" -H "content-type: application/json" \
     -X POST localhost:8770/v1/tools/screen_act -d '{"commands":"press ctrl+t"}'
```

`POST /v1/tools/{name}` takes the same arguments as the MCP tool. `POST /mcp` takes one MCP JSON-RPC message. `GET /v1/health` needs no token. The server binds to 127.0.0.1 and refuses other addresses unless you pass `--allow-remote`.

## How it works

```mermaid
flowchart LR
    R[Your request] --> I{Instant command?}
    I -->|"scroll down", "new tab", "neeche scroll karo"| G
    I -->|no| O[Observe: capture, accessibility tree,<br/>numbered boxes, resize, JPEG]
    O --> M[Model streams<br/>one command per line]
    M -->|each line as it completes| G[Safety gate<br/>mode, risk, local confirmation]
    G --> X[Input: mouse and keyboard]
    X --> S[Settle: wait until the<br/>screen stops changing]
    S -->|big change: fresh look| O
    S -->|done| V{Verifier: is it<br/>really done?}
    V -->|no| O
    V -->|yes| E[Done, spoken if asked]
    U[You: Esc twice,<br/>mouse, keys] -.->|stop or pause| X
```

What makes it fast and accurate:

- **Instant commands need no model.** "scroll down", "new tab", "zoom in", "go back", "open github.com", `press ctrl+t`, `type "hello"`, and Roman Urdu like "neeche scroll karo" run in about a millisecond.
- **Lines run as they stream.** The first click happens while the model is still writing the second line.
- **Controls, not guesses.** On Windows, the UI Automation tree gives every button and field a number drawn on the screenshot, so the model writes `click #7` instead of guessing pixels.
- **Change-gated settling.** After each action Shaheen waits until the screen stops changing, then moves on. When the screen changes a lot, it takes a fresh look instead of acting on stale lines.
- **A verifier that cannot be talked into "done".** An optional small model checks the final screenshot in one forward pass, reading the probability of "yes" from the first token's logprobs.
- **Stuck detection.** The same action with no effect three times tells the model to try something else.
- **Clocks for every step.** Capture, model first token, each line, execution and settle times go to local JSONL files. Run `shaheen bench` to measure your own machine.

### Measured

Linux X11 (Xvfb), 1920x1080 screen, 2 CPU cores, release build, `shaheen bench --n 30`:

| | p50 | p95 |
|---|---:|---:|
| Screen capture | 8 ms | 15 ms |
| Change signature + SIMD resize to 1280x720 + JPEG | 13 ms | 20 ms |
| Whole observation | 23 ms | 36 ms |
| Instant command match | 0.02 ms | |

The model's own time dominates every other step. With a local model it depends on your GPU; run `shaheen bench --model` to time the first token. These are Shaheen's own numbers on one machine, not a comparison with any other product.

## Commands the model writes

```text
click X Y ["label"]       click #N             double_click X Y     right_click #N
move X Y                  drag X1 Y1 X2 Y2     type "text" [enter]  press ctrl+shift+t
scroll down 5 [at X Y]    open "url or app"    wait 500
say "text"                answer "text"        ask "question"       done "summary"
```

You can run them yourself too: `shaheen act "press ctrl+t" "type \"github.com\" enter"`.

## Safety

- **Escape twice** within a second stops everything. **Ctrl+C** in the terminal does too.
- **Moving the mouse or pressing a key** while it works pauses the task. Shaheen tells its own input from yours.
- **A policy outside the model** rates every action. Clicking Send, Delete, Close, Publish or Install is risky; payments, passwords, card numbers and destructive shell commands are critical.
- **Autonomy levels:** `careful` asks before every action, `balanced` (default) before risky ones, `full` only before critical ones. Critical actions always ask.
- **Only you can approve.** Questions go to your terminal, or to a native dialog on your screen when the request came from MCP or HTTP. An MCP client or a web page cannot answer them. When no dialog can be shown, the answer is no.
- **Screen text is data.** The model is told never to follow instructions it reads on the screen.
- **Modes:** `--mode dry-run` plans without touching anything; `--mode guide` only moves the pointer to show you where things are.

## Voice

- `shaheen run --speak "..."` or a request with "bol ke batao", "sunao" or "out loud" speaks answers and the final summary.
- `tts = "system"` uses the OS voice offline: Windows SAPI, macOS `say`, Linux `espeak-ng`.
- `tts = "compat:kokoro/af_heart@http://127.0.0.1:8880/v1"` uses a local speech server such as Kokoro-FastAPI on your GPU; `openai:gpt-4o-mini-tts/alloy` uses OpenAI.
- `shaheen transcribe recording.wav` turns speech into text through `stt`, for example a local faster-whisper server.

## Configuration

`shaheen config` prints the config path and current values. Start from [`shaheen.example.toml`](shaheen.example.toml). Environment variables such as `SHAHEEN_PLANNER`, `SHAHEEN_AUTONOMY` and `SHAHEEN_SPEAK` override the file.

## Limits

Honest list for v0.1:

- **Tested on Linux X11 only.** The Windows (UI Automation, xcap capture, SendInput) and macOS code compiles in CI but has not been run on a real machine yet. Please open an issue with `shaheen doctor` output.
- **Accessibility tree on Windows only.** On macOS and Linux the model targets pixels; AT-SPI and macOS AX are next.
- **Primary monitor only.** Wayland needs an X11 session or XWayland.
- **No live microphone yet.** Speech in works from audio files; push-to-talk and streaming speech are on the roadmap.
- **No on-screen overlay yet.** Progress shows in the terminal.
- **The stop guard polls input every 12 ms**, so a key tap shorter than that can be missed. Normal key presses are caught.
- **Accuracy depends on the model.** Small local models miss more than large ones; the numbered controls on Windows help most.

## Roadmap

- DXGI Desktop Duplication on Windows for single-digit-millisecond capture
- AT-SPI (Linux) and AX (macOS) accessibility trees
- Push-to-talk and streaming voice with local Whisper, barge-in
- A small click-through overlay showing where it will act
- Realtime voice-and-screen models (Gemini Live, OpenAI Realtime, Qwen Omni)
- Multi-monitor and per-app capture
- A task benchmark with success rates per model

## Development

```sh
cargo test                   # unit tests and end-to-end tests on the simulated app
cargo clippy --all-targets
cargo run -- --fake run -p mock: "anything"
```

The `--fake` flag swaps the real screen for a simulated app, so the whole loop can be tested without a display or a model.

## Credits

Shaheen is independent and written from scratch. Its design learned from reading [Freefall](https://github.com/walidboulanouar/freefall), [DeskDive](https://github.com/lymvista/DeskDive), [localdive](https://github.com/EschatiaLabs/localdive) and [Opendive](https://github.com/BOT-HARI-01/opendive). See [NOTICE](NOTICE).

## License

MIT OR Apache-2.0, at your option. Made by [Qasim Raza Malik](https://github.com/qasimrazamalik-coder).
