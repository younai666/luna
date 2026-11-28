<p align="center">
  <img src="assets/icon/luna_icon.png" alt="Luna app icon" width="96">
</p>

<h1 align="center">Luna</h1>

<p align="center">
  <strong>An immersive, messenger-style personal AI tavern for Android.</strong><br>
  WeChat-like natural chat cadence · Character cards &amp; isolated long-term memory · Impeller Liquid Glass optics · BYOK Rust core.
</p>

<p align="center">
  <a href="https://github.com/younai666/luna/releases">Download Beta APK</a> ·
  <a href="#features">Features</a> ·
  <a href="docs/PRIVACY.md">Privacy</a> ·
  <a href="#中文简介">中文简介</a>
</p>

<p align="center">
  <img src="docs/images/preview_chat.png" alt="Luna immersive chat preview" width="320">
</p>

Luna is an Android-only, **bring-your-own-key (BYOK)** personal AI companion and tavern app built with **Flutter**, **Impeller GLSL shaders**, **Rust (`flutter_rust_bridge`)**, and **Kotlin**. Designed to feel like texting a real person rather than prompting a dashboard, it combines natural multi-bubble messenger pacing, per-character long-term memory, and true pure-black OLED Liquid Glass refraction—while keeping your conversations and API keys on your own device.

## Features

- **Immersive Messenger-Style Tavern** — Create and switch between custom character cards (`PersonaScreen`) with distinct remarks, prompts, and styles. Enable **Immersive Mode** for multi-sentence segmented replies with natural typing cadence, merge-send batching, optional punctuation stripping, emoji reactions on user messages, and a dynamic top status pill that reflects live actions (such as typing or looking through photos).
- **Per-Character Long-Term Memory & Silent Context Compaction** — Each character card keeps an isolated, editable long-term memory vault (`CharacterMemoryScreen`) distilled automatically from dialogue, paired with silent rolling context compaction (`context_compaction.rs`) once a conversation crosses your configured token threshold—keeping long chats coherent without cluttering the chat feed.
- **Multi-Protocol LLM & Vision Support** — Connect directly to **OpenAI-compatible**, **Anthropic**, or **Gemini** text endpoints with configurable reasoning effort and `<think>` block stripping. Attach photos via Android's zero-permission system Photo Picker for multimodal vision requests.
- **4K Image & Looping GIF Studio** — Configure a dedicated **OpenAI** or **Gemini** image provider (with its own key slot or inheriting your text key) and quality presets (`auto` / `low` / `medium` / `high`). Supports text-to-image, silent image-to-image referencing recent chat photos, native GIF generation, and an Android native 2×2 sprite-sheet-to-GIF89a fallback.
- **Zero-Key Automatic Web Search & Multi-Source Cross-Checking** — Built-in Rust search engine (`web_search.rs`) with an Open-Meteo weather fast path, proactive first-turn grounding for live facts and verification prompts, multi-source parallel search with automatic `202`/anti-bot circuit-breaker failover, weighted RRF fusion, host-aware cross-checking, and short-TTL caching—no separate search API key required.
- **Unified Impeller Liquid Glass & Pure-Black OLED UI** — Real-time GLSL refractive glass (`shaders/liquid_glass.frag`) with consistent crystal-clear optics across floating pills, multi-line composers, and tall settings/persona cards, paired with two-pass progressive soft scroll edges (`shaders/soft_scroll_edge.frag`), customizable accent colors, chat bubbles, and custom wallpapers (`AppearanceScreen`).
- **On-Device History & Hardware-Backed Key Security** — Conversations, summaries, reactions, and promoted chat media persist locally in Android app-private storage (`luna_chat_storage.dart`) via background atomic writes, and deleting a conversation removes its history and app-owned media. API keys are encrypted at rest with **Android Keystore (AES-256-GCM)** and held in **Rust `Zeroizing<String>`** memory—never written to plaintext config JSON.

## Install the Android Beta

Luna requires **Android 7.0 (API 24) or newer**. Download one APK directly from [GitHub Releases](https://github.com/younai666/luna/releases):

| APK architecture | Best for |
| --- | --- |
| `arm64-v8a` | Most Android phones and tablets |
| `armeabi-v7a` | Older 32-bit ARM devices |
| `x86_64` | Most x86_64 Android emulators |

- Starting with **1.0.0 Beta 2**, the public Beta displays as **Luna** on your home screen while keeping the `com.luna.luna.beta` package ID—so Beta 1 users can upgrade in place without losing local data, and non-Beta builds remain isolated.
- To enable live AI replies, open the sidebar → **自定义** (Customize) → **文本模型** (Text model) and configure your provider. The app UI is currently primarily Simplified Chinese. Providers may charge for API usage.
- Report reproducible bugs in [GitHub Issues](https://github.com/younai666/luna/issues) using synthetic data only—never share API keys, real chats, or personal media. See [SECURITY.md](SECURITY.md) for private security reports.

## Architecture & Tech Stack

| Layer | Technology & Role |
| --- | --- |
| **UI & Interaction** | **Flutter / Dart** (`lib/`) — OLED chat feed, spring sidebar, teardrop text selection, status pill, and state management |
| **Optical Shaders** | **GLSL / Impeller** (`shaders/`) — Real-time Liquid Glass refraction, chromatic rim highlights, and progressive soft scroll edges |
| **Core Engine** | **Rust** (`rust/`, `flutter_rust_bridge 2.13.0`) — Multi-protocol LLM client, 4K/GIF image pipeline, zero-key web search, silent compaction, isolated memory vaults, and `Zeroizing` key handling |
| **Android Host** | **Kotlin** (`android/`) — Android Keystore AES-256-GCM secret vault, zero-permission Photo Picker, bounded off-UI media decoding, and native GIF89a encoding |

## Build from Source

Toolchain: **Flutter 3.47.9** (Dart 3.13.7), **Rust 1.99.0**, **JDK 17**, and **Android SDK 36** (NDK 28.2.13676358).

```sh
flutter pub get --enforce-lockfile
flutter analyze --no-pub
flutter build apk --release --target-platform android-arm64 --split-per-abi --no-pub
```

Plain Release builds are unsigned by default. See the [build and signing guide](docs/HANDOFF.md), [developer summary](docs/DEV_SUMMARY.md), [performance verification](docs/PERFORMANCE.md), and [contributing guide](CONTRIBUTING.md).

## Privacy

Local storage does not mean offline inference. Chat, memory, and image generation requests send relevant text, context, or images to the providers you configure; automatic web search sends query terms to third-party search and weather services. Review [docs/PRIVACY.md](docs/PRIVACY.md) before entering sensitive information.

## License Status

The source code is publicly visible, but no project-wide license has been declared yet. Existing third-party license notices apply to their respective components. Public visibility does not grant reuse rights.

---

## 中文简介

**Luna** 是一款面向 Android 的 **AI 个人沉浸式类微信酒馆**（自带 API Key / BYOK），基于 **Flutter + Impeller GLSL + Rust + Kotlin** 打造，注重私密、顺滑、像真人即时聊天一样的陪伴体验：

- **类微信沉浸式对话与角色酒馆**：支持多角色卡切换、沉浸式分段气泡回复、消息合并发送、自然打字间隔、表情互动（Reaction），以及随状态动态变形的顶部 Liquid Glass 状态胶囊。
- **独立长期记忆与静默上下文压缩**：每张角色卡拥有彼此隔离、可随时编辑的长期记忆库；长对话超过阈值后由 Rust 静默压缩历史上下文，既保留连贯记忆又不打断聊天流。
- **多协议文本、视觉与生图 / 动图**：支持接入 OpenAI 兼容、Anthropic、Gemini 文本模型与图片理解；支持独立配置生图服务（最高 4K、隐式图生图、原生 GIF 及 Android 原生 2×2 精灵图合成循环 GIF89a）。
- **免 Key 自动联网搜索与多源交叉核实**：内置 Rust 多源并行检索与 Open-Meteo 天气快通路，对实时版本、天气、热点与核实指令支持首轮前置静默查阅、反爬自动熔断切源与来源域名交叉比对，无需额外配置搜索 API Key。
- **统一 Liquid Glass 光学材质与本地隐私保护**：纯黑 OLED 画布配合 GLSL 实时液态玻璃折射与渐进软边模糊，胶囊岛、多行输入框与设置/人设大卡片保持一致的清透玻璃质感；聊天记录与媒体保存在本机私有目录，API Key 使用 Android Keystore（AES-256-GCM）加密存储并在 Rust 内存中以 `Zeroizing` 管理。

前往 [GitHub Releases](https://github.com/younai666/luna/releases) 直接下载 APK 安装（多数手机选 `arm64-v8a`，x86_64 模拟器选 `x86_64`）。Beta 2 起桌面应用名统一显示为 **Luna**，仍使用 `com.luna.luna.beta` 包名，可直接覆盖升级 Beta 1 并保留聊天与设置，同时与非 Beta 旧版数据独立。请先在侧栏 **自定义 → 文本模型** 中填入你自己的模型服务。使用前可查看[隐私说明](docs/PRIVACY.md)，问题反馈请提交至 [Issues](https://github.com/younai666/luna/issues)（切勿附带密钥或真实聊天记录）。
