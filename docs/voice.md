---
title: "Voice control: 'Hey SeaDive' with local Whisper"
description: "Control your computer by voice in English, Urdu and more. Set up a local Whisper server, hands-free listening and offline voices."
---

# Voice

SeaDive can listen and talk. The listener and the voices can all run on your own computer.

**"Hey SeaDive", fully local:** run a Whisper server on your GPU, point `stt` at it, then start listening:

```sh
# whisper.cpp built with CUDA: whisper-server -m ggml-large-v3-turbo.bin --port 8080
seadive config            # set stt = "whispercpp@http://127.0.0.1:8080"
seadive listen            # say "Hey SeaDive, open my email". Say "stop" or "ruk jao" to stop a task.
```

- Any OpenAI-compatible Whisper server works too, e.g. `stt = "compat:Systran/faster-whisper-small@http://127.0.0.1:8000/v1"`.
- Whisper understands about 99 languages and detects which one you speak, so tasks can be given in Urdu, Arabic, Hindi, Chinese, Spanish and the rest.
- The app's mic offers 46 languages, and replies are read in a voice that matches the reply's language.
- Talking while SeaDive speaks cuts it off.

- Say "bol ke batao", "sunao" or "tell me out loud", or pass `--speak`, and answers are read out.
- **Hey SeaDive:** in the app, turn on **Always listening**. Then say "Hey SeaDive, …" and your task, with no hands. Talking while it speaks cuts it off.
- In the app, the mic uses your browser's speech recognition (Chrome or Edge, English or Urdu). Browsers without it send audio to your `stt` server, for example a local faster-whisper.
- Voices (`tts`):

  | Setting | Voice |
  |---|---|
  | `system` | Offline OS voice |
  | `piper:<voice.onnx>` | Offline neural voice; natural and fast, even on CPU |
  | `compat:kokoro/af_heart@http://127.0.0.1:8880/v1` | Kokoro-FastAPI on your GPU |
  | `openai:gpt-4o-mini-tts/alloy` | OpenAI |
