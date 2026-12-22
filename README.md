<p align="center"><img src="assets/seadive-banner.png" alt="SeaDive, an open-source computer-use agent for Windows, macOS, Linux and Android" width="100%"></p>

<p align="center">
<a href="https://github.com/qasimrazamalik-coder/seadive/actions/workflows/ci.yml"><img src="https://github.com/qasimrazamalik-coder/seadive/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
<a href="https://github.com/qasimrazamalik-coder/seadive/releases"><img src="https://img.shields.io/github/v/release/qasimrazamalik-coder/seadive?label=download&color=22c7d6" alt="Latest release"></a>
<a href="#license"><img src="https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-0e6c96" alt="License: MIT or Apache-2.0"></a>
</p>

<p align="center"><b><a href="docs/install.md">Install</a> · <a href="docs/features.md">Features</a> · <a href="docs/components.md">How it works</a> · <a href="docs/faq.md">FAQ</a> · <a href="https://qasimrazamalik-coder.github.io/seadive/">Website</a> · <a href="docs/feedback.md">Feedback</a></b></p>

# SeaDive: an open-source computer-use agent

**SeaDive is a free, open-source AI agent that uses your computer for you.** You type or say a task, and it looks at the screen, clicks, types, drives your browser, works with files and runs commands until the task is done. It is written in Rust, runs on Windows, macOS and Linux, controls Android phones, and works with any vision model, on your own GPU or through an API.

<p align="center"><img src="assets/demo.gif" alt="SeaDive carrying out a task: it asks for a detail, types it and finishes" width="92%"><br><sub>The real app with a scripted model and a simulated screen.</sub></p>

> **Beta.** Best tested on Linux. The Windows version passes its automated tests on real Windows, but has not been used for daily work yet. The macOS version passes its automated tests on a real Mac, but nobody has used it for daily work yet. Android control has not run on a real phone. No success rate has been measured with a real model yet. See [Limits](docs/limits.md).

## Install

**Windows:** open PowerShell and paste

```powershell
irm https://raw.githubusercontent.com/qasimrazamalik-coder/seadive/main/install.ps1 | iex
```

**macOS and Linux:** open a terminal and paste

```sh
curl -fsSL https://raw.githubusercontent.com/qasimrazamalik-coder/seadive/main/install.sh | sh
```

Then open a new terminal and run `seadive ui`. Prefer a download? Get it from [Releases](https://github.com/qasimrazamalik-coder/seadive/releases). The [install guide](docs/install.md) has every step, including picking a model, updating and uninstalling.

## First five minutes

```sh
seadive doctor    # checks that everything is ready
seadive demo      # a scripted task in a simulated app; touches nothing
seadive ui        # opens the app
```

For a free local model, install [Ollama](https://ollama.com), then:

```sh
ollama pull qwen3-vl:8b
seadive run -p ollama:qwen3-vl:8b "open notepad and write a haiku about the sea"
```

To stop at any time, press **Esc** twice, press **Stop**, or run `seadive stop`.

## What it can do

| | |
|---|---|
| **Use any app** | Clicks, typing, drags, shortcuts, scrolling and window control. Buttons get numbers, so the model picks `#7` instead of guessing pixels. |
| **Drive your browser** | Reads and uses page elements in Chrome, Edge, Brave and Chromium: forms, uploads, tabs, pop-ups. |
| **Work with files and code** | Runs commands, edits files, builds projects, uses git. Deleted files go to the Recycle Bin. |
| **Sign in for you** | An encrypted vault types passwords, PINs and 2FA codes. The model never sees them. |
| **Listen and talk** | "Hey SeaDive", with local Whisper. English, Urdu and many more. |
| **Keep going** | Fallback models, a task queue, and questions you can answer by voice. |
| **Remember and repeat** | Memory, learned steps, and tasks on a schedule. |
| **Help your AI tools** | An MCP server for Claude Code, Codex, Claude Desktop, Cursor, Windsurf, Gemini CLI and VS Code. |

[All features](docs/features.md) · [Commands](docs/commands.md)

## How it works

![The SeaDive loop: observe, think, check, act, verify, and repeat until done](assets/diagram-loop.svg)

![SeaDive components](assets/diagram-components.svg)

[Architecture, components and measured speed](docs/components.md)

## Safety and privacy

- Payments and destructive commands ask "Are you sure?" by default. You choose how often it asks.
- Moving your mouse pauses it. Every action is written to a local audit log.
- There is no account and no telemetry. With a local model, your screen stays on your computer. With an API model, screenshots go to that provider.

An agent that controls a computer can make mistakes. Start with `--mode dry-run` and read [Safety](docs/safety.md) and [Privacy](docs/privacy.md).

## Use it from Claude Code, Codex or Cursor

```sh
seadive connect claude-code --apply    # or: codex, cursor, claude-desktop, windsurf, gemini, vscode
```

[MCP tools, skill and HTTP API](docs/mcp.md)

## Documentation

| Start | Use | Understand |
|---|---|---|
| [Install](docs/install.md) | [Features](docs/features.md) | [How it works](docs/components.md) |
| [FAQ](docs/faq.md) | [Models](docs/models.md) | [Safety](docs/safety.md) |
| [Troubleshooting](docs/troubleshooting.md) | [Voice](docs/voice.md) | [Privacy](docs/privacy.md) |
| [Feedback](docs/feedback.md) | [Vault](docs/vault.md) | [Comparison](docs/comparison.md) |
| [Changelog](CHANGELOG.md) | [MCP and API](docs/mcp.md) | [Limits and roadmap](docs/limits.md) |

## Questions

**Is SeaDive free?** Yes, including commercial use. You pay only if you choose an API model.

**Does it work offline?** Yes, with a local model.

**Is it an alternative to OpenAI Skydive?** It does a similar job, is open source and works with any model. It is independent of OpenAI. See the [comparison](docs/comparison.md), which also says where the others are ahead.

[More questions](docs/faq.md)

## Tell us what to improve

[**Suggest an improvement**](https://github.com/qasimrazamalik-coder/seadive/issues/new?template=suggestion.yml) · [**Report a problem**](https://github.com/qasimrazamalik-coder/seadive/issues/new?template=problem.yml) · [**Make a complaint**](https://github.com/qasimrazamalik-coder/seadive/issues/new?template=complaint.yml)

No GitHub account? Use the [feedback page](https://qasimrazamalik-coder.github.io/seadive/feedback.html) to send an email. Want to help with code? Read [CONTRIBUTING](CONTRIBUTING.md). Security problems go through the [security policy](SECURITY.md).

## Credits

SeaDive's code was written from scratch. Its design learned from [Freefall](https://github.com/walidboulanouar/freefall), [DeskDive](https://github.com/lymvista/DeskDive), [localdive](https://github.com/EschatiaLabs/localdive) and [Opendive](https://github.com/BOT-HARI-01/opendive); see [NOTICE](NOTICE). It has no connection to OpenAI.

## License

MIT or Apache-2.0, whichever you prefer. Made by [Qasim Raza Malik](https://github.com/qasimrazamalik-coder).
