---
title: "Install SeaDive on Windows, macOS and Linux"
description: "Step-by-step SeaDive installation for Windows, macOS and Linux, with a download route and a one-line route, plus how to update and uninstall."
---

# Install SeaDive

SeaDive is one program with no account. Pick your system below. It takes a few minutes, plus the time to download a model if you want to run one locally.

## Windows

**Installer (easiest)**

1. Open the [latest release](https://github.com/qasimrazamalik-coder/seadive/releases) and download `SeaDive-Setup.exe`.
2. Open it. Windows may show "Windows protected your PC" because the program is not signed yet: choose **More info**, then **Run anyway**. You can check the file against `SHA256SUMS` on the release page first.
3. Choose a folder and press **Install**. If drive C is nearly full, pick another drive.
4. SeaDive opens in its own window, and a small [bar](bar.md) appears at the top of the screen. Later, open it from the Start menu. Closing the window leaves it running, so your schedules go on. To quit, right-click its icon next to the clock and choose **Quit**, or press **Settings → Close SeaDive**.

**One line**

1. Press the **Windows** key, type `PowerShell` and open it. You don't need administrator rights.
2. Copy this line, right-click in the window to paste it, and press **Enter**:

   ```powershell
   irm https://raw.githubusercontent.com/qasimrazamalik-coder/seadive/main/install.ps1 | iex
   ```

3. Wait for "SeaDive is ready", then close PowerShell and open it again.
4. Paste `seadive app` and press **Enter**. The app opens in its own window.

**Without installing**

1. Open the [latest release](https://github.com/qasimrazamalik-coder/seadive/releases) and download `seadive-x86_64-pc-windows-msvc.zip`.
2. Right-click the file and choose **Extract All**.
3. Open the extracted folder, click the address bar, type `powershell` and press **Enter**.
4. Paste `.\seadive.exe app` and press **Enter**.

## macOS

The macOS version passes its automated tests on a real Mac, but it has not been used for daily work yet.

1. Open **Terminal** and paste:

   ```sh
   curl -fsSL https://raw.githubusercontent.com/qasimrazamalik-coder/seadive/main/install.sh | sh
   ```

2. Open **System Settings > Privacy & Security** and allow your terminal under **Screen Recording** and **Accessibility**.
3. Open a new Terminal window and paste `seadive app`. If it says *command not found*, paste `~/.local/bin/seadive app`.

## Linux

1. Open a terminal and paste:

   ```sh
   curl -fsSL https://raw.githubusercontent.com/qasimrazamalik-coder/seadive/main/install.sh | sh
   ```

2. Open a new terminal and paste `seadive app`. If it says *command not found*, paste `~/.local/bin/seadive app`.

On GNOME or KDE, choose an **X11 / Xorg** session on the login screen. Wayland works on Sway and similar compositors and needs `grim`.

## Pick a model

SeaDive needs one AI model that can see images.

- **Free and private, on your own GPU:** install [Ollama](https://ollama.com), paste `ollama pull qwen3-vl:8b`, then set the model to `ollama:qwen3-vl:8b` in the app under **Settings**.
- **Through an API:** set your provider's key, for example `ANTHROPIC_API_KEY`, `OPENAI_API_KEY` or `GEMINI_API_KEY`, and pick that provider's model in **Settings**.

[All models and keys](models.md)

## Your first five minutes

```sh
seadive doctor    # is everything ready?
seadive demo      # watch a scripted task in a simulated app; it touches nothing
seadive app        # open the app
```

To use SeaDive from Claude Code, the Claude app, Codex or Cursor, see [MCP](mcp.md).

Then try something harmless: *"open notepad and write a haiku about the sea"*. To stop at any time, press **Esc** twice or the red **Stop** button.

## Install on another drive

The Windows installer asks for the folder. With the install line, set `SEADIVE_DIR` first, for example `$env:SEADIVE_DIR="D:\SeaDive"` in PowerShell. The program goes to `D:\SeaDive\bin` and all data to `D:\SeaDive\data`. For a portable copy, put an empty file named `portable` next to `seadive.exe`.

## Build from source

You need Rust 1.85 or newer.

```sh
cargo install --locked --git https://github.com/qasimrazamalik-coder/seadive
```

On Debian or Ubuntu, first run `sudo apt install libx11-dev libxtst-dev libxi-dev libasound2-dev libxkbcommon-dev`.

## Update

In the app, a message appears when a new version is out: press **Update**. Or press **Settings → Look for a new version**, run `seadive update`, or install again. Your settings, vault and memory stay.

## Uninstall

- **Windows, installer:** **Settings > Apps > SeaDive > Uninstall**. It asks before it deletes your settings and saved passwords.
- **Windows, install line:** delete the folder `%LOCALAPPDATA%\SeaDive`.
- **macOS and Linux:** delete `~/.local/bin/seadive`. `seadive config` shows where your data is.

Deleting the data folder also deletes your vault and memory, and that cannot be undone.

## Something wrong?

See [Troubleshooting](troubleshooting.md) or [tell us](feedback.md).
