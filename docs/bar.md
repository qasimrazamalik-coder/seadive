---
title: "The floating bar: an AI assistant at the top of your screen"
description: "SeaDive's floating bar sits under your camera, takes a task by text or voice, shows each step and hides by itself. How to move, hide, change or turn it off."
---

# The floating bar

The floating bar is a small bar at the top of your screen, under the camera. You write or say a task in it, it shows what SeaDive is doing, and it hides when you don't need it. It runs on Windows and on Linux with X11.

<p align="center"><img src="../assets/screenshot-bar.png" alt="The SeaDive floating bar at the top of a desktop, showing the step it is working on" width="92%"></p>

## Use it

| To | Do |
|---|---|
| Bring it out | Rest the pointer at the top edge of the screen, or press **Ctrl+Alt+Space** |
| Write a task | Click the bar, or press the shortcut once |
| Say a task | Press the shortcut twice, or say "Hey SeaDive" if you turned that on |
| Stop the work | Press **Stop** on the bar, or **Esc** twice |
| Move it | Drag it anywhere. It stays where you put it |
| Open the big window | Double-click it |

If another program already uses Ctrl+Alt+Space, SeaDive takes the next free one: Ctrl+Shift+Space, Ctrl+Alt+D or Ctrl+Alt+F9. **Settings → Floating bar** shows which one it is.

## Choose when it hides

Open **Settings → Floating bar** and pick one:

- **Always stay**
- **Hide right away** when nothing is happening
- **Hide after** 10, 20, 30, 45 or 60 seconds. 30 is the normal choice.
- **Turn it off**

A question for you always stays until you answer it. The bar keeps out of the way when a program uses the whole screen, such as a film, a game or a presentation.

## Good to know

- It never takes the keyboard away from the program you are typing in. It only listens to keys after you click it or press the shortcut.
- Only your own click counts as **Yes** on it. On Windows the system itself marks clicks that programs make. Linux does not, so there SeaDive ignores only its own clicks.
- A question that is too long to read on the bar opens in the big window.
- On Windows it is left out of the pictures the AI sees. On Linux that is not possible, so there it steps aside while SeaDive works on your screen. To show the bar in your own screenshots and screen sharing on Windows, set `bar_in_pictures = true`; then it steps aside in the same way.
- "Hey SeaDive" with the window closed is off until you turn it on under **Settings**. It keeps the microphone open while SeaDive runs, and needs a free Gemini or Groq key. See [Privacy](privacy.md).
- It adds little: on a Windows laptop the whole SeaDive program with the bar used about 7 MB of its own memory.
- It is not available on macOS or Wayland yet.

`seadive app --bar` starts only the bar, without the big window.
