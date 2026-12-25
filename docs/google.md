---
title: "Connect Gmail, Calendar and Drive to SeaDive"
description: "Get a free Google client ID once, then let SeaDive read mail and files, write drafts and add calendar events directly."
---

# Gmail, Calendar and Drive

SeaDive can read your mail and files, leave drafts and add events directly, without opening the websites. **It has no command to send mail this way and none to delete anything.** (Google's page still mentions sending, because Google has one permission for drafts and sending. A task that opens the Gmail *website* could press Send there; with `balanced` autonomy SeaDive asks first.) It reads Google Docs, Sheets, Slides and text files, not PDF or Word files. You sign in on Google's own page; SeaDive never sees your password.

Google wants every program that does this to have its own free "client ID". You make it once. It takes about five minutes and only needs clicks.

1. Open [console.cloud.google.com/projectcreate](https://console.cloud.google.com/projectcreate), type `SeaDive` as the name and press **Create**.
2. Turn on three things. Open each link and press **Enable**: [Gmail](https://console.cloud.google.com/apis/library/gmail.googleapis.com), [Calendar](https://console.cloud.google.com/apis/library/calendar-json.googleapis.com), [Drive](https://console.cloud.google.com/apis/library/drive.googleapis.com).
3. Open [Google Auth Platform](https://console.cloud.google.com/auth/overview) and press **Get started**. App name: `SeaDive`. Pick your email. Audience: **External**. Your email again. Agree and press **Create**.
4. Open [Audience](https://console.cloud.google.com/auth/audience), press **Add users** under *Test users* and add your own Gmail address.
5. Open [Clients](https://console.cloud.google.com/auth/clients), press **Create client**, choose **Desktop app** and press **Create**. Copy the **Client ID** and the **Client secret**.
6. In SeaDive: **Settings → Google**. Paste both and press **Connect Google**. Sign in on the page that opens. Google warns that it has not checked this app: it is your own, so press **Continue** (or **Advanced**, then **Go to SeaDive**). **Tick every box** on the next page. Do this on the computer itself, not from your phone.

Google may ask you to connect again after seven days while the app is in testing. To avoid that, press **Publish app** on the [Audience](https://console.cloud.google.com/auth/audience) page; you do not need to have it verified for your own use.

The sign-in is kept on your computer, encrypted for your Windows account, or readable only by you on macOS and Linux. **Disconnect** in Settings forgets it and tells Google to take back the permission.

What SeaDive reads there goes to the AI you chose, like everything else it reads. With a local model it stays on your computer.
