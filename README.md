<p align="center">
  <img src="assets/icon/luna_icon.png" alt="Luna app icon" width="112">
</p>

<h1 align="center">Luna</h1>

<p align="center"><strong>A personal AI chat space for Android.</strong><br>
Bring your own model. Shape a character. Keep the conversation close.</p>

<p align="center"><a href="https://github.com/younai666/luna/releases">Download the Beta</a> · <a href="docs/PRIVACY.md">Privacy</a> · <a href="#中文简介">中文简介</a></p>

Luna pairs a quiet, OLED-friendly interface with character-driven AI chat. It is built for conversations you return to: a character can keep a long-term memory, your history is saved on your device, and you choose which model service does the thinking.

## What you can do

- **Make the chat your own.** Create character cards with distinct personalities and prompts. Use immersive replies, edit a character's memory, and let context summaries keep longer conversations manageable.
- **Choose your model.** Connect to OpenAI-compatible, Anthropic, or Gemini text APIs. Send photos to vision-capable models. Image and GIF generation can use a separate provider; availability depends on the model and protocol.
- **Look things up without leaving the chat.** Automatic search can pull in current information or weather when needed. It sends a query to third-party search or weather services.
- **Keep a local record.** Conversations, attachments, and character memories are saved on the device. Luna uses Android Keystore to protect API keys at rest.
- **Set the mood.** Customize wallpaper and chat colors. The Android interface uses Impeller shaders for Liquid Glass refraction and softly blurred scroll edges.

## Install the Android Beta

Luna needs **Android 7.0 (API 24) or newer**. Go to [GitHub Releases](https://github.com/younai666/luna/releases) and download one APK; no ZIP is required.

| APK architecture | Choose this for |
| --- | --- |
| `arm64-v8a` | Most Android phones and tablets |
| `armeabi-v7a` | Older 32-bit ARM devices |
| `x86_64` | Most x86_64 Android emulators |

The Beta installs as **Luna Beta**, alongside earlier Luna builds. It uses its own app data: chats and settings from an earlier installation do not carry over. Install later Beta updates over the existing Beta to retain its data. For live AI replies, open the sidebar, choose **自定义** (Customize), then **文本模型** (Text model), and configure a provider. The interface is currently primarily Simplified Chinese. Providers may charge for API calls.

**This is a pre-release.** Report reproducible problems in [GitHub Issues](https://github.com/younai666/luna/issues), with the app version, device, Android version, and steps using synthetic data. Do not post keys, private chat, or personal media. See [security reporting](SECURITY.md) for sensitive findings.

## Privacy

Local storage does not mean offline inference. Luna sends relevant text, images, and context to the provider you configure; automatic search sends query text to external services. See [what remains on the device and what is sent](docs/PRIVACY.md) before entering sensitive content.

## Build and contribute

The Android app uses Flutter/Dart for UI, GLSL for its effects, Rust for requests and memory, and Kotlin for the Android host. Use Flutter **3.47.9**, Rust **1.99.0**, JDK **17**, and Android SDK **36**.

```sh
flutter pub get --enforce-lockfile
flutter analyze --no-pub
flutter build apk --release --target-platform android-arm64 --split-per-abi --no-pub
```

A plain Release build is unsigned. See the [build and signing guide](docs/HANDOFF.md), [developer summary](docs/DEV_SUMMARY.md), [performance notes](docs/PERFORMANCE.md), and [contribution guide](CONTRIBUTING.md).

| Directory | Role |
| --- | --- |
| [`lib/`](lib/) and [`shaders/`](shaders/) | Flutter UI, state, and Impeller effects |
| [`rust/`](rust/) | Provider logic, network requests, context, and character memory |
| [`android/`](android/) and [`rust_builder/`](rust_builder/) | Android host and native build integration |
| [`test/`](test/) and [`tool/`](tool/) | Regression tests and optional benchmarks |

## License status

The source is publicly visible, but no project-wide license has been declared. Third-party license notices apply to their respective components. Public visibility does not grant reuse rights.

## 中文简介

Luna 是一款 Android AI 陪伴聊天应用，可自行配置 OpenAI 兼容、Anthropic 或 Gemini 服务。支持角色卡、沉浸式回复、可编辑的长期记忆、图片理解、按模型能力生图或生成 GIF，以及自动搜索。聊天记录保存在本机；模型与搜索请求仍会把所需内容发给相应服务，详见[隐私说明](docs/PRIVACY.md)。

到 [Releases](https://github.com/younai666/luna/releases) 下载 APK。大多数手机选 `arm64-v8a`，x86_64 模拟器选 `x86_64`。Beta 与旧版可并存，数据不共享。反馈请走 [Issues](https://github.com/younai666/luna/issues)，不要贴密钥或真实聊天内容。
