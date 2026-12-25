---
title: "SeaDive features: what the computer-use agent can do"
description: "Everything SeaDive can do: use any app, drive Chrome by element, sign in from an encrypted vault, run on a schedule, remember, talk, and control Android."
---

# Features

SeaDive is an open-source computer-use agent: you give it a task in plain words and it uses your screen, mouse, keyboard, browser, files and terminal to do it. This page lists every feature. For what has and has not been tested, see [Limits](limits.md).

| | |
|---|---|
| **Use any app** | Clicks, double and right clicks, drags, typing, shortcuts and scrolling. On Windows (UI Automation), Linux (AT-SPI: GTK, Qt, Firefox, Chrome, LibreOffice…), macOS (Accessibility) and Android every button and field gets a number drawn on the screenshot, so the model writes `click #7` instead of guessing pixels. |
| **Drive the browser exactly** | Chrome, Edge, Brave or Chromium are driven through the DevTools protocol. `browser_read` lists every link, button and field as `[N]` under its heading and returns the page text; long pages come in parts and `browser_find` searches them. Clicks are real mouse events, so React and other framework sites respond as they would to a person. It also handles drop-downs, file uploads, tabs, pop-ups, pages that load late, shadow DOM and same-site frames. |
| **Floating bar** | A small bar under the camera takes tasks, shows each step and hides when you don't need it. [How it works](bar.md). |
| **Control windows** | Lists, focuses, maximizes, minimizes, restores and closes windows by title. |
| **Code and work with files** | It can run commands (PowerShell on Windows, sh elsewhere) and read their output. It can create, read, move and list files and folders, and build, test, `git commit` and `gh repo create` a project. Its own delete command uses the Recycle Bin or Trash; shell commands like `rm` do not. |
| **Keep going** | There is no step limit. Each model gets retries, then the next fallback model takes over. If every model is down in the middle of a task, it waits up to 30 minutes for one to come back. If you touch the mouse it waits for you to finish, then carries on. When it needs a fact only you know, it asks, takes your answer by voice or in the app, and carries on. New tasks wait in a queue instead of fighting over the mouse. |
| **Do several things at once** | Say "… in the background" or tick **Run in background**, and a task runs in its own hidden browser next to the others, up to four at a time. It can use the web, files and the shell, not your screen. Each one has its own picture and stop button. **Settings → Sign in for background tasks** opens their browser once so you can sign in; they stay signed in after that. |
| **Split a big job** | Tick **Split between workers**. The model cuts the job into two to four parts that do not need each other, each runs in the background, and you get one result. Good for "compare these three shops", not for one long form. |
| **Ready-made skills** | Jobs behind the squares button, in packs: everyday, email, Excel (explain, clean up or report on a sheet), WhatsApp (read what is new, write a message), job applications (cover letter, does this job fit me) and office. |
| **Repeat known jobs** | When you ask for exactly the same job again, SeaDive repeats the steps that worked, without the AI, and the AI only checks the result. If something looks different, the AI takes over. Turn it off under **Settings**. |
| **Watch it again** | Each finished job is a short film with the clicks and the steps. Press **Save as a video** to keep it. The last three jobs are kept in memory and are gone when SeaDive closes. |
| **Learn by watching** | Press **Show it a new job**, do it once, and check the list of steps. It repeats them without an AI. When a button has moved or changed, the AI takes over from there. Passwords are not recorded; it asks for them. Windows, macOS and Linux X11. On Linux, click into each field of a login page: when it cannot tell the fields apart, it treats the text as a password. |
| **Repair taught jobs** | When a button has a new name or place, SeaDive finds it by its name, or asks the AI for that one step, and goes on without it. After the job went through to the end, the skill remembers. A name that is riskier than before ("Delete all" for "Delete") is never taken by itself. |
| **Share skills** | **Save as a file to share** makes a small text file. **Add from a file or link** shows every step first and points out money, passwords, sending, deleting, commands and links. |
| **Show the plan first** | Tick **Show me the plan first**. Change, remove or add steps and press Start. After 90 seconds it starts by itself. |
| **Undo** | After a task, **Undo** puts back files that SeaDive's own file commands wrote, moved or deleted. A file you changed afterwards is left alone. What a shell command or an app did cannot be undone; the result says so. **Settings → Undo timeline** lists every change and puts back one or all. |
| **Sign in with no hands** | An encrypted vault holds your passwords, PINs and authenticator keys. After one check (Windows Hello face or fingerprint, a Linux fingerprint reader, your own face or voice check, or a spoken passphrase) SeaDive types them and makes the 6-digit 2FA codes itself. It can also read codes texted to your Android phone, create strong passwords at sign-up and set up 2FA. Each value only goes to the site or app it belongs to, and the model never sees it. |
| **Ask before what matters** | By default, payments and destructive commands ask "Are you sure?" (see [Safety](safety.md) for the levels). You can answer by voice ("yes" / "haan", "no" / "nahi"). |
| **Tell your phone** | With the free ntfy app, you get a message when a long task ends or a question waits. If you allow it, you can answer yes or no from the phone. See [Privacy](privacy.md) first. |
| **Talk** | Have a live conversation, or ask by voice in English, Urdu or Roman Urdu. It answers out loud, with a mood and an accent you choose: Gemini, OpenAI, an offline Urdu voice, Kokoro on your GPU, or your OS voice. See [Voice](voice.md). |
| **Use the AI you have** | Free online models, a model on your computer, a ChatGPT plan through Codex, a Claude plan through Claude Code, or any API key. See [Models](models.md). |
| **Check itself** | It looks at the screen before saying done, looks closer at small targets, can call a stronger model when it is stuck, and can use a cheaper one for easy steps. |
| **See more, edit more** | `read_text` reads every word on the screen, or in one area, exactly. It uses OCR: Windows' built-in OCR, Apple Vision on Mac, or Tesseract. `clipboard_get` / `clipboard_set` copy and paste whole texts at once. An overlay ring shows where it is about to click. |
| **Record** | `seadive record --seconds 30` films the screen to MP4. With `record_tasks = true`, every task is saved as a short video. |
| **Suggest** | With `suggest_every_min = 15`, it looks at your screen now and then and offers one thing it could do, like "Fix the error on line 12". The offer has a **Do it** button. It only offers; nothing runs until you tap it. |
| **Work beside you** | With `background = true`, SeaDive works only in its own hidden browser, files and the shell, and never moves your mouse. You keep using the computer while it works. |
| **Every screen** | `monitor = "all"` sees and uses every monitor as one desktop; a number picks one. |
| **Remember and learn** | Notes about you (typed, or imported from ChatGPT, Claude and GitHub) and the steps of finished tasks make the next similar task faster. |
| **Start by itself** | **Settings → Do it by itself:** at a time, when a new file comes into a folder (`~/Downloads *.pdf`), or when a new email fits a Gmail search. When no AI answers, it tries the same file again a little later. |
| **Report** | **Settings → Daily report** shows what was done, what failed and how long it took. Choose a time and it comes to the app and your phone. |
| **Gmail, Calendar, Drive** | Direct and exact, after a [five-minute setup](google.md). |
| **Run on a timetable** | "Every morning at 9, check my email and summarise it". Runs while SeaDive is open. After `seadive schedule startup` it also starts with your computer. |
| **Run anywhere** | Windows, macOS, Linux, and Android phones, over Wi-Fi with the helper app or with ADB. The app works in your phone's browser over Wi-Fi and can be added to your home screen. |
| **Plug into your AI** | Works with Claude Code, the Claude app, Codex, Cursor, Windsurf, Gemini CLI, VS Code and LM Studio over MCP, or as a skill. The plug button connects each with one click. [How](mcp.md). |

## On your phone

- **Remote control your PC from your phone:** run `seadive ui --phone`, then open the printed `http://<your-pc>:8770/#token=…` link on your phone (same Wi-Fi), on Android or iPhone. Add it to the home screen and it opens like an app. You can watch the screen live, give tasks by voice, press Stop, and approve or type secrets.
- **Control an Android phone without a cable:** with the [SeaDive Helper app](phone.md).
- **Control an Android phone with ADB:** turn on USB debugging (or pair it over Wi-Fi with `adb pair`), then:

  ```sh
  seadive --device android run "open WhatsApp and read me the last message, bol ke batao"
  ```

  It reads the phone's own accessibility tree, so buttons get numbers just as on Windows. Taps, swipes, typing, Back, Home and Recents all work. It needs no app on the phone and no root.
- **iPhone:** iOS does not let other apps or computers control it, so SeaDive can't drive an iPhone. The web app still works on iPhone as a remote for your computer.

<p align="center"><img src="../assets/screenshot-phone.png" alt="SeaDive on a phone" width="60%"></p>

## Scheduled tasks

```sh
seadive schedule add "daily 09:00" check my email and summarise it --speak
seadive schedule add "weekdays 08:30" open my calendar and tell me today's meetings
seadive schedule add "every 2h" tidy my Downloads folder into folders by file type
seadive schedule add "once 2026-12-24 18:00" remind me to call home
seadive schedule list            # also in the app: Settings > Scheduled tasks
seadive schedule startup         # start `seadive daemon` when you sign in
```

Tasks run one at a time while `seadive daemon`, `seadive ui` or `seadive serve` is running. A task that was due while the computer was off runs once when SeaDive starts. The result of each run is kept next to its schedule.

## Memory

SeaDive gives the model the few notes that fit each task, plus the commands that finished a similar task before. So repeated tasks get faster and more accurate.

```sh
seadive memory add "I prefer short emails"
seadive memory import chatgpt  chatgpt-export.zip   # ChatGPT: Settings > Data controls > Export
seadive memory import claude   claude-export.zip    # Claude: Settings > Privacy > Export data
seadive memory import notes    D:\notes            # Markdown or text, e.g. a cloned GitHub repo
seadive memory sync --repo YOUR-NAME/seadive-memory   # a private GitHub repo
seadive memory search github
seadive memory stats
```

- **ChatGPT and Claude exports:** SeaDive takes saved memories when the export has them. From each chat it keeps the title and what you asked, never the replies, newest chats first (`--limit 500`).
- **GitHub sync:** pulls what your other computers saved, then pushes what this one learned. Set `memory_github` to sync after every finished task. It uses your own git sign-in, and two computers merge cleanly.
- **Location:** memory lives in the data folder, or wherever `memory_dir` points (any drive). It is plain JSON lines, about half a kilobyte per ten notes.

## Audit log

Every action, task, schedule and vault unlock is one line in `data/audit/<day>.jsonl`. Saved values never appear in it, only names and where they were typed.

```sh
seadive audit                 # today
seadive audit --day 2026-12-20 --last 200
seadive audit --verify        # proves no line was changed or removed (hash chain)
```
