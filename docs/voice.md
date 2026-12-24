---
title: "Voice control: 'Hey SeaDive' with local Whisper"
description: "Control your computer by voice in English, Urdu and more. Set up a local Whisper server, hands-free listening and offline voices."
---

# Voice

SeaDive can listen and talk. The listener and the voices can all run on your own computer.

## Choose a voice

In the app: **Settings → Choose voice, mood and accent**. Tap a voice to hear it.

| Voices | Urdu | Mood and accent | Cost |
|---|---|---|---|
| **Gemini**, 30 voices | Yes (a preview language at Google) | Yes | Free key, daily limit |
| **Offline (Piper)** | Yes: `seadive voice get urdu`, one male voice | No | Free, no internet |
| **This browser** | In Edge, which has natural Urdu voices | No | Free |
| **Windows / macOS / Linux** | Only if you installed one | No | Free, simple sound |
| **OpenAI** | Yes | Yes | Paid key |

- **Mood** is *Fits the words* by default: cheerful when something worked, gentle when it did not. You can fix one, such as calm or storyteller. The model can also choose a feeling for each reply.
- **Accent:** Pakistani, Lahori Punjabi, British, American and more. These are directions to the voice, so how well they work differs from voice to voice.
- **Urdu:** ask in Urdu script or Roman Urdu ("file kholo"). Spoken replies are written in Urdu script, because voices read that correctly.

## Live conversation

Press the sound-wave button next to the microphone and talk. There is no wake word, and talking while it speaks cuts it off. Ask questions, give it tasks ("open my email"), start more while others run, or say "stop". Say "bye" or "khuda hafiz", or press **End conversation**, to finish. It needs a microphone, and one of the ways of hearing below.

If it does not hear you, press **Test my microphone** in the voice panel.

## Hearing

The microphone in the app uses a free Gemini or Groq key when you saved one, and otherwise your browser. The sound goes to that company. For a listener that stays on your computer, use Whisper:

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
- `seadive listen` is always on, so it uses only the `stt` you set yourself, never a saved key by itself.
- Voices (`tts`):

  | Setting | Voice |
  |---|---|
  | `system` or `system:<name>` | Offline OS voice |
  | `gemini:gemini-3.8-flash-tts/Aoede` | Gemini, with mood and accent |
  | `piper:<voice.onnx>` | Offline neural voice; natural and fast, even on CPU |
  | `compat:kokoro/af_heart@http://127.0.0.1:8880/v1` | Kokoro-FastAPI on your GPU |
  | `openai:gpt-4o-mini-tts/alloy` | OpenAI |

- `tts_urdu` sets another voice for Urdu, `voice_tone`, `voice_accent` and `voice_speed` set how it sounds. `seadive voice list` shows every voice.
- `stt` can also be `gemini:gemini-3.5-flash-lite` or `groq:whisper-large-v3-turbo`.
