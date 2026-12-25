---
title: "SeaDive troubleshooting"
description: "Fixes for common SeaDive problems - no model, black screenshots, wrong clicks, missing numbered buttons, microphone, Windows warnings and Wayland."
---

# Troubleshooting

Run `seadive doctor` first. It checks capture, input, your model and voice, and says what is missing.

| Problem | What to do |
|---|---|
| "seadive is not recognized" | Close the terminal and open a new one. |
| Windows says it protected your PC | The program is not signed yet. Check it against `SHA256SUMS`, then choose **More info > Run anyway**. |
| A background task is not signed in | **Settings → Sign in for background tasks**: type the site, press the button, sign in, close that window. |
| No alerts on the phone | In the ntfy app, subscribe to exactly the topic shown in Settings, then press **Send a test**. |
| The microphone hears nothing | **Settings → Choose voice → Test my microphone** says what is wrong. |
| No model found | Start Ollama, or set your API key and open a new terminal. |
| It clicks the wrong place | Try a larger model. If clicks are off by a steady amount, set `coords = "norm-1000"` for models that use a 0-1000 grid. |
| "does not fit in this computer's free memory" | Close programs and browser tabs. On Windows, also keep some gigabytes free on drive C: its memory file lives there. Or use `ollama:qwen3-vl:4b`. |
| "locked space for commands: off" on Linux | Install `bubblewrap` (`sudo apt install bubblewrap`), then run `seadive doctor` again. |
| "another SeaDive program is using the signed-in browser" | Close the other SeaDive, or give the task to that one. |
| The app opens no window | Run `seadive app` in a terminal; it says why. |
| Buttons have no numbers | Numbers need the app's accessibility support. On macOS, allow **Accessibility** for your terminal. |
| Black or empty screenshot on Mac | Allow **Screen Recording** for your terminal, then restart it. |
| It cannot click on Mac | Allow **Accessibility** for your terminal. |
| Capture fails on Linux Wayland | Install `grim` on Sway-like desktops. On GNOME or KDE, log in with an X11 session. |
| Linux says a library is missing | `sudo apt install libxtst6 libxi6 libasound2t64 libxkbcommon0` (on older versions, `libasound2`). |
| It keeps pausing | It waits while you move the mouse or type. Let go and it carries on. |
| "Hey SeaDive" does nothing | `seadive listen` needs a running speech server; see [Voice](voice.md). |
| It asks too often, or too rarely | Change **Autonomy** in Settings; see [Safety](safety.md). |

Still stuck? [Report it](feedback.md) and paste what `seadive doctor` printed. Read it first and remove anything private.
