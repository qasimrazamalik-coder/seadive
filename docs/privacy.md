---
title: "SeaDive privacy"
description: "What SeaDive stores on your computer, what goes to a model provider, and why there is no account and no telemetry."
---

# Privacy

**SeaDive has no account, no telemetry and no server of its own.** Its maker receives nothing about you unless you send feedback.

## What stays on your computer

Copies of files that tasks changed (for **Undo**, the last 20 tasks), the steps of finished jobs and how your apps behave, jobs you showed it, settings, API keys you pasted in the app (encrypted for your Windows account, or readable only by you on macOS and Linux), the encrypted vault, memory, schedules, the audit log, recordings and SeaDive's browser profile. `seadive config` shows where. Delete the data folder to remove all of it.

## What can leave your computer

| When | What is sent | To whom |
|---|---|---|
| You use an API model | Screenshots, control names, task text and command output | The model provider you chose |
| You use a **free** online model or voice | The same, and the provider may use it to improve its products | Google, OpenRouter or Groq |
| You use your ChatGPT plan | Screenshots, control names, task text and command output | OpenAI, through its Codex program |
| You use a cloud voice or speech service | Text to speak, or your recorded speech | That service |
| You use real-time voice | Your voice while the talk is open | Google |
| You connect Google | Searches, drafts and events go to Google; what SeaDive reads there goes to your AI | Google, and the model provider you chose |
| You use your phone | Its screen, over your own network, encrypted | Your computer |
| You use the app's microphone | Your speech | Google or Groq when you saved their key; otherwise the browser's maker. Choose under Voice → Hearing |
| You download a model or voice in the app | The download request | Ollama, GitHub or Hugging Face |
| You turn on GitHub memory sync | Your SeaDive notes | Your own GitHub repository |
| Once a day, and when you press *Look for a new version* | A question for the newest version number. Turn it off in Settings | GitHub |
| You turn on **phone alerts** | Task names, results and questions, never passwords | ntfy.sh, or your own ntfy server. Anyone who knows your secret topic can read them |
| You connect an MCP client | Screenshots and results it asks for | That client and its model |
| A task uses websites | Whatever the task does there | Those websites |

**Answers from your phone** are off until you turn them on. Then anyone who knows the secret name could also say yes to "Are you sure?", so keep it to yourself. Payments, wipes, passwords and codes can only be answered at your computer.

**Watch it again** keeps pictures of your screen from the last three jobs in memory only. They are gone when SeaDive closes, unless you save a video. Look at a video before you share it.

**"Hey SeaDive" with the window closed** is off until you turn it on. Then the microphone stays open while SeaDive runs, and what it hears after a sound is sent to Google or Groq to be written down.

**Show it a job** records which buttons you press and what you type, on your computer only. Password fields are not recorded. Check the list of steps before you save it.

With a local model, a local voice and local Whisper, no screenshot, text or speech leaves your computer.

## Secrets

Saved passwords, PINs and codes are never sent to a model or written to the log. A model can still see anything else visible on your screen, so close private windows before you start a task with an API model.
