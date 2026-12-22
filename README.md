<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/luna-night.webp">
  <img width="100%" src="docs/images/luna.webp" alt="Luna · AI character chat for Android. Two cats watch a crescent moon over the city.">
</picture>

<p align="center">
  <a href="README_CN.md"><b>简体中文</b></a>　 · 　<a href="https://github.com/younai666/luna/releases/download/v1.0.15/Luna-1.0.15-arm64-v8a.apk"><b>Download APK · 安卓下载</b></a>　 · 　<a href="https://github.com/younai666/luna/releases/tag/v1.0.15">Beta 0.2.1</a>　 · 　<a href="docs/PRIVACY.md">Privacy</a>
</p>

**Luna is an open-source AI character chat app for Android.** Pick up a conversation from last week, introduce your characters in a group, or call one of them on the walk home. Your chats, memories and Moments live on your phone.

Bring your own text model service. Providers may charge for requests. Voice and image generation are optional.

## A different sky for each chat

The new pink crescent on your home screen opens the same Luna. Inside, give one conversation a sunrise and another the last light on the rooftops. Open a private chat, tap the top-right settings button and choose **Chat background (聊天背景)**. Pick a photo, mix a solid color or return to your global theme.

<p align="center">
  <a href="docs/images/beta021/chat-dawn.webp"><img width="31%" src="docs/images/beta021/chat-dawn.webp" alt="Private chat against a pink sunrise"></a>
  <a href="docs/images/beta021/preview.webp"><img width="31%" src="docs/images/beta021/preview.webp" alt="Background settings with a preview of bubbles and the composer"></a>
  <a href="docs/images/beta021/chat-dusk.webp"><img width="31%" src="docs/images/beta021/chat-dusk.webp" alt="Private chat against a starry sky"></a>
</p>

<p align="center">
  Android 15 emulator · Beta 0.2.1<br>Save the wallpapers　<a href="https://raw.githubusercontent.com/younai666/luna/v1.0.15/docs/images/beta021/dawn.webp">Dawn</a>　 · 　<a href="https://raw.githubusercontent.com/younai666/luna/v1.0.15/docs/images/beta021/dusk.webp">Dusk</a>
</p>

## Install Luna

Android 7.0 or newer · `1.0.15+4025` · Choose **one** APK.

| Device | Download | Size |
| :--- | :--- | ---: |
| Most Android phones and tablets | **[arm64-v8a](https://github.com/younai666/luna/releases/download/v1.0.15/Luna-1.0.15-arm64-v8a.apk)** | 12.08 MiB |
| Older 32-bit ARM devices | [armeabi-v7a](https://github.com/younai666/luna/releases/download/v1.0.15/Luna-1.0.15-armeabi-v7a.apk) | 11.22 MiB |
| x86_64 Android emulators | [x86_64](https://github.com/younai666/luna/releases/download/v1.0.15/Luna-1.0.15-x86_64.apk) | 12.35 MiB |

[SHA-256 checksums](https://github.com/younai666/luna/releases/download/v1.0.15/SHA256SUMS.txt) · [Release notes in Chinese](docs/releases/v1.0.15.md) · [All releases](https://github.com/younai666/luna/releases)

**Upgrading?** Export an encrypted `.luna` backup under **Me → Backup & Restore** first. Install over your public build. Keep the old app installed and avoid opening upgraded data with an older version. Luna Preview is a separate app with no automatic migration.

## Your first conversation

1. Open the **Luna** chat. Tap the top-right settings button, then **模型 → 文本模型**. Choose an OpenAI-compatible, Anthropic or Gemini connection. Enter the endpoint, a key if required, and a model.
2. Return to the chat and say hello. Tap **＋** on the home screen to add a character or start a group.
3. Want to call? Set up a service and voice under **模型 → 语音模型**. Standard calls also need a text model. Some providers support real-time calls.

**What leaves your phone?** Your provider receives the messages, character details, relevant memories and media needed for a request. Search and weather can contact third parties. [Read the data guide](docs/PRIVACY.md) before sharing sensitive information.

## The things you can come back to

**“When did I say that?”** A character can show a few messages from their side of the conversation. The bubbles swap sides, and the words come from your actual chat.

**“Can you see this?”** Share a photo on a call with a compatible service. After you hang up, one call entry stays in the chat. Keep going by text.

**“We met years ago.”** Bring memories into a private chat. Preview them locally, edit individual entries and decide which to keep. Smart organization asks before sending material to your text provider.

<details>
<summary>See perspective, calls and memory · Beta 0.2.0</summary>

<p align="center">
  <a href="docs/images/beta020/perspective.webp"><img width="31%" src="docs/images/beta020/perspective.webp" alt="Character perspective"></a>
  <a href="docs/images/beta020/call.webp"><img width="31%" src="docs/images/beta020/call.webp" alt="Voice call with captions"></a>
  <a href="docs/images/beta020/memories.webp"><img width="31%" src="docs/images/beta020/memories.webp" alt="Imported memories"></a>
</p>

Android 15 emulator with fictional data and local test replies.

</details>

**Moving phones?** Restoring a backup replaces local data on the destination device. Keep the password safe. Reconnect your providers and opt back into proactive messages after restoring. API keys are excluded.

## Community & development

[Report an issue](https://github.com/younai666/luna/issues) · [Security](SECURITY.md) · QQ **884866057** [Show QR code](docs/images/qq-group-884866057-qr.jpg)<br>
Please remove API keys, private messages and memories from screenshots and reports.

Flutter UI · Rust storage and model protocols · Kotlin Android integration<br>
[Contribute](CONTRIBUTING.md) · [Architecture & tests](docs/ARCHITECTURE.md) · [Build guide](docs/HANDOFF.md) · [Development notes](docs/DEV_SUMMARY.md)

[younai666](https://github.com/younai666) · [GPL-3.0](LICENSE) · Third-party components retain their own licenses.
