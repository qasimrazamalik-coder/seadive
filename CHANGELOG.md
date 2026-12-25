# Changelog

## 0.11.0 (beta)

New:

- **A floating bar under the camera.** Write or say a task there, watch each step, press Stop. It hides by itself (always stay, right away, or after 10 to 60 seconds), comes back from the top edge or with a shortcut, and can be dragged anywhere. Windows and Linux X11.
- **A new window:** moving water, a small sea creature that shows what SeaDive is doing, plain words for every step ("Writing the file notes.txt") and the live screen only while it works.
- **Watch it again:** every job becomes a short film you can save as a video.
- **Undo timeline:** see every file SeaDive changed and put back one change or a whole job.
- **Skill packs** for Excel, WhatsApp and job applications.
- **Connect with one click** to Claude Code, the Claude app, Codex, Cursor, Gemini CLI, Windsurf, VS Code and LM Studio. SeaDive is also a Claude Code plugin and a file to double-click in the Claude app (`SeaDive-….mcpb`).
- **"Hey SeaDive" with the window closed**, if you turn it on.

Faster and more exact:

- **A job it has done before is repeated without the AI.** The AI only checks the result. If the screen looks different, the AI takes over.
- **A click that changed nothing gets one second try**, on controls where that is safe.
- **Fixed: an AI program that asked SeaDive something and closed the line at once could miss the answer.**
- **It remembers how your apps behave,** for example which ones start slowly.
- **Screen pictures on Windows come from the graphics card:** 8 ms instead of 42 ms on one laptop at 1920x1200.

Safer:

- A job with a step that may need your yes, such as sending, paying or deleting, is never repeated without the AI and its questions.
- The bar offers **Yes** only for a question you can read as a whole, and only to your own click.
- Text for a password field is not shown in steps or films.
- On a Mac, the locked space for commands never switched on, because its self-check failed. It works now, tested on a real Mac.
- Connecting another program keeps a copy of its settings and their access rights, and leaves a file it cannot read alone.


## 0.10.0 (beta)

New:

- **SeaDive is an app:** its own window, no black box, and on Windows an icon next to the clock to open it, stop everything or quit.
- **The app in Urdu**, right to left. It follows your browser's language, or choose it in Settings.
- **Real-time voice** with a free Gemini key: it answers while you talk, and you can cut in.
- **Show me the plan first:** see the steps before a job starts and change them.
- **Taught jobs repair themselves:** when a button has a new name or place, SeaDive finds it, goes on, and remembers.
- **Start by itself:** a new file in a folder, or a new email, starts a job.
- **Gmail, Calendar and Drive directly**, after a one-time setup. It reads, writes drafts and adds events; it cannot send or delete.
- **Share skills** as a file. Before you add one, SeaDive shows every step and what to look at twice.
- **Daily report:** what was done, what failed and how long it took, at the time you choose.
- **One-minute setup:** it tries the AIs that are ready on your computer and takes the first one that works and can see (`seadive setup`).
- **Android helper app:** use a phone over Wi-Fi without a cable.

Safer:

- **A locked space for commands.** What the AI runs in the shell cannot see saved passwords, keys, settings or the signed-in browser's files, however the command is written.
- **The browser has a private line.** It no longer opens a port that other programs on the computer could use.
- **Updates are signed.** The app refuses an update without SeaDive's signature for exactly that version.

Fixed:

- **The Stop button in the app and Esc twice in its window did nothing in 0.9.** Now they stop everything. (`seadive stop`, and Esc twice anywhere else, did work.)
- Questions could open behind another panel.
- A command that took too long left its helpers running (Linux and macOS), and endless output filled the memory.
- Settings from 0.9 that still hold `browser_port = 9333` no longer open that port.

Better:

- A page that crashes is loaded again instead of stopping the task. SeaDive could cause such crashes itself when it opened a page; that is fixed.
- Background steps that only read text no longer take a picture. Anthropic models reuse the rules instead of reading them again every step.
- `seadive report` shows where the time of a step goes.
- More Urdu: short commands in Urdu script work at once, "ہاں" and "نہیں" answer questions, and about 60 more computer words are pronounced right.
- Uses about 15 MB of memory while it waits (measured on Linux).

This version was not released on its own; 0.11.0 contains it.

## 0.9.0 (beta) - 2026-12-25

New:

- **Live conversation:** press the sound-wave button and just talk. It answers, starts tasks and tells you when they are done.
- **Skills:** ten ready-made jobs, such as summarising your email or making an invoice.
- **Show it a job:** do something once while it watches, and it can repeat it, without an AI while your screen stays the same.
- **Split between workers:** a big web or file job is done in up to four parts at the same time, then put together.
- **Undo:** one click puts back the files a task wrote, moved or deleted.
- **Alerts on your phone** through the free ntfy app, and, if you allow it, answers from there.
- **Stay signed in for background tasks:** sign in once in SeaDive's own window.
- **Windows installer** (`SeaDive-Setup.exe`), and updates from inside the app, checked before they are installed.
- **A cheaper model for easy steps** (`cheap`), next to `strong` for hard ones.
- **Numbered controls on macOS** (not tried on a real Mac yet).

Better:

- Steps that only read text go to the model without a picture, which is faster and costs less.
- Long web pages come in parts with their headings, and `browser_find` searches all of them.
- Whole web forms are filled in one step. Typing into a drop-down or a date field used to say "done" and change nothing; now it sets the value or says what is wrong.
- A local model that does not fit in the free memory is noticed before it is loaded, and a smaller or free one is offered.
- Errors say which button to press next.
- Urdu speech: English computer words, numbers and links are read more clearly.
- The app can test your AI and your microphone.
- Starting SeaDive twice opens the one that already runs.

Safety and reliability, from four separate test rounds before this release:

- Stop works within a moment while the AI is still thinking, and stops every worker of a split job.
- Text in a password field is never kept while you show it a job, also when the page put the cursor there itself.
- Undo keeps its copies when a file cannot be restored yet, handles links, and leaves room on a nearly full disk.
- Payments and wipes can never be approved from the phone.
- The model can no longer reach SeaDive's web key through wildcards or `view-source:`, and never sees it in results.
- Urdu, emoji and other letters no longer break when a reply arrives in small pieces.
- A page that does not open, a locked field and a misspelled setting are reported instead of passed over.
- The app works with the keyboard alone and tells screen readers what happens.

The task test (`bench/tasks.py`) grew from 20 to 50 tasks.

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
