<p align="center">
  <img src="assets/icon/luna_icon.png" alt="Luna’s crescent-and-cat icon" width="116">
</p>

<h1 align="center">Luna</h1>

<p align="center">
  <strong>A personal AI companion for Android.</strong><br>
  Create a character, connect your own models, and chat at a pace that feels right for you.
</p>

<p align="center">
  <a href="https://github.com/younai666/luna/releases/tag/v1.0.0-beta.4"><strong>Download Beta 4</strong></a> ·
  <a href="#install-on-android">Install</a> ·
  <a href="docs/PRIVACY.md">Privacy</a> ·
  <a href="#中文简介">中文</a>
</p>

<p align="center">
  <a href="docs/images/beta4/chat-quote.png"><img src="docs/images/beta4/chat-quote.png" width="23%" alt="OLED-black chat with jade and blue bubbles, time separators, and quoted replies"></a>
  <a href="docs/images/beta4/image-chat.png"><img src="docs/images/beta4/image-chat.png" width="23%" alt="Midnight-blue chat with an AI-generated bookshop photo, a quoted image, and a heart reaction"></a>
  <a href="docs/images/beta4/memory.png"><img src="docs/images/beta4/memory.png" width="23%" alt="Amethyst memory screen with a role selector, core impression, and starred notes"></a>
  <a href="docs/images/beta4/ivory-recall.png"><img src="docs/images/beta4/ivory-recall.png" width="23%" alt="Warm-ivory chat with plum and jade bubbles and a restored quoted draft"></a>
</p>

<p align="center">Captured on Android 15 using the signed Beta 4 build and live models. The demo conversations are in English.</p>

## Conversations with a little breathing room

Give each character a voice and start a conversation. Immersive replies arrive in grouped bubbles with typing pauses. Swipe or long-press a bubble to quote it, then tap a sent quote to return to its source. Unsent text, quotes, and selected photos follow their draft across conversation switches. If a reply fails, retry from the original bubble.

<p align="center">
  <a href="docs/images/beta4/quote-composer-draft.png"><img src="docs/images/beta4/quote-composer-draft.png" width="30%" alt="An English draft with a quoted message attached above the Liquid Glass composer"></a>
  <a href="docs/images/beta4/chat-quote.png"><img src="docs/images/beta4/chat-quote.png" width="30%" alt="A complete English exchange with quotes from both participants and a local time divider"></a>
</p>

## A memory your character can carry forward

Each character has a core impression and a searchable stream of observations. Pin, edit, or clear what the character remembers. Luna condenses earlier turns in the background and can use nearby comments and corrections when you ask about an old detail.

<p align="center">
  <a href="docs/images/beta4/memory.png"><img src="docs/images/beta4/memory.png" width="30%" alt="Editable character impression and two example notes, one pinned"></a>
  <a href="docs/images/beta4/ivory-recall.png"><img src="docs/images/beta4/ivory-recall.png" width="30%" alt="An English follow-up about the rainy bookshop in warm-ivory mode"></a>
</p>

## Bring photos into the conversation

Ask a compatible image provider for a photo or GIF, or attach a photo of your own. Quote an image to keep talking about it. Tap to zoom and long-press to save the original to your gallery. Reactions stay attached to the message that prompted them.

<p align="center">
  <a href="docs/images/beta4/image-chat.png"><img src="docs/images/beta4/image-chat.png" width="30%" alt="A generated bookshop scene displayed inside the English chat"></a>
  <a href="docs/images/beta4/photo-viewer.png"><img src="docs/images/beta4/photo-viewer.png" width="30%" alt="Full-screen Android photo viewer with the original-image save action"></a>
</p>

## Make it yours

Connect OpenAI-compatible, Anthropic, or Gemini providers, with separate saved keys for text and image models. Luna can also look up current information, including weather and publicly indexed posts. Choose an OLED-black or warm-ivory background, set chat and settings wallpapers independently, and pair them with your favorite bubble colors. Settings also holds updates and exportable global logs.

<p align="center">
  <a href="docs/images/beta4/providers.png"><img src="docs/images/beta4/providers.png" width="28%" alt="Separate model configuration for text and image generation"></a>
  <a href="docs/images/beta4/palettes.png"><img src="docs/images/beta4/palettes.png" width="28%" alt="Appearance settings with a live chat preview, palette presets, and separate chat and settings backgrounds"></a>
  <a href="docs/images/beta4/settings-version.png"><img src="docs/images/beta4/settings-version.png" width="28%" alt="Luna settings with appearance, memory, updates, global logs, and the Beta 4 version"></a>
</p>

## Install on Android

Luna requires **Android 7.0 (API 24) or later**. Pick the signed APK for your device from [Beta 4](https://github.com/younai666/luna/releases/tag/v1.0.0-beta.4).

| APK | Device |
| --- | --- |
| `arm64-v8a` | Most Android phones and tablets |
| `armeabi-v7a` | Older 32-bit ARM devices |
| `x86_64` | x86_64 Android emulators |

1. Open the APK and confirm installation. Install over an official Luna Beta to keep your chats, settings, and keys.
2. In the sidebar, open **自定义** (Customize) → **文本模型** (Text model). Enter your provider URL and API key, then select a text model. The interface uses Simplified Chinese. Your provider may charge for requests.
3. Use **设置** (Settings) → **检查更新** (Check for updates) for later releases. Android handles the installation confirmation.

## Under the hood

Flutter and Dart own the interface and conversation state. Rust handles provider requests, public search, updates, and local SQLite/FTS5 memory. Kotlin connects Android Keystore, the gallery, and the system installer. GLSL powers the Liquid Glass and soft-edge effects.

Chat history and media are stored on your device. Luna encrypts API keys at rest with Android Keystore, and your configured providers receive the content needed to respond. See the [privacy guide](docs/PRIVACY.md), [build and signing guide](docs/HANDOFF.md), and [developer summary](docs/DEV_SUMMARY.md). The source is publicly visible. Third-party notices apply to their components. Luna has no project-wide license at present.

For feedback, open a [GitHub issue](https://github.com/younai666/luna/issues) with a synthetic example. See the [security guide](SECURITY.md) for private reports.

## 中文简介

Luna 是一款 Android AI 伴侣应用。你可以创建角色、接入自己的文本和生图模型，用分段气泡、引用和间歇性的输入停顿聊天。角色拥有独立的核心印象与记忆流。Beta 4 加入会话草稿、消息旁重试、持久时间分隔和暖象牙白背景，并改善本地回忆、公开搜索与 VPN 网络下的服务连接。

前往 [Beta 4 发行页](https://github.com/younai666/luna/releases/tag/v1.0.0-beta.4) 下载。多数安卓手机选 `arm64-v8a`，x86_64 模拟器选 `x86_64`。此前安装过官方 Beta 时，可以直接覆盖升级。首次使用在 **自定义 → 文本模型** 配置服务地址、密钥和模型。

Created by [younai666](https://github.com/younai666).
