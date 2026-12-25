---
title: "Command reference"
description: "The one-line commands the AI model writes in SeaDive, and the command-line programs you run yourself."
---

# Commands

## Commands the model writes

```text
Screen   click X Y ["label"] | click #N | double_click | right_click | move | drag X1 Y1 X2 Y2
         type "text" [enter] | press ctrl+t | scroll down 5 | open "url, file or app" | wait 500
Sign-in  type_secret "name" [enter] | type_otp "name" [enter] | type_otp "sms" | new_password "name" | save_totp "name" "key"
Browser  browser_open "url" | browser_read [part] | browser_find "words" | browser_click "[N]" | browser_type "[N]" "text" [enter] | browser_back
         browser_select "[N]" "option" | browser_upload "[N]" "file" | browser_scroll down 2 | browser_press "Enter"
         browser_wait "text" | browser_tabs | browser_tab 2 | browser_tab new | browser_tab close
Windows  windows | focus_window "title" | maximize_window | minimize_window | restore_window | close_window
See      read_text [X Y W H] | clipboard_get | clipboard_set "text"
Google   gmail_search "words" [N] | gmail_read "id" | gmail_draft "to" "subject" "text" | calendar_list [days] | calendar_add "title" "2026-12-31 15:00" [minutes]
         drive_search "words" | drive_read "id"      (only when Google is connected; nothing is sent or deleted)
Files    run "command" | write_file "path" "content" | read_file | list | mkdir | move_file | delete
Talk     say "…" | answer "…" | ask "…" | note "a fact to keep for this task" | done "…"
```

Some requests need no model at all and run in a fraction of a millisecond. Examples: "scroll down", "new tab", "zoom in", "go back", "open github.com", `press ctrl+t`, Roman Urdu like "neeche scroll karo" and Urdu like "نیا ٹیب کھولو".

## Commands you run

| Command | What it does |
|---|---|
| `seadive app` | Opens the app in its own window; on Windows with an icon next to the clock |
| `seadive app --bar` | Starts only the [floating bar](bar.md) |
| `seadive ui` | Opens the app in your browser |
| `seadive setup` | Tries the AIs that are ready here and chooses the first good one that can see |
| `seadive report [day]` | What was done, how long it took and where the time goes |
| `seadive run "…"` | Does one task |
| `seadive stop` | Stops every running task |
| `seadive doctor` | Checks capture, input, model and voice |
| `seadive demo` | Plays a scripted task in a simulated app; touches nothing |
| `seadive brains` | Which AIs can run SeaDive on this computer now |
| `seadive with claude-code "…"` | Opens Claude Code (or `codex`) with SeaDive's tools, on your own plan |
| `seadive voice list` / `voice get urdu` | Voices, and offline ones to download |
| `seadive skills` | Ready-made jobs and the ones you showed it |
| `seadive undo` | Puts back the files the last task changed |
| `seadive signin mail.google.com` | Signs you in once for background tasks |
| `seadive update` | Looks for a new version and installs it |
| `seadive listen` | Waits for "Hey SeaDive" |
| `seadive schedule` | Tasks on a timetable |
| `seadive memory` | What SeaDive remembers |
| `seadive vault` | Saved passwords, PINs and 2FA keys |
| `seadive audit` | Every action it took |
| `seadive connect claude-code --apply` | Sets it up in Claude Code, Codex and others; `--remove` takes it out |
| `seadive record` | Films the screen |
| `seadive bench` | Measures speed on your computer |

Add `--help` to any command for its options.
