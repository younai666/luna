![Luna · AI character chat for Android, in groups and one to one](docs/images/luna.webp)

**English**　/　[简体中文](README_CN.md)　 · 　[下载安卓安装包](https://github.com/younai666/luna/releases/tag/v1.0.11)　 · 　[Privacy](docs/PRIVACY.md)

# Who’s still awake at 1 a.m.?

Depends on who you invited.

Luna is an open-source AI character chat app for Android. Settle into a long conversation or put an early riser and a night-shift cook in the same group. Chats, memories and Moments live on your device. **Bring your own model provider** for replies. No credits are bundled.

## Download Alpha 0.1.9

Android 7.0 or later. Install just one APK. **Most phones take the first one.**

| Download | Device | Size |
| :--- | :--- | ---: |
| [arm64-v8a](https://github.com/younai666/luna/releases/download/v1.0.11/Luna-1.0.11-arm64-v8a.apk) | Most Android phones and tablets | 11.75 MiB |
| [armeabi-v7a](https://github.com/younai666/luna/releases/download/v1.0.11/Luna-1.0.11-armeabi-v7a.apk) | Older 32-bit ARM devices | 10.87 MiB |
| [x86_64](https://github.com/younai666/luna/releases/download/v1.0.11/Luna-1.0.11-x86_64.apk) | x86_64 Android emulators | 12.01 MiB |

[GitHub release](https://github.com/younai666/luna/releases/tag/v1.0.11) · [SHA-256](https://github.com/younai666/luna/releases/download/v1.0.11/SHA256SUMS.txt) · `1.0.11+4021`

**Upgrading from a public build?** Save an encrypted `.luna` backup under Me → Backup & Restore first. Install over your existing copy. Don’t uninstall or open migrated data with an older build. Luna Preview is a separate app and won’t migrate automatically.

## Three things to try in this release

- **Ask the group who’s up for noodles at 1 a.m.** Without a daily plan, Luna checks the character’s routine and scene. Someone who just replied can stay in the conversation without another mention. The cilantro debate is up to them.
- **Move Tuesday’s interview to Friday.** When space gets tight, Luna prioritizes whole exchanges and later corrections. The fact that Tuesday passed doesn’t mean the interview happened.
- **Leave a Moment half written.** Text posts, photos, comments and replies have separate drafts. Reopen the same editor to pick up where you left off.

[Full release notes in Chinese: first sends, long chats, memory and backups](docs/releases/v1.0.11.md)

## Inside Luna

<p align="center">
  <a href="docs/images/alpha018/hero-1-dm-oled.webp"><img width="31%" src="docs/images/alpha018/hero-1-dm-oled.webp" alt="Dark private chat"></a>
  <a href="docs/images/alpha018/hero-2-group-ivory.webp"><img width="31%" src="docs/images/alpha018/hero-2-group-ivory.webp" alt="Light group chat"></a>
  <a href="docs/images/alpha018/hero-3-image-amber.webp"><img width="31%" src="docs/images/alpha018/hero-3-image-amber.webp" alt="Image generation in chat"></a>
</p>

Screens from Alpha 0.1.8. Select an image for a closer look.

<details>
<summary>More screens · Groups, memory, stickers and settings</summary>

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
3. Moving phones? Export an encrypted backup under **Me → Backup & Restore**. Restoring replaces the destination’s data. Keep the password safe. API keys are excluded, so reconnect your providers and opt back into proactive messages if you want them.

**Local storage doesn’t mean offline inference.** Selected messages, character settings, relevant memories and images as needed go to your configured provider. Charges may apply. Search and weather can contact third parties. [See what leaves your device](docs/PRIVACY.md).

## Around the project

[Issues](https://github.com/younai666/luna/issues) · [Contributing](CONTRIBUTING.md) · [Architecture & tests](docs/ARCHITECTURE.md) · [Build guide](docs/HANDOFF.md) · [Development notes](docs/DEV_SUMMARY.md) · [Security](SECURITY.md)

QQ group **884866057** · [Show QR code](docs/images/qq-group-884866057-qr.jpg). Please redact keys and private conversations from bug reports.

[younai666](https://github.com/younai666) · [GPL-3.0](LICENSE) · Third-party code retains its own license notices.
