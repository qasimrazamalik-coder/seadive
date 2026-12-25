---
title: "Limits: what is not tested or not built yet"
description: "An honest list of what SeaDive 0.11 cannot do yet and which parts have not run on real hardware."
---

# Limits

SeaDive 0.11 is a **beta**. It has been tested with a scripted stand-in model, not yet measured on real tasks with a real AI model, so no success rate is claimed.

- **New in 0.11:** the floating bar was tested on Linux X11 and shown on one real Windows laptop, where nobody has yet used it for daily work. It does not exist on macOS or Wayland. Repeating a known job, second tries and app memory are tested with a scripted AI and simulated apps.
- **The whole screen picture is still sent to the AI each time,** not only the part that changed. Sending less would be faster, but could cost accuracy, and that needs a measured score first.
- **The connect buttons** write the settings that each program documents. The Claude Code plugin was installed in a real Claude Code; the other programs, and the files for the Claude app, have been checked with the official checker but not used by a person yet.
- **New in 0.9 and tested only with stand-ins:** live conversation (with a fake microphone), phone alerts (with a stand-in ntfy server), updates from the app, splitting jobs, and the choice between cheap and strong models.
- **Showing it a job** is tested on Linux and the simulated app. On Windows and macOS the code compiles but has not been used by a person yet. A shown job can press the wrong thing if the screen looks different, so watch the first repeat.
- **Undo** covers SeaDive's own file commands, not shell commands, apps or websites, and not files over 200 MB.
- **New in 0.10 and tested only with stand-ins:** real-time voice (with a pretend Gemini), Gmail, Calendar and Drive (with a pretend Google), and the Android app. The app's encrypted line is tested with its real code, but the app has not run on a real phone. No real key or account has been used.
- **The window and the icon next to the clock** have not been used by a person on Windows yet.
- **The locked space works** with user namespaces on Linux, `sandbox-exec` on macOS and a restricted token on Windows. Some Linux systems, such as Ubuntu 24.04, do not allow it for normal programs; `seadive doctor` says so. There SeaDive uses `bwrap` when it is installed, and otherwise only checks the text of commands. `sudo` does not work inside it; `locked_space = false` turns it off.
- **A model that is tricked by a web page is still dangerous.** Your own files are not locked away, only SeaDive's. Other programs you run as yourself can still read SeaDive's folder. A vault made with `seadive vault init --passphrase-only` stays locked even then. Do not leave it alone with pages you do not trust, and use `careful` or `balanced` there.
- **The private browser line** is used by the app and all hidden browsers. A single command in a terminal (`seadive act`, `seadive run`) that opens a visible window still uses a random port, because that window has to stay open after the command ends. When two SeaDive programs run at once, the second one gets a browser that is not signed in.
- **Shared skills** are checked for words that need a second look. That is a help for your eyes, not a virus scanner.
- **The Urdu of the app** was written by an AI and has not been read by a native speaker yet. Technical messages from the system stay in English.
- **The Windows installer** is installed, started and removed on a real Windows machine (GitHub's) before each release. It is not signed yet.
- **Tested only with stand-ins since 0.8:** the Gemini, OpenRouter and Groq connections, Gemini voices and hearing, and the ChatGPT plan through Codex. The code follows their documentation, but no real key or plan has been used yet.
- **The offline Urdu voice was checked on a real Windows laptop** (about half a second per sentence). The Windows program also started, saw the screen and numbered the controls there.
- **Moods and accents are requests to the voice.** How natural Urdu or an accent sounds has not been judged by a listener.
- **The offline Urdu voice** does not run on macOS yet.
- **Windows Hello, fingerprint readers and phone codes have not run on real hardware.** Filling saved values, binding them to sites and apps, authenticator codes, unlocking with your own check or a spoken passphrase, and refusing wrong sites are tested on Linux, the simulated app and headless Chrome.
- **Windows has been used under Wine, plus automated checks on a real Windows machine (GitHub's).** Screen capture, numbered controls and PowerShell worked there and Windows OCR was found, but nobody has reported using SeaDive for daily work on a Windows PC yet. Windows Hello is unproven. On macOS the automated tests, screen capture and text reading work on a real Mac (GitHub's), but clicking and typing in real apps has not been tried. Android control is unit-tested against real `uiautomator` output but has not driven a phone yet.
- **Numbered controls on macOS are new and have not run on a real Mac**; if they fail, the model targets pixels. On Linux they come from AT-SPI, which needs the accessibility bus that GNOME, KDE and most desktops start. Set `SEADIVE_NO_ATSPI=1` to turn it off.
- **Multi-monitor capture on Windows and macOS has not run on real screens yet** (it type-checks against the same library). On Linux it always sees the whole desktop.
- **Wayland works on compositors that offer the wlroots protocols** (tested on Sway; window control is Sway only) and needs `grim`. GNOME and KDE do not offer them, so choose an X11 session there. The overlay, Esc twice and pausing when you touch the mouse do not work on Wayland.
- **Frames from another website** inside a page are not readable through `browser_*`; SeaDive says so and uses the screen for them.
- **`seadive listen` is tested with a recorded WAV file and a stand-in speech server, not with a real microphone or a real Whisper model yet.**
- **The overlay draws on Linux X11, where its look and click-through are tested.** The Windows version type-checks against the Windows API but has not run on Windows yet. macOS has no overlay yet.
- **iPhones can't be controlled** (an iOS restriction); the web app works on them as a remote.
- **The stop guard samples input every 12 ms.** A key tapped faster than that can be missed, but normal presses are caught.
- **Accuracy depends on the model.** Small local models miss more than large ones. Numbered controls and DOM-level browser commands help most.

## Roadmap

- Wayland on GNOME and KDE (desktop portals)
- Blink and head-turn liveness check for webcam face unlock
- Floating bar and overlay on macOS
- SeaDive from the ChatGPT and Claude websites, through a safe tunnel
- Send only the part of the screen that changed
- Success rates per model with the 50-task test (`bench/tasks.py`)
- An icon next to the clock on macOS and Linux
