<p align="center">
  <img src="assets/icon/luna_icon.png" alt="Luna’s pink moon and cat icon" width="140">
</p>

<h1 align="center">Luna</h1>

<p align="center">
  <strong>A personal AI companion for Android.</strong><br>
  Create a character, bring your own API key, and chat at a natural pace.
</p>

<p align="center">
  <a href="https://github.com/younai666/luna/releases/tag/v1.0.0-beta.3">Download Beta 3</a> ·
  <a href="#install-on-android">Install guide</a> ·
  <a href="docs/PRIVACY.md">Privacy</a> ·
  <a href="#中文简介">中文简介</a>
</p>

<p align="center">
  <a href="docs/images/preview_chat.png"><img src="docs/images/preview_chat.png" alt="Luna's dark chat screen with Liquid Glass controls" width="220"></a>
  <a href="docs/images/preview_quoted_replies.png"><img src="docs/images/preview_quoted_replies.png" alt="Luna answers two questions using their quoted messages" width="220"></a>
  <a href="docs/images/preview_image_reply.png"><img src="docs/images/preview_image_reply.png" alt="Luna replies in grouped bubbles and shares a lantern photo" width="220"></a>
</p>

## Features

- **Chat with a character you design.** Give each character its own persona and style. Replies arrive in separate bubbles with typing pauses. Swipe or long-press to quote a message, tap a quote to jump back, and see occasional corrections when a character retracts a message.
- **Pick up where you left off.** Each character has a separate core impression and a stream of notes you can review, edit, and pin. Luna condenses older turns in the background and recalls relevant context through local SQLite search.
- **Choose your providers.** Connect OpenAI-compatible, Anthropic, or Gemini text and vision endpoints. Save and switch between API keys for text and image models. Supported image providers can generate photos or GIFs. Tap a photo to expand it or long-press to save the original.
- **Look up current information.** Built-in web search can ground timely answers from multiple sources. Weather queries can use Open-Meteo. Search needs no separate API key.
- **Make the chat yours.** The dark interface pairs Liquid Glass controls with customizable bubbles and wallpapers. Global logs retain a short history of app events and can be exported from Settings.

## Install on Android

Luna requires **Android 7.0 (API 24) or later**. Choose one signed APK from [GitHub Releases](https://github.com/younai666/luna/releases).

| APK | Device |
| --- | --- |
| `arm64-v8a` | Most Android phones and tablets |
| `armeabi-v7a` | Older 32-bit ARM devices |
| `x86_64` | x86_64 Android emulators |

1. Open the APK and follow Android's installer prompts. If you use an earlier official Luna Beta, install over it to keep your local data. Beta 3 uses the same package ID and signing certificate.
2. Open the sidebar and choose **自定义** (Customize) → **文本模型** (Text model). Enter your provider URL, model, and API key. The interface is primarily in Simplified Chinese. Your provider may charge for requests.
3. From Beta 3, use **设置** (Settings) → **检查更新** (Check for updates) to download later releases. Android asks you to confirm installation.

## Architecture

| Layer | What it does |
| --- | --- |
| Flutter / Dart | Interface, interaction, and chat state |
| Rust | Provider requests, search, downloads, and SQLite/FTS5 character memory |
| Kotlin | Android Keystore, photo picker, gallery, and system installer integration |
| GLSL / Impeller | Liquid Glass and soft chat edges |

For local builds, use Flutter 3.47.9, Rust 1.99.0, JDK 17, and Android SDK 36. See the [build and signing guide](docs/HANDOFF.md), [developer summary](docs/DEV_SUMMARY.md), and [contributing guide](CONTRIBUTING.md).

## Data and feedback

Chat history, attachments, and role memory are stored on your device. API keys are encrypted at rest with Android Keystore. Your configured providers receive the relevant content and images needed to answer requests. Web search sends search terms to search services. See the [privacy guide](docs/PRIVACY.md).

For bugs, open a [GitHub issue](https://github.com/younai666/luna/issues) with a synthetic example. Use the [security guide](SECURITY.md) for private reports. The source is publicly visible. Third-party license notices apply to their respective components. Luna has no project-wide license at present.

## 中文简介

Luna 是一款 Android AI 伴侣应用。你可以自建角色、接入自己的模型服务，并通过分段气泡、输入停顿、引用和偶尔撤回体验自然聊天。每个角色有独立的核心印象与可编辑记忆流。聊天和媒体保存在本机，模型推理使用你配置的服务。

到 [GitHub Releases](https://github.com/younai666/luna/releases) 下载 Beta 3。多数手机选 `arm64-v8a`，x86_64 模拟器选 `x86_64`。官方旧 Beta 可以直接覆盖升级。首次使用请在 **自定义 → 文本模型** 填入模型和密钥。详见[隐私说明](docs/PRIVACY.md)。
