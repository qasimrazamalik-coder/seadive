---
title: "SeaDive vault: passwords, PINs and 2FA the model never sees"
description: "How SeaDive stores passwords, PINs and authenticator keys, binds each one to its own site or app, and types them without showing them to the AI model."
---

# The vault

The vault is an encrypted file on your computer. SeaDive types saved values straight into the right site or app, and the AI model only ever sees the name of the entry.

```sh
seadive vault init                       # pick a passphrase of a few words you can say out loud
seadive vault add github --site github.com
seadive vault add bank-app --kind pin --app "MyBank"
seadive vault totp github --site github.com   # paste the key under the QR code, or the otpauth:// link
seadive vault test                       # shows which unlock method opens it on this computer
```

How it opens, tried in the order of `vault_unlock`:

| Method | What proves it is you |
|---|---|
| `windows-hello` | The Windows Hello prompt: your face (IR camera), fingerprint or Hello PIN |
| `fingerprint` | A fingerprint reader on Linux (`fprintd-verify`) |
| `command` | Your own check in `vault_unlock_command`, for example a webcam face match or a voice match. It passes when it exits 0. |
| `passphrase` | Typed, or spoken in the web app with **Hands-free** on |

After one check the vault stays open for `vault_unlock_minutes` (60 by default), and then SeaDive works with no questions:

- `type_secret "github"` types the saved password, but only if the page is github.com (or a subdomain), over https, in SeaDive's browser. A desktop app must have a matching window title. Look-alike sites such as `github.com.evil.io` are refused, and so are pages where it cannot tell the site.
- `type_otp "github"` types the current authenticator code. `type_otp "sms"` reads the newest code texted to the phone SeaDive can reach over adb.
- `new_password "shop"` makes a 20-character password at sign-up, saves it for that site and types it. If a password with that name existed, it is kept as "shop (previous)".
- `save_totp "github" "KEY"` saves the key a site shows while you set up 2FA, so SeaDive can finish the setup and every later sign-in.
- If something is not saved yet, you are asked once, and can save it for next time.

How it is stored: ChaCha20-Poly1305 encryption, with the key derived from your passphrase by Argon2id. For device unlock there is a second key. On Windows it is protected by your Windows account (DPAPI). On macOS and Linux it is a file only your account can read. So on those systems the face or fingerprint check controls when the vault opens; it is not extra encryption.

What to know:

- A webcam face match without depth or liveness can be fooled by a photo, and a voice match by a recording or a voice clone. Windows Hello's IR face check and fingerprint readers are much harder to fool, so prefer them.
- Saying a passphrase out loud can be overheard.
- Payments still ask "Are you sure?" unless autonomy is `unrestricted`, and you can answer by voice.
