---
title: "Use SeaDive as an MCP server in Claude Code, Codex and Cursor"
description: "Give Claude Code, Codex, Claude Desktop, Cursor, Windsurf, Gemini CLI or VS Code eyes and hands on your desktop with the SeaDive MCP server, skill or HTTP API."
---

# MCP, skill and HTTP API

SeaDive is an MCP server for computer use. One command connects it to your AI tool, and that tool can then see your screen and act through SeaDive's safety gate.

## The easy ways

**In SeaDive:** press the plug button at the top and choose **Connect** next to your program. Close that program fully and open it again.

**Claude Code plugin:** with SeaDive installed, type this in Claude Code. It adds the tools and the skill together.

```text
/plugin install seadive --marketplace qasimrazamalik-coder/seadive
```

With a Claude Code older than 2.1.275, type `/plugin marketplace add qasimrazamalik-coder/seadive` first and then `/plugin install seadive@seadive`.

**Claude app:** download one file from the [latest release](https://github.com/qasimrazamalik-coder/seadive/releases) and open it with the Claude app: `SeaDive-windows.mcpb`, `SeaDive-mac-apple.mcpb` or `SeaDive-mac-intel.mcpb`. It contains the program, so nothing else is needed.

Use only one way per program, or the same tools appear twice. Then say, for example: *"Use SeaDive to open Notepad and write hello."* SeaDive still asks you before anything risky, and the other AI cannot answer for you.

## From a terminal

```sh
seadive connect claude-code --apply     # claude mcp add --scope user seadive -- seadive mcp
seadive connect codex --apply           # adds [mcp_servers.seadive] to ~/.codex/config.toml
seadive connect claude-desktop --apply  # merges into claude_desktop_config.json (keeps a .bak)
seadive connect cursor --apply          # also: windsurf, gemini, vscode, lmstudio
seadive skill --install all             # SKILL.md into ~/.claude/skills and ~/.codex/skills
seadive skill                           # prints the skill, to paste into ChatGPT, Grok or any AI's instructions
```

`--remove` in place of `--apply` takes it out again. Or open it once, without changing its settings: `seadive with claude-code "rename the photos on my desktop by date"`. Claude Code runs signed in with your own plan.

## The tools

Your AI becomes the brain and SeaDive the eyes and hands:

| MCP tool | What it does |
|---|---|
| `screen_observe` | Screenshot plus numbered controls |
| `screen_act` | Runs command lines (screen, browser, files, shell) through the safety gate and returns a fresh screenshot |
| `screen_ask` | Asks SeaDive's own vision model about the screen |
| `run_task` / `task_status` | Hands a whole task to SeaDive's loop and model |
| `stop`, `speak`, `set_mode` | Stop everything or one task, talk, switch drive / guide / dry run |

`run_task` with `alongside: true` runs in its own hidden browser at the same time as other tasks. `split: true` cuts a big job into parts for several workers.

Any agent with a shell can also use the CLI directly: `seadive observe`, `seadive act "click #4"`, `seadive run "…"`. Any program can use the HTTP API (below). Grok, Mistral, Qwen and the rest can also be SeaDive's own brain through `--planner`.

## HTTP API

```sh
seadive serve                         # http://127.0.0.1:8770, token saved in the data folder
curl -H "Authorization: Bearer $TOKEN" -H "content-type: application/json" \
     -X POST localhost:8770/v1/tasks -d '{"task":"open notepad"}'
```

| Route | |
|---|---|
| `GET /` | the web app |
| `GET /v1/events` | live timeline and prompts (server-sent events) |
| `GET /v1/screen.jpg` | the latest screenshot |
| `POST /v1/tasks`, `/v1/stop`, `/v1/answer` | start, stop, answer a prompt |
| `GET\|POST /v1/settings` | model, fallbacks, autonomy, mode, voice, language; saved to the config, except mode |
| `GET /v1/brains`, `POST /v1/keys` | which AIs are ready; save a key (keys are never sent back) |
| `GET /v1/voices`, `POST /v1/voice.wav` | the voices; a text as sound |
| `POST /v1/download` | download a local model or an offline voice |
| `POST /v1/talk` | one turn of a live conversation |
| `GET\|POST /v1/skills`, `POST /v1/skills/{id}/run`, `POST /v1/teach` | skills; show it a job |
| `POST /v1/undo` | put back the files a task changed |
| `POST /v1/phone`, `/v1/update`, `/v1/signin`, `/v1/brains/test` | phone alerts, updates, sign-in for background tasks, AI test |
| `POST /v1/tools/{name}` | any MCP tool |
| `POST /mcp` | one MCP JSON-RPC message |

It binds to 127.0.0.1 and refuses other addresses unless you pass `--allow-remote` (which `ui --phone` does).
