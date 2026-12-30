<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/beta031/hero-dark.webp">
  <img width="100%" src="docs/images/beta031/hero-light.webp" alt="Luna · On-Device AI Character Chat for Android">
</picture>

<br />

<h3>Pick up where you left off.</h3>

<p>
  Open-source Android AI character chat built with <b>Flutter</b>, <b>Rust</b>, and <b>Kotlin</b>.<br />
  Private chats, lively groups, realtime voice calls, and an on-device memory engine that stays on your phone.
</p>

<p>
  <a href="https://github.com/younai666/luna/releases/tag/v1.0.18"><img src="https://img.shields.io/badge/Release-Beta%200.3.1%20(v1.0.18)-d88c9a?style=flat-square" alt="Beta 0.3.1"></a>
  <a href="https://github.com/younai666/luna/releases"><img src="https://img.shields.io/github/downloads/younai666/luna/total?style=flat-square&color=8e7dbe&label=Downloads" alt="Downloads"></a>
  <a href="https://github.com/younai666/luna/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/younai666/luna/ci.yml?branch=main&style=flat-square&label=CI" alt="CI"></a>
  <img src="https://img.shields.io/badge/Android-7.0%2B-3ddc84?style=flat-square" alt="Android 7.0+">
  <img src="https://img.shields.io/badge/Stack-Flutter%203.50%20%C2%B7%20Rust%201.101-5c6b73?style=flat-square" alt="Flutter + Rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-2d3142?style=flat-square" alt="GPL-3.0"></a>
</p>

<p>
  <a href="README_CN.md"><b>简体中文</b></a>
  &nbsp;·&nbsp;
  <a href="#download--quick-start"><b>Download APK</b></a>
  &nbsp;·&nbsp;
  <a href="docs/releases/v1.0.18.md">Beta 0.3.1 Release Notes</a>
  &nbsp;·&nbsp;
  <a href="#architecture">Architecture</a>
  &nbsp;·&nbsp;
  <a href="docs/PRIVACY.md">Privacy</a>
  &nbsp;·&nbsp;
  <a href="docs/images/qq-group-884866057-qr.jpg">QQ Group</a>
</p>

</div>

---

> [!TIP]
> **New in Beta 0.3.1 (`1.0.18+4034`)** — Full-stack upgrade (**Rust 1.101 / Edition 2024**, **Flutter 3.50**, **Gradle 9.5**, **Kotlin 2.4**), bidirectional **zero-Base64** image IPC, **zero-`saveLayer`** wallpaper scroll edges, **SQL-paginated** character & group memory vaults, hardened **Ali / DashScope** realtime call photo commits, end-to-end verified background **proactive group notifications**, and EXIF orientation 1–8 auto-correction. Seamless in-place upgrade from Beta 0.3.0. [Read full changelog →](docs/releases/v1.0.18.md)

<details>
<summary>Upgrading from Beta 0.2.1 or earlier? Read this first</summary>

Beta 0.3.0+ uses the **v27** on-device memory schema. Before upgrading from Beta 0.2.1, export an encrypted `.luna` backup from **我 → 备份与恢复 → 本地加密备份**, save it outside the app, and install over Beta 0.2.1 without uninstalling. Older builds cannot open a v27 database—keep your pre-upgrade backup safe.

</details>

## Why Luna?

<table>
  <tr>
    <td width="50%" valign="top">
      <b>Private & Group Conversations</b><br />
      Talk 1-on-1 or gather characters in a group with natural turn pacing, inline Markdown, message quoting, photo replies, and character-specific relationship origins.
    </td>
    <td width="50%" valign="top">
      <b>On-Device Memory Engine (v27)</b><br />
      Full-text original message search, editable core impressions, recent context tracking, SQL-paginated memory vaults, and background dream consolidation—all stored locally.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <b>Realtime Voice & Photo Calls</b><br />
      Full-duplex live calls (OpenAI Realtime, Alibaba DashScope / Qwen-Omni, and more) with mid-call photo sharing, floating call overlay, and seamless context handoff.
    </td>
    <td width="50%" valign="top">
      <b>Multi-Step Native Grounding Tools</b><br />
      Let characters search the web, read public links, check live trends (Weibo, Zhihu, Bilibili, Douyin, V2EX, HN), compare multi-city hourly weather, or query local memory—with a PII firewall.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <b>Personal Aesthetics, Zero Bloat</b><br />
      Per-character chat wallpapers with zero-<code>saveLayer</code> soft edges, dual-source Monet theming, true OLED black, adjustable message sizing (12–22), and opt-in Liquid Glass.
    </td>
    <td width="50%" valign="top">
      <b>Local-First Privacy & Encrypted Backup</b><br />
      API keys encrypted via Android Keystore and zeroized in Rust. Export single-file password-encrypted <code>.luna</code> backups with crash-safe atomic cold-start restore.
    </td>
  </tr>
</table>

## Inside Luna

<p align="center">
  <a href="docs/images/beta030/persona.webp"><img width="31.5%" src="docs/images/beta030/persona.webp" alt="Persona and private relationship origin"></a>
  &nbsp;
  <a href="docs/images/beta030/memory.webp"><img width="31.5%" src="docs/images/beta030/memory.webp" alt="Core impressions and paginated memory stream"></a>
  &nbsp;
  <a href="docs/images/beta030/search.webp"><img width="31.5%" src="docs/images/beta030/search.webp" alt="Full-text chat search"></a>
</p>

- **Start with shared history** — Define personality, daily life, speaking style, and an optional *private relationship origin*—or draft a character from a single sentence with AI assistance, and import/export Tavern V2/V3 cards.
- **Inspect & edit what stuck** — Open **Memory** to review core impressions, resolve pending memory updates side-by-side against original messages, or scroll through SQL-paginated character and group vaults.
- **Readable at any size** — Adjust message font size from `12` to `22` in **主题 → 消息字号** while keeping composer controls, timestamps, and media crisp and independent.

<p align="center">
  <img width="100%" src="docs/images/beta030/sizes.webp" alt="Message sizing comparison at 12, 16, and 22">
</p>

## Supported Providers (Bring Your Own Key)

Luna connects directly from your device to the providers you configure—no Luna proxy server and no account wall.

| Capability | Supported Services |
| --- | --- |
| **Text & Vision Chat** | OpenAI-compatible endpoints, Anthropic Claude, Google Gemini (configurable per character) |
| **Native Tool Calling** | Multi-round parallel `web_search`, `read_url`, `web_trends`, multi-city weather, and local `memory_search` |
| **Voice & Realtime Calls** | OpenAI Realtime, Alibaba DashScope (Qwen-Omni / Qwen3 TTS & ASR), ElevenLabs, compatible TTS/ASR |
| **Image Generation** | Configurable per-character image generation endpoints via zero-Base64 local spool |

> Model providers receive the context needed to generate replies, and web tools send queries or public URLs to third-party sites. Provider fees may apply. See [Privacy & Data Handling](docs/PRIVACY.md).

## Architecture

```mermaid
flowchart LR
  UI["Flutter 3.50 UI\nChats · Groups · Moments · Calls\nStandard (0-shader) / Liquid Glass"]
  FRB["flutter_rust_bridge\n+ Zero-Base64 File Spools"]
  RS["Rust 1.101 Core (Edition 2024)\nSQLite v27 · 6-Stage Recall · Dream Consolidation\nLiving Timeline · Multi-Provider Protocols · Keyless Web Tools"]
  AND["Kotlin 2.4 Android Services\nKeystore Vault · WorkManager Proactive\nForeground Call & Overlay · EXIF · Atomic Restore"]

  UI <--> FRB
  FRB <--> RS
  UI <--> AND
  RS <--> AND
```

- **100% shader-free default mode**: `standard` rendering skips custom `.frag` shaders and avoids offscreen `ShaderMask` `saveLayer` on custom wallpapers.
- **Single-source-of-truth background engine**: `private_chat.sqlite3` and `detached_jobs` keep notification quick replies, proactive group messages, and foreground sync deduplicated and crash-safe.

## Download & Quick Start

**Android 7.0+** · **`1.0.18+4034` (Beta 0.3.1)** · Install the single APK matching your device:

| Device | Direct Download | Notes |
| --- | --- | --- |
| **Most Android phones & tablets** | **[Luna-1.0.18-arm64-v8a.apk](https://github.com/younai666/luna/releases/download/v1.0.18/Luna-1.0.18-arm64-v8a.apk)** | Recommended |
| Older 32-bit ARM devices | [Luna-1.0.18-armeabi-v7a.apk](https://github.com/younai666/luna/releases/download/v1.0.18/Luna-1.0.18-armeabi-v7a.apk) | Legacy 32-bit ARM |
| x86_64 Android emulators | [Luna-1.0.18-x86_64.apk](https://github.com/younai666/luna/releases/download/v1.0.18/Luna-1.0.18-x86_64.apk) | Desktop AVD / WSA |

[Verify SHA-256 Checksums](https://github.com/younai666/luna/releases/download/v1.0.18/SHA256SUMS.txt) &nbsp;·&nbsp; [All Releases](https://github.com/younai666/luna/releases)

1. Open the **Luna** chat, tap the top-right settings icon, and go to **模型 → 文本模型**.
2. Choose an OpenAI-compatible service, Anthropic, or Gemini; enter your endpoint and API key, select a model, and send your first message.
3. Tap **＋** on the home screen to create characters, import Tavern cards, or start a group chat. Configure a voice service to enable calls.

> Restoring a `.luna` backup replaces data on the target device and requires re-entering API keys (keys are never exported in plaintext). Luna Preview uses a separate package ID and isolated storage.

<details>
<summary>Visual Gallery Archive · Earlier Beta 0.2.0 – 0.3.0 Designs</summary>

<br />

<p align="center">
  <img width="48%" src="docs/images/beta030/twilight.webp" alt="Beta 0.3.0 Twilight Banner">
  &nbsp;
  <img width="48%" src="docs/images/beta030/midnight.webp" alt="Beta 0.3.0 Midnight Banner">
</p>

<p align="center">
  <img width="31%" src="docs/images/beta021/chat-dawn.webp" alt="Dawn theme">
  &nbsp;
  <img width="31%" src="docs/images/beta020/call.webp" alt="Voice call">
  &nbsp;
  <img width="31%" src="docs/images/beta021/chat-dusk.webp" alt="Dusk theme">
</p>

<p align="center">
  <a href="docs/images/beta021/dawn.webp">Dawn Wallpaper</a> · <a href="docs/images/beta021/dusk.webp">Dusk Wallpaper</a> · <a href="docs/images/beta020/perspective.webp">Character Perspective</a> · <a href="docs/images/beta020/memories.webp">Memory Import</a> · <a href="docs/images/luna.webp">Original Artwork</a>
</p>

</details>

## Community & Development

<p>
  <a href="https://github.com/younai666/luna/issues/new/choose">Issues & Feature Ideas</a>
  &nbsp;·&nbsp;
  <a href="SECURITY.md">Security Policy</a>
  &nbsp;·&nbsp;
  <a href="docs/images/qq-group-884866057-qr.jpg">QQ Group 884866057</a>
</p>

> Please use fictional examples in public reports. Never upload API keys, `.luna` backups, or private chats to issues.

- **Build & verification guide**: [CONTRIBUTING.md](CONTRIBUTING.md) · [Architecture & 14-Domain Map](docs/ARCHITECTURE.md) · [Performance Baselines](docs/PERFORMANCE.md) · [Handoff](docs/HANDOFF.md) · [Development History](docs/DEV_SUMMARY.md)
- **License**: Released under [GPL-3.0](LICENSE). Third-party components retain their respective licenses.
