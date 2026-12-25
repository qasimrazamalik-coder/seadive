---
title: "SeaDive vs Skydive, DeskDive, Freefall, Opendive and localdive"
description: "A sourced comparison of open-source computer-use agents and OpenAI Skydive - systems, models, MCP, browser control, vault, scheduling and limits."
---

# How SeaDive compares

SeaDive is made by one developer, so read this page with that in mind. It uses each project's own public page or news reports, checked on **22 December 2026**. "Not described" means the page we read doesn't mention it, not that it is missing. All of these projects move fast, so [tell us](feedback.md) if something is out of date.

| | SeaDive 0.11 | OpenAI Skydive | DeskDive | Freefall | Opendive | localdive |
|---|---|---|---|---|---|---|
| Open source | MIT or Apache-2.0 | No | MIT or Apache-2.0 | MIT | MIT | Apache-2.0 |
| Written in | Rust | n/a | Rust | Swift, Python | TypeScript, Electron | Python |
| Systems | Windows, macOS, Linux, Android | macOS | Windows, macOS, Linux | macOS; Windows and Linux in preview | Linux; macOS and Windows experimental | Windows, macOS, Linux |
| Models | Any, local or API | OpenAI's own | Any, local or API | Several APIs and local servers | Gemini, OpenAI and others | Local first |
| MCP server | Yes | Not described | Yes | Yes | Not described | Yes |
| Browser control by page element | Yes | Not described | Not described | Not described | No | Not described |
| Password and 2FA vault | Yes | Not described | Not described | Not described | Not described | Not described |
| Scheduled tasks | Yes | Not described | Not described | Not described | Not described | Not described |
| Live voice | Yes, with a free Gemini key | Yes | Yes | Preview | Yes | Not described |

## Where the others are ahead

- **OpenAI Skydive** is a finished product with its own fast model that understands the live screen.
- **DeskDive** has been measured on real Windows, macOS and Linux desktops, including KDE Wayland.
- **Freefall** has a native Mac app and keeps keys in the macOS Keychain.
- **Opendive** is validated on GNOME Wayland, which SeaDive does not support.
- **localdive** ships ready-made local model profiles for small and large computers.

## When SeaDive fits

- You want one small program with a browser driver, a vault, schedules and memory built in.
- You want to choose the model, or keep everything on your own computer.
- You want your coding assistant to use the desktop through MCP.
- You are happy to try a beta and report problems.

SeaDive's design learned from the four open-source projects above; see [NOTICE](https://github.com/qasimrazamalik-coder/seadive/blob/main/NOTICE). SeaDive has no connection to OpenAI, and Skydive is OpenAI's name.

**Sources:** [DeskDive](https://github.com/lymvista/DeskDive), [Freefall](https://github.com/walidboulanouar/freefall), [Opendive](https://github.com/BOT-HARI-01/opendive), [localdive](https://github.com/EschatiaLabs/localdive), [DataCamp on Skydive](https://www.datacamp.com/blog/openai-skydive), [ITPro on Skydive](https://www.itpro.com/artificial-intelligence/agentic-ai/everything-you-need-to-know-about-skydive-openais-new-computer-agent).
