# Changelog

## 0.8.0 (beta) - 2026-12-25

Choose your AI:

- **Choose your AI** panel in the app: free online models, a model on your computer, a ChatGPT plan, or Claude Code. Set up with clicks and saved for next time.
- `free`: free models that take over from each other when one reaches its limit.
- `codex:default`: your ChatGPT plan, through OpenAI's Codex CLI.
- `seadive with claude-code "task"`: Claude Code, signed in with your own plan, uses SeaDive.
- API keys can be pasted in the app. They are encrypted on Windows and readable only by you elsewhere.

Voice:

- Gemini and OpenAI voices with a mood, an accent and a speed. Urdu replies are written in Urdu script so they are pronounced right.
- `seadive voice get urdu`: an offline Urdu voice (Windows and Linux).
- Speech input through Gemini or Groq.

Doing several things at once:

- "… in the background" runs a task in its own hidden browser next to the others. Each task has its own stop.

Accuracy:

- Models that give positions on a 0-1000 scale (Qwen3-VL, Gemini, Gemma) are recognised. Before, the default local model needed `coords = "norm-1000"` to click in the right place.
- A click that misses the button it names goes to that button. Small targets get a second, sharper look.
- It checks the screen before saying done, and a stronger model can help when it is stuck (`strong`).

App:

- A moving sea and an orb that follow what SeaDive is doing and how loud the voice is. Clicks show on the live screen. All of it stays still when your system asks for less motion.

Changed defaults: replies are in the language you use (`reply_language = "auto"`, was English), and `coords` is `"auto"`.

Fixed: `seadive connect claude-code --apply` did not find Claude Code on Windows when it was installed with npm.

## 0.7.0 (beta) - 2026-12-22

First public release.

- Browser: drop-downs, uploads, tabs, pop-ups, waiting, shadow DOM and same-site frames.
- Windows: list, focus, maximize, minimize, restore and close.
- Questions in the middle of a task, answered by voice or in the app.
- Waits for a model that is down, and queues new tasks.
- Wayland on Sway and similar compositors.
- `seadive stop`, and Stop now closes an open question.
- The model cannot reach SeaDive's own vault, settings or logs.
- macOS: `/etc` and `/var` are now protected from deletion like the other system folders.
- Windows: command output in Urdu and other scripts is read correctly.
- Feedback button in the app.

## Before the first public release

- 0.6: numbered controls on Linux.
- 0.5: OCR, clipboard, screen recording, suggestions, overlay, "Hey SeaDive".
- 0.4: schedules, memory, audit log, background mode.
- 0.3: encrypted vault, 2FA codes, hands-free sign-in.
- 0.2: web app, browser control, files and shell, Android, fallbacks.
