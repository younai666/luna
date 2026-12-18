![Luna · AI character chat for Android, in groups and one to one](docs/images/luna.webp)

**English**　/　[简体中文](README_CN.md)　 · 　[下载安卓安装包](https://github.com/younai666/luna/releases/tag/v1.0.14)　 · 　[Privacy](docs/PRIVACY.md)

# Good night.

Twenty-five seconds later: “One more thing.”

晚安。二十五秒后：对了。

Luna is an open-source AI character chat app for Android. Pick up an old conversation, put three night owls in a group, or switch to a call halfway through a sentence. Chats, memories and Moments live on your device.

**Bring your own text provider.** No credits are bundled. Voice and image generation are optional.

## Luna Beta 0.2.0

[**Download for most Android phones**](https://github.com/younai666/luna/releases/download/v1.0.14/Luna-1.0.14-arm64-v8a.apk)　·　[更新说明 · Release notes in Chinese](docs/releases/v1.0.14.md)

Android 7.0 or later. Install just one APK.

| Download | Device | Size |
| :--- | :--- | ---: |
| [arm64-v8a](https://github.com/younai666/luna/releases/download/v1.0.14/Luna-1.0.14-arm64-v8a.apk) | Most Android phones and tablets | 12.12 MiB |
| [armeabi-v7a](https://github.com/younai666/luna/releases/download/v1.0.14/Luna-1.0.14-armeabi-v7a.apk) | Older 32-bit ARM devices | 11.26 MiB |
| [x86_64](https://github.com/younai666/luna/releases/download/v1.0.14/Luna-1.0.14-x86_64.apk) | x86_64 Android emulators | 12.39 MiB |

[GitHub release](https://github.com/younai666/luna/releases/tag/v1.0.14) · [SHA-256](https://github.com/younai666/luna/releases/download/v1.0.14/SHA256SUMS.txt) · `1.0.14+4024`

**Upgrading from a public build?** Save an encrypted `.luna` backup under Me → Backup & Restore first. Install over your existing copy. Don’t uninstall or open migrated data with an older build. Luna Preview is a separate app and won’t migrate automatically.

## Skip the introductions

**Already know each other?** Bring a few memories into a private chat. Preview, edit and choose what stays. A plain preview runs locally. Smart organization asks before sending the material to your text provider.

**“When did I say that?”** A character can show the last few messages from their side of the chat. The bubbles switch sides. The words come from the actual exchange, not an image generator.

**Easier to show than tell?** Share a photo during a call with a compatible provider. Hang up and keep typing. The conversation shows one call entry, not a wall of transcripts.

## Inside Luna

<p align="center">
  <a href="docs/images/beta020/perspective.webp"><img width="31%" src="docs/images/beta020/perspective.webp" alt="Reverse perspective"></a>
  <a href="docs/images/beta020/call.webp"><img width="31%" src="docs/images/beta020/call.webp" alt="Call with captions and photo sharing"></a>
  <a href="docs/images/beta020/memories.webp"><img width="31%" src="docs/images/beta020/memories.webp" alt="Private memories after import"></a>
</p>

Beta 0.2.0 on Android 15. Synthetic examples and local test replies. Tap to enlarge.

<details>
<summary>Earlier screens · Chats, groups and themes in Alpha 0.1.8</summary>

<p align="center">
  <a href="docs/images/alpha018/hero-1-dm-oled.webp"><img width="31%" src="docs/images/alpha018/hero-1-dm-oled.webp" alt="Dark private chat"></a>
  <a href="docs/images/alpha018/hero-2-group-ivory.webp"><img width="31%" src="docs/images/alpha018/hero-2-group-ivory.webp" alt="Light group chat"></a>
  <a href="docs/images/alpha018/hero-3-image-amber.webp"><img width="31%" src="docs/images/alpha018/hero-3-image-amber.webp" alt="Image generation in chat"></a>
</p>

<p align="center">
  <a href="docs/images/alpha018/feature-group-mention.webp"><img width="31%" src="docs/images/alpha018/feature-group-mention.webp" alt="Group mentions"></a>
  <a href="docs/images/alpha018/feature-memory.webp"><img width="31%" src="docs/images/alpha018/feature-memory.webp" alt="Character memory"></a>
  <a href="docs/images/alpha018/feature-sticker-drawer.webp"><img width="31%" src="docs/images/alpha018/feature-sticker-drawer.webp" alt="Stickers"></a>
</p>

<p align="center">
  <a href="docs/images/alpha018/feature-providers.webp"><img width="31%" src="docs/images/alpha018/feature-providers.webp" alt="Providers"></a>
  <a href="docs/images/alpha018/feature-theme.webp"><img width="31%" src="docs/images/alpha018/feature-theme.webp" alt="Appearance"></a>
  <a href="docs/images/alpha018/feature-me-backup.webp"><img width="31%" src="docs/images/alpha018/feature-me-backup.webp" alt="Local backup"></a>
</p>

</details>

## First conversation

1. Open the Luna chat. In the top-right settings, choose **Model → Text model**. Enter the endpoint, a key if required, and a model. OpenAI-compatible APIs, Anthropic and Gemini are supported. Image generation is optional.
2. Send a message. To add a character or start a group, tap **+** on the home screen.
3. Voice is optional. In **Model → Voice model**, configure a service, voice and speed. Standard calls also need a text model. Selected services offer real-time calls.
4. Moving phones? Export an encrypted backup under **Me → Backup & Restore**. Restoring replaces the destination’s data. Keep the password safe. API keys are excluded, so reconnect your providers and opt back into proactive messages if you want them.

**Local storage doesn’t mean offline inference.** Selected messages, character settings, relevant memories, images or audio as needed go to your configured provider. Charges may apply. Search and weather can contact third parties. [See what leaves your device](docs/PRIVACY.md).

## Around the project

[Issues](https://github.com/younai666/luna/issues) · [Contributing](CONTRIBUTING.md) · [Architecture & tests](docs/ARCHITECTURE.md) · [Build guide](docs/HANDOFF.md) · [Development notes](docs/DEV_SUMMARY.md) · [Security](SECURITY.md)

QQ group **884866057** · [Show QR code](docs/images/qq-group-884866057-qr.jpg). Please redact keys and private conversations from bug reports.

[younai666](https://github.com/younai666) · [GPL-3.0](LICENSE) · Third-party code retains its own license notices.
