---
title: "SeaDive models: Ollama, llama.cpp, Claude, GPT and Gemini"
description: "Which models work with SeaDive, how to run a vision model on your own GPU with Ollama, which API keys to set, and how fallbacks work."
---

# Models

SeaDive works with any vision model that has an OpenAI-compatible, Anthropic or Gemini API. With a local model, your screen never leaves your computer and there is no per-task cost. With an API model, screenshots go to that provider.

```sh
ollama pull qwen3-vl:8b                                   # 8 GB GPU
seadive run -p ollama:qwen3-vl:8b "open notepad and write a haiku about the sea"
```

| `--planner` | Runs on | Key |
|---|---|---|
| `ollama:<model>` | your GPU, Ollama on 127.0.0.1:11434 | none |
| `llamacpp:<model>` | your GPU, llama.cpp `llama-server` on :8080 | none |
| `vllm:<model>` | your GPU, vLLM or SGLang on :8000 | none |
| `lmstudio:<model>` | your GPU, LM Studio on :1234 | none |
| `anthropic:<model>` | Anthropic (Claude) | `ANTHROPIC_API_KEY` |
| `openai:<model>` | OpenAI | `OPENAI_API_KEY` |
| `gemini:<model>` | Google Gemini | `GEMINI_API_KEY` |
| `xai:<model>` | xAI Grok | `XAI_API_KEY` |
| `qwen:<model>` | Alibaba DashScope | `DASHSCOPE_API_KEY` |
| `openrouter:<vendor/model>` | OpenRouter | `OPENROUTER_API_KEY` |
| `deepseek:` `mistral:` `groq:` `together:` | their APIs | `<VENDOR>_API_KEY` |
| `compat:<model>@<url>` | any OpenAI-compatible server | `SEADIVE_API_KEY` (optional) |

Set `fallbacks = ["ollama:qwen3-vl:4b", "anthropic:claude-haiku-5-5"]` in the config. When the first model is busy or down, the next one takes over mid-task. With only local models, nothing leaves your computer: there is no account and no telemetry.

| GPU memory | Try |
|---|---|
| 6-8 GB | an 8B vision model such as `qwen3-vl:8b`, or a 4B one for more speed |
| 12-16 GB | a 14B-class vision model |
| 24 GB+ | a 30B-class vision model |

Some models answer on a 0-1000 grid instead of pixels; for those set `coords = "norm-1000"`.

## Configuration

`seadive config` prints the path and the current values; start from [`seadive.example.toml`](https://github.com/qasimrazamalik-coder/seadive/blob/main/seadive.example.toml). The app's Settings panel changes the model, fallbacks, autonomy, mode and language while SeaDive runs.
