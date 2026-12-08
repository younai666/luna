<p id="qq-group" align="center">
  <strong>QQ 交流群 / QQ Community Group：<code>884866057</code></strong>（Ai交流群-luna）<br>
  <sub>Scan the QR code with QQ to join discussion, feedback &amp; character sharing</sub>
</p>

<p align="center">
  <a href="docs/images/qq-group-884866057-qr.jpg"><img src="docs/images/qq-group-884866057-qr.jpg" width="168" alt="Luna QQ Group QR Code (884866057)"></a>
</p>

---

<p align="center">
  <img src="assets/icon/luna_icon.webp" alt="Luna crescent-and-cat icon" width="112">
</p>

<h1 align="center">Luna</h1>

<p align="center">
  <strong>An immersive AI character chat app with an iMessage-like texting experience.</strong><br>
  Bring your own text &amp; image models. Keep every conversation, memory, and API key strictly on your phone.
</p>

<p align="center">
  <a href="https://github.com/younai666/luna/releases/latest"><img src="https://img.shields.io/badge/Release-Alpha%200.1.4-2563EB?style=flat-square&logo=android&logoColor=white" alt="luna Alpha 0.1.4"></a>
  <img src="https://img.shields.io/badge/Android-7.0%2B-10B981?style=flat-square" alt="Android 7.0+">
  <img src="https://img.shields.io/badge/Stack-Flutter%20%2B%20Rust%20%2B%20GLSL-111827?style=flat-square" alt="Flutter + Rust + GLSL">
  <img src="https://img.shields.io/badge/Privacy-Local--First%20%C2%B7%20BYOK-EC4899?style=flat-square" alt="Local-First BYOK">
  <a href="#qq-group"><img src="https://img.shields.io/badge/QQ%20Group-884866057-12B7F5?style=flat-square" alt="QQ Group 884866057"></a>
</p>

<p align="center">
  <a href="https://github.com/younai666/luna/releases/latest"><strong>Download luna Alpha 0.1.4</strong></a> ·
  <a href="#qq-group">QQ Group</a> ·
  <a href="#why-luna-feels-different">Features</a> ·
  <a href="#whats-new-in-alpha-014">What's New</a> ·
  <a href="#install-on-android">Install</a> ·
  <a href="docs/PRIVACY.md">Privacy</a> ·
  <a href="README_CN.md"><strong>简体中文</strong></a>
</p>

<br>

<p align="center">
  <a href="docs/images/beta5/hero-1-imessage.webp"><img src="docs/images/beta5/hero-1-imessage.webp" width="23.5%" alt="OLED pure black chat with Apple blue bubbles, quoted reply, heart reaction, and grouped bubbles"></a>
  <a href="docs/images/beta5/hero-3-ivory-draft.webp"><img src="docs/images/beta5/hero-3-ivory-draft.webp" width="23.5%" alt="Warm ivory day mode with jade bubbles, heart reaction, and a saved quoted draft in the Liquid Glass composer"></a>
  <a href="docs/images/beta5/hero-2-image-chat.webp"><img src="docs/images/beta5/hero-2-image-chat.webp" width="23.5%" alt="Midnight ocean blue chat featuring live AI image generation, image quote, and heart reaction"></a>
  <a href="docs/images/beta5/hero-4-search-chat.webp"><img src="docs/images/beta5/hero-4-search-chat.webp" width="23.5%" alt="Ice-mist light mode with rose-coral bubbles, snappy multi-turn texting, quote reply, and heart reaction"></a>
</p>

<p align="center">
  <sub>Captured on Android 15 with the signed Beta 5 build and live models — four different palettes, zero mockups, zero walls of robot text.</sub>
</p>

---

## Why Luna feels different

Most AI chat apps feel like filing a support ticket with a very polite spreadsheet. **Luna** is built to feel like texting someone you actually want to hear back from.

### 1. Texting that actually breathes

Replies arrive in natural, grouped bubbles with realistic typing pauses — not a 400-word essay dumped in one slab. Long-press any bubble to copy, select, or quote it, and tap a sent quote to jump right back to its source. Reactions sit playfully on the corner of the message that earned them.

Walk away mid-sentence? Your unsent text, attached quote, and picked photos stay saved per conversation across role switches and app restarts. If the network hiccups, tap retry right next to your original bubble without duplicating history. And when hours pass between messages, Luna quietly places clean local time dividers and keeps your character aware of the gap (without confusing a 20-minute break in texting for how long you spent walking by the river).

<p align="center">
  <a href="docs/images/beta5/hero-1-imessage.webp"><img src="docs/images/beta5/hero-1-imessage.webp" width="31%" alt="Immersive multi-turn chat with grouped bubbles, quote reply, heart reaction, and Liquid Glass bar"></a>
  <a href="docs/images/beta5/feature-quote-menu.webp"><img src="docs/images/beta5/feature-quote-menu.webp" width="31%" alt="Liquid Glass floating action menu on long-press with Copy, Select All, and Quote"></a>
  <a href="docs/images/beta5/hero-4-search-chat.webp"><img src="docs/images/beta5/hero-4-search-chat.webp" width="31%" alt="Snappy multi-turn banter in Ice-Mist light theme with quote and heart reaction"></a>
</p>

---

### 2. Paint the moment right inside the chat

Talk about a rainy Kyoto bookshop, and ask your character to send you a photo of it — Luna routes image requests directly to your configured image model and drops the result straight into the feed. You can also attach photos from your gallery, quote an image to keep riffing on it, or tap to zoom full-screen and save the original straight to your phone.

<p align="center">
  <a href="docs/images/beta5/hero-2-image-chat.webp"><img src="docs/images/beta5/hero-2-image-chat.webp" width="32%" alt="Live AI-generated rainy Kyoto bookshop photo inside the chat with quoted image reply and heart reaction"></a>
  <a href="docs/images/beta5/feature-photo-viewer.webp"><img src="docs/images/beta5/feature-photo-viewer.webp" width="32%" alt="Full-screen immersive photo viewer"></a>
</p>

---

### 3. A memory that sticks — on your terms

Every character keeps a **560-character Core Impression** and a searchable **SQLite FTS5 Memory Stream** stored locally on your device. In the background, Luna's Observer & Reflector gently condense older turns, soft-retire stale facts, and let unpinned notes fade naturally over active days until a relevant cue warms them back up.

You stay in full control: pin the details that matter, edit the core impression, prune recent context passages, or wipe a character's memory in one tap. And when you switch back to an earlier thread, saved drafts and time-aware recall pick up right where you left off.

<p align="center">
  <a href="docs/images/beta5/feature-memory.webp"><img src="docs/images/beta5/feature-memory.webp" width="32%" alt="Character memory screen with core impression, pinned notes, active stream, and recent context"></a>
  <a href="docs/images/beta5/hero-3-ivory-draft.webp"><img src="docs/images/beta5/hero-3-ivory-draft.webp" width="32%" alt="Warm ivory chat with heart reaction and a saved quoted draft ready in the composer"></a>
</p>

---

### 4. Make every pixel yours — and bring your own keys

Luna ships with a custom **GLSL Liquid Glass** interface and soft-edge composer transitions that adapt gracefully between deep OLED darks and airy light themes. Pick any accent color, customize separate backgrounds for chats and for the Luna list, Moments, Me, and settings pages (solid colors via the floating HSV palette or your own gallery wallpapers), and style your bubbles however you like.

Under the hood, connect **OpenAI-compatible**, **Anthropic**, or **Gemini** endpoints with separate keys for text and image models. Luna also includes built-in free public web lookup (weather, news, and indexed posts) when a conversation calls for real-world context, plus in-app release updates and sanitized diagnostic logs.

<p align="center">
  <a href="docs/images/beta5/feature-appearance.webp"><img src="docs/images/beta5/feature-appearance.webp" width="30%" alt="Appearance editor with live bubble preview, accent swatches, and custom HSV color palettes"></a>
  <a href="docs/images/beta5/feature-providers.webp"><img src="docs/images/beta5/feature-providers.webp" width="30%" alt="Warm ivory model configuration screen with independent text and image providers"></a>
  <a href="docs/images/beta5/feature-settings-beta5.webp"><img src="docs/images/beta5/feature-settings-beta5.webp" width="30%" alt="Ice-mist settings screen with Appearance, Memory, Updates, Global Logs, and Beta 5 version"></a>
</p>

---

## What's New in Alpha 0.1.4

- **Cleaner replies and glass in build 4016.** Group replies use short bubbles, and groups can answer `@everyone` with reactions alone. Selection menus keep the text beneath the glass visible.
- **AI-assisted persona writing and a more complete profile.** Draft or polish a core persona with the same preview-and-apply flow as scenes. An optional gender field sits next to your nickname.
- **Ten-character group chats.** Invite 2–10 roles. They take turns around their schedules, pick up each other's jokes, quote specific messages, and add emoji reactions you can tap to see who reacted.
- **Animated stickers and a new composer.** Switch between the keyboard, stickers, and the full-width attachment tray. Share a GIF or animated WebP into Luna, or send a sticker without clearing your draft. Your collection and the AI collection are managed independently.
- **Nicknames and shared memories.** Set a global or group nickname. Characters can bring a shared group joke into private chat and carry everyday facts into groups. Private memories are kept out of group recall.
- **Quieter background activity.** Opt in to proactive group messages per group. On Android, a wave folds into one notification that opens the group. Mentions and the first unread message are easy to spot.
- **Better quiet search.** Luna can look up recent memes and niche references or read a public HTTPS link. It checks source quality and filters ads and repeated results before adding evidence to the conversation.

See the full [Alpha 0.1.4 release notes](docs/releases/v1.0.6.md).

---

## Install on Android

Luna requires **Android 7.0 (API 24) or later**. Choose a signed APK for your device from the [Alpha 0.1.4 release](https://github.com/younai666/luna/releases/tag/v1.0.6).

| APK | Best for |
| --- | --- |
| [Luna-1.0.6-arm64-v8a.apk](https://github.com/younai666/luna/releases/download/v1.0.6/Luna-1.0.6-arm64-v8a.apk) | Most modern Android phones and tablets *(recommended)* |
| [Luna-1.0.6-armeabi-v7a.apk](https://github.com/younai666/luna/releases/download/v1.0.6/Luna-1.0.6-armeabi-v7a.apk) | Older 32-bit ARM Android devices |
| [Luna-1.0.6-x86_64.apk](https://github.com/younai666/luna/releases/download/v1.0.6/Luna-1.0.6-x86_64.apk) | x86_64 Android emulators |

1. **Install or upgrade.** Open the new APK over your existing official Luna installation to keep your local data.
2. **Connect your model.** Open a character's chat and tap its settings button. Choose **模型 → 文本模型** *(Models → Text model)*, enter the provider URL and API key, and select a model. Set up **生图模型** *(Image model)* in the same menu for image generation.
3. **Stay up to date.** Open **我 → 检查更新** *(Me → Check for updates)* to download and verify future releases.

---

## Under the hood & Privacy

| Layer | Responsibility |
| --- | --- |
| **Flutter / Dart** | UI, Liquid Glass animations, drafts, retry flows, and conversation state |
| **Rust** | Model protocols, directive sanitization, free search, SQLite/FTS5 memory, and updater |
| **Kotlin** | Android Keystore v3 slot-bound encryption, VPN DNS observer, gallery, and installer |
| **GLSL** | Real-time Liquid Glass refraction and soft scroll-edge shaders |

- **Zero backend servers.** Your chats, characters, memories, and photos never touch a Luna server — we don't even own one.
- **Hardware-backed key storage.** API keys are encrypted at rest with Android Keystore and zeroized in Rust memory.
- **Transparent docs.** See [Privacy Guide](docs/PRIVACY.md), [Developer Summary](docs/DEV_SUMMARY.md), [Handoff & Build Guide](docs/HANDOFF.md), and [Security Policy](SECURITY.md).

Found a bug or have an idea? Open a [GitHub Issue](https://github.com/younai666/luna/issues).

## License

Luna is available under the [MIT License](LICENSE). Included third-party code retains its own license notices.

---

<p align="center">
  Crafted with care by <a href="https://github.com/younai666"><strong>younai666</strong></a> · <a href="README_CN.md">阅读中文完整介绍 →</a>
</p>
