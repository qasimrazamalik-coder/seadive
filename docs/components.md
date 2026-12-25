---
title: "How SeaDive works: architecture and components"
description: "The SeaDive loop, its Rust components and what each one does: capture, numbered controls, model streaming, safety gate, browser, vault, memory and MCP."
---

# How it works

SeaDive looks at the screen, lets the model write one short command per line, runs each line as soon as it is complete, checks what changed, and repeats until the task is done.

![The SeaDive loop: observe, model, safety gate, act, verify](../assets/diagram-loop.svg)

1. **Observe.** It captures the screen and reads the accessibility tree, then draws a number on every control.
2. **Think.** The model streams commands such as `click #7`. If a model fails, the next fallback takes over.
3. **Check.** The safety gate, which runs outside the model, allows the action, asks you, or refuses.
4. **Act.** The action goes to the screen, the browser, files or the shell.
5. **Verify.** SeaDive checks what changed, and a second check asks whether the task is really done.

## Components

![SeaDive components grouped by job](../assets/diagram-components.svg)

| Part | Files | Job |
|---|---|---|
| Front ends | `main.rs`, `api.rs`, `mcp.rs`, `ui/index.html`, `listen.rs` | Command line, web app, HTTP, MCP and voice. All share one engine. |
| Agent loop | `agent.rs`, `prompts.rs`, `decider.rs` | Runs the task until it is done and verified |
| Engine | `engine.rs`, `command.rs` | Understands and runs each command |
| Models | `provider.rs` | Talks to local servers and APIs, with fallbacks |
| Eyes | `desk.rs`, `frame.rs`, `marks.rs`, `ocr.rs` | Capture, resize, numbered boxes, reading text |
| Hands | `desk.rs`, `browser.rs`, `tools.rs`, `android.rs` | Mouse, keyboard, windows, browser, files, shell, phone |
| Safety | `safety.rs`, `prompt.rs`, `guard.rs`, `privacy.rs`, `audit.rs` | Risk rules, questions to you, stop and pause, log |
| Secrets | `vault.rs`, `unlock.rs` | Encrypted passwords, PINs and 2FA keys |
| Memory and time | `memory.rs`, `teach.rs`, `schedule.rs`, `suggest.rs` | Notes, learned steps, repeating known jobs, timetable, suggestions |
| Floating bar | `bar/` | The small bar on the desktop, drawn without a browser |
| Films and undo | `film.rs`, `undo.rs`, `plain.rs` | Watching a job again, putting files back, steps in plain words |
| Other AIs | `connect.rs` | Adds SeaDive to Claude Code, Codex, Cursor and others |
| Extras | `voice.rs`, `record.rs`, `overlay.rs`, `timing.rs` | Speaking, video, click ring, speed clocks |

## Measured speed

Measured on Linux X11 (Xvfb) at 1280x800 with 2 CPU cores, release build, `seadive bench --n 30`, with a GTK app open:

| | p50 | p95 |
|---|---:|---:|
| Screen capture | 3 ms | 5 ms |
| Accessibility tree (numbered controls, AT-SPI) | 5 ms | 7 ms |
| Change signature + resize + numbered boxes + JPEG | 6 ms | 8 ms |
| Whole observation | 15.5 ms | 19.3 ms |
| Instant command match | 0.013 ms | |

On a Windows laptop at 1920x1200, taking the picture went from 42 ms to 8 ms in 0.11, because it now comes from the graphics card. A whole look there took about 120 ms, most of it reading the controls.

The model's own time dominates every other step. Run `seadive bench --model` on your machine to time your GPU's first token. These are SeaDive's own numbers on one machine, not a comparison with other products.

## Work on the code

```sh
cargo test                    # 180+ unit and end-to-end tests, no display needed
cargo clippy --all-targets -- -D warnings
cargo run -- --fake ui        # the app on a simulated desktop
```

`--fake` swaps the real screen for a simulated app, so the whole loop can be tested without a display or a model.
