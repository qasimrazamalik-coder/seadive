---
title: "SeaDive FAQ"
description: "Short answers about SeaDive - what it is, price, privacy, supported systems and models, safety, MCP, and how it relates to OpenAI Skydive."
---

# Frequently asked questions

## What is SeaDive?

SeaDive is a free, open-source computer-use agent written in Rust. You type or say what you want, and it uses your screen, mouse, keyboard, browser, files and terminal to do it.

## What is a computer-use agent?

A computer-use agent is an AI program that operates a computer the way a person does: it looks at the screen, then clicks, types and scrolls until a task is finished.

## Is SeaDive free?

Yes. The code is free under the MIT or Apache-2.0 licence. Running a local model costs nothing per task. Free online models work too, with daily limits. If you use an API model, you pay that provider.

## Can I use my ChatGPT Plus or Claude Max plan?

Yes, in two different ways. With a ChatGPT plan, SeaDive thinks through OpenAI's own Codex program, which you sign in to. With a Claude plan, you open Claude Code and it uses SeaDive to see and control the computer; Anthropic does not allow other programs to use a Claude plan directly. See [Models](models.md).

## Does SeaDive work offline?

Yes, with a local model through Ollama, llama.cpp, vLLM or LM Studio. You need the internet to download SeaDive and the model, and for tasks that use websites.

## Does SeaDive send my screen anywhere?

Not with a local model. With an API model, screenshots and task text go to the provider you chose. SeaDive itself has no account and no telemetry.

## Which systems does it run on?

Windows, macOS and Linux, and it can control Android phones over Wi-Fi or a cable. Linux is the most tested. Windows and macOS pass their automated tests on real machines, and Android has not been tested on a real phone yet.

## Which AI models work with SeaDive?

Any vision model with an OpenAI-compatible, Anthropic or Gemini API. That includes local models in Ollama and models from Anthropic, OpenAI, Google, xAI, Alibaba and OpenRouter.

## What hardware do I need?

SeaDive itself is small and needs no GPU. A local 8B vision model needs a graphics card with about 8 GB of memory. With an API model, any ordinary laptop will do.

## Is it safe to let an AI control my computer?

There is always some risk. By default, SeaDive asks before payments and destructive commands, never shows saved passwords to the model, logs every action and stops when you press Esc twice. Start in dry-run or careful mode and watch it work.

## Can I use SeaDive with Claude Code, Codex or Cursor?

Yes. SeaDive is an MCP server. Run `seadive connect claude-code --apply`, or use `codex`, `cursor`, `claude-desktop`, `windsurf`, `gemini`, `vscode` or `lmstudio` in its place.

## Is SeaDive an alternative to OpenAI Skydive?

It does a similar job in an open-source way, with any model, on more systems. SeaDive is independent and not connected to OpenAI. See the [comparison](comparison.md) for the differences, including where Skydive is ahead.

## How do I hide the bar at the top of the screen?

Open **Settings → Floating bar** and choose when it hides: right away, after 10 to 60 seconds, or never. You can also turn it off, or drag it somewhere else. [More about the bar](bar.md).

## How do I add SeaDive to Claude Code?

Install SeaDive, then type `/plugin install seadive --marketplace qasimrazamalik-coder/seadive` in Claude Code. Or press the plug button in SeaDive and choose **Connect** next to Claude Code. Both need only one of the two.

## How do I add SeaDive to the Claude app?

Download the file for your system, such as `SeaDive-windows.mcpb`, from the [latest release](https://github.com/qasimrazamalik-coder/seadive/releases) and open it with the Claude app. Claude asks before it installs it.

## Does it get faster when I repeat a job?

Yes. When you ask for exactly the same job again, SeaDive repeats the steps that worked without asking the AI at each one, and the AI only checks the result.

## Can I see what it did?

Yes. Press **Watch it again** under a finished job for a short film of the clicks and steps, and save it as a video if you like. Every action is also in a [log on your computer](features.md#audit-log).

## Can I undo what SeaDive did?

Files, yes: press **Undo** under the task, open the **Undo timeline** to put back a single change, or run `seadive undo`. It covers files SeaDive wrote, moved or deleted itself. A sent email, a purchase or a shell command cannot be undone.

## Can I teach it a job without writing anything?

Yes. Press **Show it a new job**, do the job once, check the steps and give it a name. It then repeats them.

## Can SeaDive control an iPhone?

No. iOS does not allow it. You can open the SeaDive web app on an iPhone and use it as a remote for your computer.

## How do I stop SeaDive?

Press Esc twice, press the red Stop button, or run `seadive stop` in any terminal. On Linux Wayland use the button or `seadive stop`.

## Which languages can I speak?

English, Urdu, Roman Urdu and many more, and it answers in the language you use. The app's microphone offers 46 languages. With a local Whisper server, SeaDive understands the languages Whisper supports, about 99.

## Who makes SeaDive?

[Qasim Raza Malik](https://github.com/qasimrazamalik-coder), a developer from Pakistan. Anyone can contribute.

## How do I suggest something or complain?

Use the [feedback page](feedback.md) or the **Feedback** button in the app.
