<p align="center"><img src="assets/seadive-banner.png" alt="SeaDive, an open-source computer-use agent for Windows, macOS, Linux and Android" width="100%"></p>

<p align="center">
<a href="https://github.com/qasimrazamalik-coder/seadive/actions/workflows/ci.yml"><img src="https://github.com/qasimrazamalik-coder/seadive/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
<a href="https://github.com/qasimrazamalik-coder/seadive/releases"><img src="https://img.shields.io/github/v/release/qasimrazamalik-coder/seadive?label=download&color=22c7d6" alt="Latest release"></a>
<a href="#license"><img src="https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-0e6c96" alt="License: MIT or Apache-2.0"></a>
</p>

<p align="center"><b><a href="docs/install.md">Install</a> · <a href="docs/features.md">Features</a> · <a href="docs/components.md">How it works</a> · <a href="docs/faq.md">FAQ</a> · <a href="https://qasimrazamalik-coder.github.io/seadive/">Website</a> · <a href="docs/feedback.md">Feedback</a></b></p>

# SeaDive: an open-source computer-use agent

**SeaDive is a free, open-source AI agent that uses your computer for you.** You type or say a task, and it looks at the screen, clicks, types, drives your browser, works with files and runs commands until the task is done. It is written in Rust, runs on Windows, macOS and Linux, controls Android phones, and works with the AI you already have: a free online model, one on your own GPU, a ChatGPT or Claude plan, or any API key.

<p align="center"><img src="assets/demo.gif" alt="SeaDive adds up a trip budget in a real spreadsheet: the task is typed into the floating bar, SeaDive writes the total and saves the file" width="92%"><br><sub>SeaDive working in a real spreadsheet on Linux. The clicks, typing and saving are real; the AI's answers were scripted. <a href="https://qasimrazamalik-coder.github.io/seadive/#demo">Longer video</a></sub></p>

> **Beta.** Best tested on Linux. The Windows version passes its automated tests on real Windows, but has not been used for daily work yet. The macOS version passes its automated tests on a real Mac, but nobody has used it for daily work yet. The Android helper app has not run on a real phone yet. No success rate has been measured with a real model yet. See [Limits](docs/limits.md).

## Install

**Windows:** download **`SeaDive-Setup.exe`** from [Releases](https://github.com/qasimrazamalik-coder/seadive/releases) and open it. Or open PowerShell and paste

```powershell
irm https://raw.githubusercontent.com/qasimrazamalik-coder/seadive/main/install.ps1 | iex
```

**macOS and Linux:** open a terminal and paste

```sh
curl -fsSL https://raw.githubusercontent.com/qasimrazamalik-coder/seadive/main/install.sh | sh
```

**Claude Code**, after installing SeaDive: `/plugin install seadive --marketplace qasimrazamalik-coder/seadive`

After the install line, open a new terminal and run `seadive app`. The [install guide](docs/install.md) has every step, including picking a model, updating and uninstalling.

## First five minutes

```sh
seadive doctor    # checks that everything is ready
seadive demo      # a scripted task in a simulated app; touches nothing
seadive app       # opens the app
```

On the first start, SeaDive tries the AIs that are ready on your computer and picks one that works. If there is none, choose; all four need only clicks:

| | Cost | How |
|---|---|---|
| **Free online** | Free, daily limits | Paste a free Gemini key |
| **On your computer** | Free and private | Install [Ollama](https://ollama.com), press *Download the model* (8 GB graphics card) |
| **ChatGPT Plus or Pro** | Your plan | Sign in to OpenAI's Codex |
| **Claude Pro or Max** | Your plan | Opens Claude Code, which uses SeaDive |

[More about models](docs/models.md)

To stop at any time, press **Esc** twice, press **Stop**, or run `seadive stop`.

## See it

| | |
|---|---|
| ![The SeaDive window with moving water and the question What should I dive into](assets/screenshot-app.png) | ![The floating bar at the top of a desktop while SeaDive fills in a spreadsheet](assets/screenshot-bar.png) |
| **The window.** Say or write a task. | **The floating bar.** Sits under your camera and hides by itself. [More](docs/bar.md) |
| ![Watch it again: a finished job as a short film with the clicks marked](assets/screenshot-film.png) | ![Buttons that connect SeaDive to Claude Code, Codex, Cursor and other AI programs](assets/screenshot-connect.png) |
| **Watch it again.** Every job is a film you can save. | **Connect.** One click for Claude Code, Codex, Cursor and more. [More](docs/mcp.md) |

## What it can do

| | |
|---|---|
| **Use any app** | Clicks, typing, drags, shortcuts, scrolling and window control. Buttons get numbers, so the model picks `#7` instead of guessing pixels. |
| **Drive your browser** | Reads and uses page elements in Chrome, Edge, Brave and Chromium: forms, uploads, tabs, pop-ups. |
| **Work with files and code** | Runs commands, edits files, builds projects, uses git. Its delete command uses the Recycle Bin; shell commands do not. |
| **Sign in for you** | An encrypted vault types passwords, PINs and 2FA codes. The model never sees them. |
| **Hold a conversation** | Press one button and just talk. With a free Gemini key it answers in real time, and you can cut in. |
| **Learn by watching** | Show it a job once and it repeats it. When a button moves or gets a new name, it learns that too. Ready-made skills for everyday jobs, email, Excel, WhatsApp and job applications are included, and yours can be shared as a file. |
| **Show its plan first** | See the steps before it starts, and change them. |
| **Start by itself** | At a time, when a new file comes, or when a new email comes. |
| **Gmail, Calendar and Drive** | Reads, drafts and adds events [directly](docs/google.md). It cannot send or delete. |
| **Undo** | A timeline of every file it changed. Put back one or all. |
| **Get faster** | A job it has done before is repeated without the AI at every step; the AI only checks the result. |
| **Stay out of the way** | The [floating bar](docs/bar.md) hides by itself, never takes your keyboard and steps back during films and games. |
| **Listen and talk** | English, Urdu, Roman Urdu and many more. Choose the voice, its mood and its accent; an offline Urdu voice is included. |
| **Do several things at once** | Background tasks run side by side in hidden browsers while you or another task use the screen. A big job can be split between workers. |
| **Keep going** | Fallback models, a task queue, and questions you can answer by voice or from your phone. |
| **Remember and report** | Memory, learned steps, and a daily report of what it did. |
| **Speak your language** | The app itself is in English and Urdu, right to left. |
| **Use your phone** | An Android phone over your Wi-Fi, [without a cable](docs/phone.md). |
| **Help your AI tools** | An MCP server for Claude Code, Codex, the Claude app, Cursor, Windsurf, Gemini CLI, VS Code and LM Studio. |

[All features](docs/features.md) · [Commands](docs/commands.md)

## How it works

![The SeaDive loop: observe, think, check, act, verify, and repeat until done](assets/diagram-loop.svg)

![SeaDive components](assets/diagram-components.svg)

[Architecture, components and measured speed](docs/components.md)

## Safety and privacy

- Payments and destructive commands ask "Are you sure?" by default. You choose how often it asks.
- Commands the AI runs live in a locked space: your saved passwords and SeaDive's own files are not there for them, where your system allows that ([limits](docs/limits.md)). Its browser has a private line that other programs cannot use, and updates must carry SeaDive's signature.
- Moving your mouse pauses it. Every action is written to a local audit log.
- There is no account and no telemetry. With a local model, your screen stays on your computer. With an API model, screenshots go to that provider.

An agent that controls a computer can make mistakes. Start with `--mode dry-run` and read [Safety](docs/safety.md) and [Privacy](docs/privacy.md).

## Use it from Claude Code, Codex or Cursor

Install SeaDive, then choose **one** way:

- In SeaDive, press the plug button and **Connect** next to your program.
- In Claude Code, type `/plugin install seadive --marketplace qasimrazamalik-coder/seadive`.
- For the Claude app, open the `.mcpb` file for your system from [Releases](https://github.com/qasimrazamalik-coder/seadive/releases). It brings its own copy of SeaDive.
- In a terminal: `seadive connect claude-code --apply`, or `codex`, `cursor`, `claude-desktop`, `windsurf`, `gemini`, `vscode`, `lmstudio`.

Then say: *"Use SeaDive to open Notepad and write hello."*

[MCP tools, skill and HTTP API](docs/mcp.md)

## Documentation

| Start | Use | Understand |
|---|---|---|
| [Install](docs/install.md) | [Features](docs/features.md) | [How it works](docs/components.md) |
| [FAQ](docs/faq.md) | [Floating bar](docs/bar.md) | [Safety](docs/safety.md) |
| [Troubleshooting](docs/troubleshooting.md) | [Models](docs/models.md) | [Privacy](docs/privacy.md) |
| [Feedback](docs/feedback.md) | [Voice](docs/voice.md) | [Comparison](docs/comparison.md) |
| [Changelog](CHANGELOG.md) | [Google](docs/google.md) and [Phone](docs/phone.md) | [Limits and roadmap](docs/limits.md) |
| | [Vault](docs/vault.md) | [Commands](docs/commands.md) |
| | [MCP and API](docs/mcp.md) | |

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
