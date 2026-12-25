---
title: "SeaDive models: Ollama, llama.cpp, Claude, GPT and Gemini"
description: "Which models work with SeaDive, how to run a vision model on your own GPU with Ollama, which API keys to set, and how fallbacks work."
---

# Models

SeaDive works with any vision model that has an OpenAI-compatible, Anthropic or Gemini API. With a local model, your screen never leaves your computer and there is no per-task cost. With an API model, screenshots go to that provider.

## The easy way: "Choose your AI"

Open the app (`seadive app`) and press ✨. There are four ways, and `seadive brains` shows which are ready.

| | Cost | Where your screen goes | What you do |
|---|---|---|---|
| **Free online** (`free`) | Free, with daily limits | Google; then OpenRouter's provider when that key is set | Press *Get a free key*, paste it |
| **On this computer** (`ollama:qwen3-vl:8b`) | Free | Nowhere | Install [Ollama](https://ollama.com), press *Download the model* |
| **ChatGPT plan** (`codex:default`) | Your Plus or Pro plan | OpenAI | Press *Sign in with ChatGPT*; needs [Codex](https://developers.openai.com/codex) |
| **Claude plan** | Your Pro or Max plan | Anthropic | Press *Open Claude Code* and type the task there |

<p align="center"><img src="../assets/screenshot-ai.png" alt="Choose your AI: free online, on this computer, ChatGPT plan or Claude plan" width="80%"></p>

- **Free tiers change often, and free-tier content may be used to improve the provider's products.** Do not use them for private screens. When one model reaches its limit, SeaDive goes to the next and comes back later.
- **ChatGPT plan:** SeaDive asks OpenAI's own Codex program one question per step, without tools or file access. You sign in to Codex yourself; SeaDive never sees the login. Each step starts a new program, so it is slower. It counts toward your plan's Codex limits.
- **Claude plan:** Anthropic does not allow other programs to send requests through a Claude plan, so SeaDive does not. Claude Code does the thinking and uses SeaDive's tools: `seadive with claude-code "rename my photos by date"`. In SeaDive itself, Claude works with an API key.

## By hand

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
| `free` | free tiers, one after the other | `GEMINI_API_KEY`, `OPENROUTER_API_KEY` |
| `codex:default` or `codex:<model>` | your ChatGPT plan, through Codex | sign in with `codex login` |
| `compat:<model>@<url>` | any OpenAI-compatible server | `SEADIVE_API_KEY` (optional) |

Keys come from environment variables, or from the app, which keeps them on your computer.

Set `fallbacks = ["ollama:qwen3-vl:4b", "anthropic:claude-haiku-5-5"]` in the config. When the first model is busy or down, the next one takes over mid-task. With only local models, nothing leaves your computer: there is no account and no telemetry.

| GPU memory | Try |
|---|---|
| 6-8 GB | an 8B vision model such as `qwen3-vl:8b`, or a 4B one for more speed |
| 12-16 GB | a 14B-class vision model |
| 24 GB+ | a 30B-class vision model |

Qwen3-VL, Gemini, Gemma and a few others answer on a 0-1000 grid instead of pixels. SeaDive knows them; for another model like that, set `coords = "norm-1000"`.

`strong = "anthropic:claude-sonnet-5-6"` names a stronger model that takes over for a few steps when the usual one is stuck.

`cheap = "gemini:gemini-3.5-flash-lite"` names a quick model for easy steps, where only text has to be read. Those steps are sent without a picture anyway (`skip_pictures = true`).

**Test this AI** in the ✨ panel shows it a picture with a red circle and checks the answer.

If a model on your computer does not fit in the free memory, SeaDive says so before loading it and offers a smaller one or a free online one.

## Configuration

`seadive config` prints the path and the current values; start from [`seadive.example.toml`](https://github.com/qasimrazamalik-coder/seadive/blob/main/seadive.example.toml). The app's Settings panel changes the model, fallbacks, autonomy, voice and language, and saves them there. Your comments and other lines stay as they are.
