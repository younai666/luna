<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/beta031/hero-dark.webp">
  <img width="100%" src="docs/images/beta031/hero-light.webp" alt="Luna · 安卓端本地记忆 AI 角色聊天">
</picture>

<br />

<h3>把上次的话，接着聊下去。</h3>

<p>
  基于 <b>Flutter</b>、<b>Rust</b> 与 <b>Kotlin</b> 打造的开源安卓 AI 角色聊天应用。<br />
  私聊、群聊、实时语音通话与朋友圈，所有对话和长期记忆都留在你的手机里。
</p>

<p>
  <a href="https://github.com/younai666/luna/releases/tag/v1.0.18"><img src="https://img.shields.io/badge/版本-Beta%200.3.1%20(v1.0.18)-d88c9a?style=flat-square" alt="Beta 0.3.1"></a>
  <a href="https://github.com/younai666/luna/releases"><img src="https://img.shields.io/github/downloads/younai666/luna/total?style=flat-square&color=8e7dbe&label=总下载" alt="总下载"></a>
  <a href="https://github.com/younai666/luna/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/younai666/luna/ci.yml?branch=main&style=flat-square&label=CI" alt="CI"></a>
  <img src="https://img.shields.io/badge/Android-7.0%2B-3ddc84?style=flat-square" alt="Android 7.0+">
  <img src="https://img.shields.io/badge/技术栈-Flutter%203.50%20%C2%B7%20Rust%201.101-5c6b73?style=flat-square" alt="Flutter + Rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/协议-GPL--3.0-2d3142?style=flat-square" alt="GPL-3.0"></a>
</p>

<p>
  <a href="README.md"><b>English</b></a>
  &nbsp;·&nbsp;
  <a href="#下载与快速上手"><b>下载 APK</b></a>
  &nbsp;·&nbsp;
  <a href="docs/releases/v1.0.18.md">Beta 0.3.1 更新说明</a>
  &nbsp;·&nbsp;
  <a href="#底层架构">底层架构</a>
  &nbsp;·&nbsp;
  <a href="docs/PRIVACY.md">数据与隐私</a>
  &nbsp;·&nbsp;
  <a href="docs/images/qq-group-884866057-qr.jpg">QQ 交流群</a>
</p>

</div>

---

> [!TIP]
> **Beta 0.3.1（`1.0.18+4034`）现已发布** — 全栈升级至 **Rust 1.101（Edition 2024）**、**Flutter 3.50**、**Gradle 9.5** 与 **Kotlin 2.4**；落地双向**零 Base64** 图片传输、壁纸**零离屏 `saveLayer`** 柔和滚动边缘、角色/群聊记忆库 **SQL 原生分页**、阿里云百炼实时通话拍照状态机加固、后台**群聊主动通知**全链路实测闭环与全方向 EXIF 自动扶正。Beta 0.3.0 用户可直接无感覆盖升级。[查看完整更新日志 →](docs/releases/v1.0.18.md)

<details>
<summary>从 Beta 0.2.1 或更早版本升级？请先看这里</summary>

Beta 0.3.0 及以上版本使用 **v27** 本地记忆库结构。升级前请先在旧版「我 → 备份与恢复 → 本地加密备份」导出 `.luna` 文件，另存到应用外并妥善保管密码，再直接覆盖安装（请勿卸载）。旧版本无法打开升级后的 v27 数据库，请保留升级前的备份。

</details>

## 为什么选择 Luna？

<table>
  <tr>
    <td width="50%" valign="top">
      <b>自然的私聊与群聊节奏</b><br />
      一对一深入陪伴，或拉多位角色进群互动；支持多气泡节奏、行内 Markdown、消息引用、群内引用旧照片与可选的「私聊关系起点」。
    </td>
    <td width="50%" valign="top">
      <b>全本地 v27 记忆引擎</b><br />
      内置原文全文检索、可手动编辑的「核心印象」与「近期语境」、支持 SQL 分页的长期记忆库与后台梦境巩固整理，全部保存在本地设备。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <b>实时语音与看图通话</b><br />
      支持全双工实时语音通话（OpenAI Realtime、阿里云百炼 Qwen-Omni 等），通话中可直接拍照发图给角色看，支持悬浮窗并自然衔接聊天上下文。
    </td>
    <td width="50%" valign="top">
      <b>多步原生联网与检索工具</b><br />
      按需自动组合调用网页搜索、公开链接阅读、多平台热榜（微博 / 知乎 / B 站 / 抖音 / V2EX / HN）、多城市逐小时天气对比与本机记忆检索，并带隐私防火墙。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <b>高定质感与轻快渲染</b><br />
      支持按角色定制聊天壁纸（零 <code>saveLayer</code> 柔和渐隐边缘）、双源 Monet 取色、纯黑 OLED、12–22 消息字号无级调节，以及可选液态玻璃视觉。
    </td>
    <td width="50%" valign="top">
      <b>本地优先隐私与加密备份</b><br />
      API 密钥由 Android Keystore 加密并在 Rust 内存清零；支持单文件密码加密的 <code>.luna</code> 备份与冷启动原子回滚恢复。
    </td>
  </tr>
</table>

## 界面一览

<p align="center">
  <a href="docs/images/beta030/persona.webp"><img width="31.5%" src="docs/images/beta030/persona.webp" alt="人设与私聊关系起点"></a>
  &nbsp;
  <a href="docs/images/beta030/memory.webp"><img width="31.5%" src="docs/images/beta030/memory.webp" alt="核心印象与分页记忆流"></a>
  &nbsp;
  <a href="docs/images/beta030/search.webp"><img width="31.5%" src="docs/images/beta030/search.webp" alt="聊天原话全文检索"></a>
</p>

- **从老朋友开始聊** — 分别设定性格、生活场景、说话风格与可选的「私聊关系起点」；支持 AI 一句话起草人设与 Tavern V2/V3 角色卡导入导出。
- **记住了什么，由你说了算** — 在「记忆」页随时查看和改写核心印象，对照原话审核「待确认变更」，并在支持 SQL 分页与跨页搜索的记忆库中轻松管理长期回忆。
- **只把消息放大一点** — 在「主题 → 消息字号」于 `12` 到 `22` 间实时预览，气泡跟随排版，输入栏、时间戳与媒体保持克制协调。

<p align="center">
  <img width="100%" src="docs/images/beta030/sizes.webp" alt="同一段对话在消息字号 12、16 和 22 下的效果">
</p>

## 支持的模型服务（自备密钥，直连无中转）

Luna 不提供中心化代理服务器，也不设账号墙；你自行选择并配置模型服务，请求由手机端直连。

| 能力 | 支持范围 |
| --- | --- |
| **文本与视觉对话** | OpenAI 兼容接口、Anthropic Claude、Google Gemini（支持按角色独立配置） |
| **原生工具调用** | 多轮并行 `web_search`、`read_url`、`web_trends`、多城天气与本机 `memory_search` |
| **语音与实时通话** | OpenAI Realtime、阿里云百炼（Qwen-Omni / Qwen3 TTS & ASR）、ElevenLabs 等 |
| **图片生成** | 按角色独立配置生图接口，经双向零 Base64 本地 Spool 通道落盘显示 |

> 生成回复会把所需上下文发送到你配置的模型服务，联网工具会向第三方发起公开查询或页面抓取，服务商可能按用量计费。详情请参阅 [数据与隐私说明](docs/PRIVACY.md)。

## 底层架构

```mermaid
flowchart LR
  UI["Flutter 3.50 界面层\n私聊 · 群聊 · 朋友圈 · 语音通话\n标准模式（零着色器）/ 液态玻璃"]
  FRB["flutter_rust_bridge\n+ 双向零 Base64 文件通道"]
  RS["Rust 1.101 核心引擎（Edition 2024）\nSQLite v27 · 6 阶段记忆召回 · 梦境巩固\n生活时间线 · 多协议适配 · 免密钥联网工具"]
  AND["Kotlin 2.4 原生服务层\nKeystore 密钥库 · WorkManager 主动唤醒\n前台通话与悬浮窗 · EXIF 扶正 · 原子恢复"]

  UI <--> FRB
  FRB <--> RS
  UI <--> AND
  RS <--> AND
```

- **默认模式 100% 零着色器**：标准模式不加载 `.frag` 着色器，自定义壁纸边缘采用像素对齐覆盖条而非全屏 `ShaderMask` 离屏渲染。
- **单一真相源后台调度**：`private_chat.sqlite3` 与 `detached_jobs` 统一驱动通知栏快捷回复、群聊主动推送与前台同步，避免丢消息或重复回魂。

## 下载与快速上手

**Android 7.0+** · **`1.0.18+4034`（Beta 0.3.1）** · 只需安装一个匹配架构的 APK：

| 设备类型 | 直接下载 | 说明 |
| --- | --- | --- |
| **绝大多数安卓手机与平板** | **[Luna-1.0.18-arm64-v8a.apk](https://github.com/younai666/luna/releases/download/v1.0.18/Luna-1.0.18-arm64-v8a.apk)** | 推荐安装 |
| 旧款 32 位 ARM 设备 | [Luna-1.0.18-armeabi-v7a.apk](https://github.com/younai666/luna/releases/download/v1.0.18/Luna-1.0.18-armeabi-v7a.apk) | 32 位老机型 |
| x86_64 安卓模拟器 | [Luna-1.0.18-x86_64.apk](https://github.com/younai666/luna/releases/download/v1.0.18/Luna-1.0.18-x86_64.apk) | 桌面模拟器 |

[核对 SHA-256 校验值](https://github.com/younai666/luna/releases/download/v1.0.18/SHA256SUMS.txt) &nbsp;·&nbsp; [全部历史版本](https://github.com/younai666/luna/releases)

1. 打开 **Luna** 会话，点击右上角设置，进入「模型 → 文本模型」。
2. 选择 OpenAI 兼容接口、Anthropic 或 Gemini，填写服务地址与 API 密钥，选定模型即可开始聊天。
3. 点击首页「＋」新建角色、导入 Tavern 角色卡或发起群聊；如需语音通话，再按需配置语音服务与音色。

> 恢复 `.luna` 备份会替换目标设备的数据，且出于安全原因不会导出明文密钥，恢复后需重新填写 API 密钥。Luna Preview 使用独立包名，数据互不覆盖。

<details>
<summary>历史视觉画廊 · Beta 0.2.0 – 0.3.0</summary>

<br />

<p align="center">
  <img width="48%" src="docs/images/beta030/twilight.webp" alt="Beta 0.3.0 晨昏横幅">
  &nbsp;
  <img width="48%" src="docs/images/beta030/midnight.webp" alt="Beta 0.3.0 午夜横幅">
</p>

<p align="center">
  <img width="31%" src="docs/images/beta021/chat-dawn.webp" alt="朝霞主题">
  &nbsp;
  <img width="31%" src="docs/images/beta020/call.webp" alt="语音通话">
  &nbsp;
  <img width="31%" src="docs/images/beta021/chat-dusk.webp" alt="夜幕主题">
</p>

<p align="center">
  <a href="docs/images/beta021/dawn.webp">朝霞壁纸</a> · <a href="docs/images/beta021/dusk.webp">夜幕壁纸</a> · <a href="docs/images/beta020/perspective.webp">角色视角</a> · <a href="docs/images/beta020/memories.webp">记忆导入</a> · <a href="docs/images/luna.webp">早期主视觉</a>
</p>

</details>

## 交流与开发

<p>
  <a href="https://github.com/younai666/luna/issues/new/choose">反馈与建议</a>
  &nbsp;·&nbsp;
  <a href="SECURITY.md">安全反馈</a>
  &nbsp;·&nbsp;
  <a href="docs/images/qq-group-884866057-qr.jpg">QQ 群 884866057</a>
</p>

> 提交问题时请使用虚构示例，切勿上传 API 密钥、`.luna` 备份或真实私人聊天记录。

- **开发者文档**：[贡献指南](CONTRIBUTING.md) · [架构与 14 域路由](docs/ARCHITECTURE.md) · [性能基线](docs/PERFORMANCE.md) · [交接摘要](docs/HANDOFF.md) · [开发记录](docs/DEV_SUMMARY.md)
- **开源协议**：遵循 [GPL-3.0](LICENSE) 开源许可，第三方组件保留各自原有许可声明。
