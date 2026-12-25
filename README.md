<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/beta030/midnight.webp">
  <img width="100%" src="docs/images/beta030/twilight.webp" alt="Luna · Two cats talking on a rooftop">
</picture>

<p align="center">
  <b>AI character chat for Android. Pick up where you left off.</b>
</p>

<p align="center">
  <a href="README_CN.md"><b>简体中文</b></a>　 · 　<a href="docs/releases/v1.0.17.md">Beta 0.3.0</a>　 · 　<a href="https://github.com/younai666/luna/releases/tag/v1.0.17">Download APK · 下载</a>　 · 　<a href="docs/PRIVACY.md">Privacy</a>
</p>

Talk one-on-one, bring characters together in a group, or call one on the walk home. Luna keeps chats, memories and Moments on your phone. You supply the model service. Provider fees may apply.

> [!WARNING]
> **Beta 0.3.0 is a major rewrite with a breaking storage change.** Before updating, export an encrypted `.luna` backup from **我 → 备份与恢复 → 本地加密备份**. Save it outside the app and keep the password. Install over Beta 0.2.1 without uninstalling. Older builds cannot open the upgraded v27 memory database. Keep your pre-upgrade backup.

## What was the name of that cat who stole socks?

<p align="center">
  <a href="docs/images/beta030/persona.webp"><img width="32%" src="docs/images/beta030/persona.webp" alt="Character and relationship settings"></a>
  <a href="docs/images/beta030/memory.webp"><img width="32%" src="docs/images/beta030/memory.webp" alt="Impressions and memories"></a>
  <a href="docs/images/beta030/search.webp"><img width="32%" src="docs/images/beta030/search.webp" alt="Searching chats for Mochi"></a>
</p>

**Start with a little history.** Write a character’s personality, daily routine and way of speaking. Set how you met in private chat and skip the introductions.

**See what stuck.** Open Memory to review impressions, correct a detail or remove it. Search the original messages when wording matters. The cat was Mochi. The socks are still missing.

**Bring the outside world in.** Quote a photo in a group, ask a character to read a public page or check trending stories, or compare tomorrow’s weather in two cities.

**Make messages easier to read.** In 主题 → 消息字号, choose a size from 12 to 22. The bubbles resize with the text. The input bar and timestamps stay the same size. You can also change the accent color without recoloring the chat background.

![The same conversation at message sizes 12, 16 and 22](docs/images/beta030/sizes.webp)

## Install and start a conversation

Android 7.0+ · `1.0.17+4033` · Choose one APK

| Device | APK |
| --- | --- |
| Most phones and tablets | **[arm64-v8a](https://github.com/younai666/luna/releases/download/v1.0.17/Luna-1.0.17-arm64-v8a.apk)** |
| Older 32-bit ARM devices | [armeabi-v7a](https://github.com/younai666/luna/releases/download/v1.0.17/Luna-1.0.17-armeabi-v7a.apk) |
| x86_64 Android emulators | [x86_64](https://github.com/younai666/luna/releases/download/v1.0.17/Luna-1.0.17-x86_64.apk) |

[SHA-256](https://github.com/younai666/luna/releases/download/v1.0.17/SHA256SUMS.txt) · [All releases](https://github.com/younai666/luna/releases)

1. Open the **Luna** chat and tap settings at the top right, then **模型 → 文本模型**.
2. Choose an OpenAI-compatible service, Anthropic or Gemini. Enter the endpoint and required key, select a model and send a message.
3. Tap **＋** on the home screen to add characters or start a group. Calls need a voice service and voice selection.

Model providers receive context for replies. Web tools send queries or URLs to third parties. Restoring a backup replaces data on the destination device and requires setting up keys again. Luna Preview installs separately and its data stays separate.

<details>
<summary>Earlier designs and wallpapers · Beta 0.2.0 / 0.2.1</summary>

<p align="center">
  <img width="31%" src="docs/images/beta021/chat-dawn.webp" alt="Dawn">
  <img width="31%" src="docs/images/beta020/call.webp" alt="Call">
  <img width="31%" src="docs/images/beta021/chat-dusk.webp" alt="Dusk">
</p>

[Dawn](docs/images/beta021/dawn.webp) · [Dusk](docs/images/beta021/dusk.webp) · [Perspective](docs/images/beta020/perspective.webp) · [Memory import](docs/images/beta020/memories.webp)

</details>

## Community and development

[Issues and ideas](https://github.com/younai666/luna/issues/new/choose) · [Security](SECURITY.md) · [QQ 884866057](docs/images/qq-group-884866057-qr.jpg)

Use fictional examples in reports. Keep keys, backups and private chats out of public issues.

Flutter · Rust · Kotlin　/　[Contributing](CONTRIBUTING.md) · [Architecture and tests](docs/ARCHITECTURE.md) · [Handoff](docs/HANDOFF.md) · [History](docs/DEV_SUMMARY.md) · [GPL-3.0](LICENSE)

Third-party components retain their respective licenses.
