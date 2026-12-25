---
title: "Control your Android phone from your computer with SeaDive"
description: "Install the small SeaDive Helper app, type its code once, and SeaDive uses your Android phone over your own Wi-Fi, without a cable."
---

# Your Android phone, without a cable

**SeaDive Helper** is a small app (about 50 KB) for your phone. With it, SeaDive on your computer sees the phone's screen and taps and types there, over your own Wi-Fi. Android 11 or newer.

1. On the phone, download `SeaDive-Helper.apk` from [Releases](https://github.com/qasimrazamalik-coder/seadive/releases) and open it. Android asks whether you allow your browser to install apps: allow it for this once.
2. Open **SeaDive Helper** and press **Open Accessibility**. Choose SeaDive Helper and turn it on. If Android says *restricted setting*: long-press the app's icon, **App info**, the three dots, **Allow restricted settings**, then try again.
3. On the computer, open SeaDive: **Settings → My phone**. Type the address and the code the phone shows. Press **Connect the phone**.
4. Press **Use the phone**, then **Restart now**. The chip at the top says *my phone*. **Use this computer** goes back.

If the phone gets another address later (routers do that), press **Use this computer** and restart, then **Forget the phone** and connect it again. Guest Wi-Fi often keeps devices apart: use your normal one.

One-time codes that arrive on the phone can then be filled in on the computer too (`type_otp "sms"`).

## Is that safe?

- The app opens no connection by itself. It answers only somebody on your network who has the 16-character code, and everything on the line is encrypted with it. Do not give the code to anybody; **Make a new code** makes the old one useless.
- What stands in a password field is never sent.
- Turn it off under Accessibility when you do not need it.
- The source is in [`android/`](https://github.com/qasimrazamalik-coder/seadive/tree/main/android): three small files.

With a cable, or on older phones, SeaDive also works through ADB; see [Features](features.md).
