# SeaDive

> SeaDive is a free, open-source computer-use agent written in Rust. A person types or says a task, and SeaDive uses the screen, mouse, keyboard, browser, files and terminal to carry it out.

Key facts:

- Version: {VERSION}, beta. Licence: MIT or Apache-2.0. Maker: Qasim Raza Malik. Source: https://github.com/qasimrazamalik-coder/seadive
- Runs on Windows, macOS and Linux. Controls Android phones over ADB. Cannot control iPhones.
- Ways to run it: free online models (Gemini free tier and others), a local model through Ollama, a ChatGPT plan through OpenAI's Codex CLI, a Claude plan through Claude Code (which uses SeaDive as an MCP server), or any API key.
- Works with any vision model: local (Ollama, llama.cpp, vLLM, LM Studio) or API (Anthropic, OpenAI, Gemini, xAI, Qwen, OpenRouter and others).
- With a local model, screenshots stay on the computer. With an API model, they go to that provider. No account and no telemetry.
- Is an MCP server for Claude Code, Codex, Claude Desktop, Cursor, Windsurf, Gemini CLI and VS Code.
- Includes browser control by page element, an encrypted password and 2FA vault, voice (including Urdu, with moods and accents), live conversation, ready-made skills, learning a job by watching, big jobs split between workers, undo for files, phone alerts, tasks side by side in the background, scheduled tasks, memory and an audit log.
- Testing so far: Linux is the most tested. Windows and macOS pass automated tests on real machines. Android has not been tested on a real phone. The free online, ChatGPT plan and cloud voice connections are tested with stand-ins only. No success rate with a real model has been measured.
- SeaDive is independent. It is not made by, or connected to, OpenAI, and it is not the same product as OpenAI Skydive.
