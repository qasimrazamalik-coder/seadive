# SeaDive

> SeaDive is a free, open-source computer-use agent written in Rust. A person types or says a task, and SeaDive uses the screen, mouse, keyboard, browser, files and terminal to carry it out.

Key facts:

- Version: {VERSION}, beta. Licence: MIT or Apache-2.0. Maker: Qasim Raza Malik. Source: https://github.com/qasimrazamalik-coder/seadive
- Runs on Windows, macOS and Linux. Controls Android phones over ADB. Cannot control iPhones.
- Works with any vision model: local (Ollama, llama.cpp, vLLM, LM Studio) or API (Anthropic, OpenAI, Gemini, xAI, Qwen, OpenRouter and others).
- With a local model, screenshots stay on the computer. With an API model, they go to that provider. No account and no telemetry.
- Is an MCP server for Claude Code, Codex, Claude Desktop, Cursor, Windsurf, Gemini CLI and VS Code.
- Includes browser control by page element, an encrypted password and 2FA vault, voice, scheduled tasks, memory and an audit log.
- Testing so far: Linux is the most tested. Windows has been tested under Wine. macOS passes automated tests on a real Mac. Android has not been tested on a real phone. No success rate with a real model has been measured.
- SeaDive is independent. It is not made by, or connected to, OpenAI, and it is not the same product as OpenAI Skydive.
