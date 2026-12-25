<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/beta030/midnight.webp">
  <img width="100%" src="docs/images/beta030/twilight.webp" alt="Luna · 两只猫在屋顶聊天">
</picture>

<p align="center">
  <b>安卓 AI 角色聊天，记得上次聊到哪儿。</b>
</p>

<p align="center">
  <a href="README.md">English</a>　 · 　<a href="docs/releases/v1.0.17.md">Beta 0.3.0</a>　 · 　<a href="https://github.com/younai666/luna/releases/tag/v1.0.17">下载 APK</a>　 · 　<a href="docs/PRIVACY.md">数据与隐私</a>
</p>

和一个角色私聊，拉几个朋友进群，或在回家路上打通电话。Luna 把聊天、记忆和朋友圈保存在你的手机上。你选择模型服务，服务商可能按请求收费。

> [!WARNING]
> **Beta 0.3.0 是一次大重构，包含破坏性更新。** 请先在旧版「我 → 备份与恢复 → 本地加密备份」导出 `.luna` 文件，另存到应用外并保管好密码。Beta 0.2.1 用户直接覆盖安装，请勿卸载。升级后的 v27 记忆库无法用旧版打开，请保留升级前的备份。

## 那只偷袜子的猫叫什么来着？

<p align="center">
  <a href="docs/images/beta030/persona.webp"><img width="32%" src="docs/images/beta030/persona.webp" alt="人设与私聊关系起点"></a>
  <a href="docs/images/beta030/memory.webp"><img width="32%" src="docs/images/beta030/memory.webp" alt="核心印象和记忆流"></a>
  <a href="docs/images/beta030/search.webp"><img width="32%" src="docs/images/beta030/search.webp" alt="搜索 Mochi 的聊天原话"></a>
</p>

**从哪儿认识的？** 在人设里写下性格、生活场景和说话风格。给私聊填一个关系起点，你们就能从老朋友开始聊。

**后来发生了什么？** 打开「记忆」，看看对方形成了怎样的印象，修改或移除记错的细节。想看当时的原话，可以按关键词查聊天记录。猫叫 Mochi，袜子还没找到。

**聊到外面的世界。** 把照片发到群里，引用它继续讨论。也可以让角色读公开网页、查热榜，或比较两座城市未来一天的天气。

**把消息放大一点。** 在「主题 → 消息字号」里，从 12 到 22 选个看着舒服的大小。气泡跟着文字一起变，输入栏和时间戳保持原样。单独换个强调色，聊天背景也不会跟着变色。

![同一段对话在消息字号 12、16 和 22 下的效果](docs/images/beta030/sizes.webp)

## 安装与第一次对话

Android 7.0+ · `1.0.17+4033` · 只需安装一个 APK

| 设备 | APK |
| --- | --- |
| 大多数手机和平板 | **[arm64-v8a](https://github.com/younai666/luna/releases/download/v1.0.17/Luna-1.0.17-arm64-v8a.apk)** |
| 旧款 32 位 ARM 设备 | [armeabi-v7a](https://github.com/younai666/luna/releases/download/v1.0.17/Luna-1.0.17-armeabi-v7a.apk) |
| x86_64 安卓模拟器 | [x86_64](https://github.com/younai666/luna/releases/download/v1.0.17/Luna-1.0.17-x86_64.apk) |

[SHA-256](https://github.com/younai666/luna/releases/download/v1.0.17/SHA256SUMS.txt) · [历史版本](https://github.com/younai666/luna/releases)

1. 打开 **Luna** 会话，点右上角设置，进入「模型 → 文本模型」。
2. 选择 OpenAI 兼容接口、Anthropic 或 Gemini，填写服务地址和所需密钥，选择模型，发出第一条消息。
3. 从首页「＋」添加角色或发起群聊。语音通话需另配语音服务和音色。

模型服务会收到生成回复所需的上下文。联网工具会向第三方发送查询或网址。恢复备份会替换目标设备的数据，密钥需重新配置。Luna Preview 独立安装，数据不会自动迁移。

<details>
<summary>旧版画廊与壁纸 · Beta 0.2.0 / 0.2.1</summary>

<p align="center">
  <img width="31%" src="docs/images/beta021/chat-dawn.webp" alt="Dawn">
  <img width="31%" src="docs/images/beta020/call.webp" alt="Call">
  <img width="31%" src="docs/images/beta021/chat-dusk.webp" alt="Dusk">
</p>

[朝霞](docs/images/beta021/dawn.webp) · [夜幕](docs/images/beta021/dusk.webp) · [角色视角](docs/images/beta020/perspective.webp) · [记忆导入](docs/images/beta020/memories.webp)

</details>

## 交流与开发

[反馈与建议](https://github.com/younai666/luna/issues/new/choose) · [安全反馈](SECURITY.md) · [QQ 884866057](docs/images/qq-group-884866057-qr.jpg)

提交问题请使用虚构示例，勿上传密钥、备份或私人聊天。

Flutter · Rust · Kotlin　/　[贡献指南](CONTRIBUTING.md) · [架构与测试](docs/ARCHITECTURE.md) · [交接](docs/HANDOFF.md) · [开发记录](docs/DEV_SUMMARY.md) · [GPL-3.0](LICENSE)

第三方组件保留各自的许可声明。
