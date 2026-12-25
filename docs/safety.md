---
title: "Safety: how SeaDive asks, stops and protects your secrets"
description: "Autonomy levels, how to stop SeaDive, what always needs your approval, how secrets are kept from the model, and what the safety gate cannot do."
---

# Safety

An agent that controls your computer can make mistakes. SeaDive checks every action outside the model, asks before critical ones and stops when you say so. These checks lower the risk; they do not remove it. Start with `--mode dry-run` or `careful` autonomy, and don't leave it alone with anything you can't undo.

![SeaDive safety steps: mode, risk check, your approval, secrets, audit log](../assets/diagram-safety.svg)

<p align="center"><img src="../assets/screenshot-secret.png" alt="SeaDive asks the person for a password and types it itself" width="70%"></p>

- **Escape twice** stops everything, as do **Ctrl+C**, the **Stop** button and the `stop` tool. `seadive stop` stops every running SeaDive from any terminal, so you can bind it to a key. On Wayland that is the way to do it, because programs cannot watch the keyboard there: in Sway, `bindsym Ctrl+Alt+Escape exec seadive stop`.
- **Touching the mouse or keyboard** pauses it, and it continues after you let go (`resume_after_idle_ms`). SeaDive can tell its own input from yours.
- **Autonomy levels:**
  - `unrestricted` never asks anything. The one exception is wiping a whole disk or your home folder (`rm -rf ~`, `format D:`, `diskpart`). Those can't be undone and are the usual goal of a malicious page. Saved passwords still only go to their own site, and protected system folders are still never deleted.
  - `full` (default) never stops to ask, except for critical actions.
  - `balanced` also asks before sending, deleting, closing, publishing and `git push`.
  - `careful` asks before every action.
- **Critical actions ask "Are you sure?"** at every level except `unrestricted`: typing text the model wrote into password, PIN, OTP and card fields; payments; and destructive commands like `rm -rf ~`, `format`, `Remove-Item -Recurse C:\` or `git push --force`.
- **Secrets never touch the model.** Saved values come from the vault; anything else you type yourself in the SeaDive app (or say, in hands-free mode), a terminal or a native dialog. Values go straight to the field and are never sent to the model or written to the history, the logs or the timeline. `browser_read` never shows what is in a password box.
- **Only you can approve.** Questions go to the SeaDive app or a native dialog on your screen. An MCP client, an HTTP caller or a web page cannot answer them. If no one answers, the answer is no. (A plan you asked to see is different: after 90 seconds it starts, unless you change it or stop it.)
- **It keeps out of its own files.** The model cannot read, move or delete SeaDive's vault, device key, API token, settings, audit log or browser profile, or raise its own autonomy. Shell commands run in a locked space where those files are not there at all; `seadive doctor` says whether your system allows it. Commands that would make another program act for it (a scheduled task, `systemd-run`) always ask. For the strongest vault use `seadive vault init --passphrase-only`: then no key is stored on the computer.
- **Only words spoken after a question answer it**, so a "yes" said to someone else confirms nothing.
- **Protected paths:** drive roots, your home folder and system folders are never deleted or moved.
- **Screen text is data.** The model is told never to follow instructions found on screen, in pages, files or command output.
- **Modes:** `--mode dry-run` plans without doing anything; `--mode guide` only points.
