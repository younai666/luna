<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/luna-night.webp">
  <img width="100%" src="docs/images/luna.webp" alt="Luna · 安卓 AI 角色聊天。两只猫坐在屋顶，看城市上空的弯月。">
</picture>

<p align="center">
  <a href="README.md"><b>English</b></a>　 · 　<a href="https://github.com/younai666/luna/releases/download/v1.0.15/Luna-1.0.15-arm64-v8a.apk"><b>下载安卓安装包</b></a>　 · 　<a href="https://github.com/younai666/luna/releases/tag/v1.0.15">Beta 0.2.1</a>　 · 　<a href="docs/PRIVACY.md">数据与隐私</a>
</p>

**Luna 是一款开源的 Android AI 角色聊天应用。** 接着上周的话题往下聊，把几个角色拉进群里互相认识，或者在回家路上给其中一位打个电话。聊天记录、记忆和朋友圈都保存在手机里。

需要自备文本模型服务，Luna 不附带额度。服务商可能收费，语音和生图按需配置。

## 每段对话，都有自己的天色

桌面上那枚粉色弯月里，藏着一只猫耳气泡。点进去，给常说早安的人留一片朝霞，给总在深夜出现的人留一弯屋顶上的月亮。

打开私聊，点右上角设置，进入**「聊天背景」**。从相册挑一张照片，或自己调个纯色。点「恢复默认背景」就能重新跟随全局设置，其他会话不受影响。

<p align="center">
  <a href="docs/images/beta021/chat-dawn.webp"><img width="31%" src="docs/images/beta021/chat-dawn.webp" alt="朝霞下的私聊"></a>
  <a href="docs/images/beta021/preview.webp"><img width="31%" src="docs/images/beta021/preview.webp" alt="聊天背景设置与气泡、输入框预览"></a>
  <a href="docs/images/beta021/chat-dusk.webp"><img width="31%" src="docs/images/beta021/chat-dusk.webp" alt="星空下的私聊"></a>
</p>

<p align="center">
  Android 15 模拟器 · Beta 0.2.1<br>保存同款壁纸　<a href="https://raw.githubusercontent.com/younai666/luna/v1.0.15/docs/images/beta021/dawn.webp">朝霞</a>　 · 　<a href="https://raw.githubusercontent.com/younai666/luna/v1.0.15/docs/images/beta021/dusk.webp">夜幕</a>
</p>

## 下载安装

Android 7.0 及以上 · `1.0.15+4025` · 只需安装一个 APK。

| 设备 | 下载 | 大小 |
| :--- | :--- | ---: |
| 大多数安卓手机和平板 | **[arm64-v8a](https://github.com/younai666/luna/releases/download/v1.0.15/Luna-1.0.15-arm64-v8a.apk)** | 12.08 MiB |
| 较早的 32 位 ARM 设备 | [armeabi-v7a](https://github.com/younai666/luna/releases/download/v1.0.15/Luna-1.0.15-armeabi-v7a.apk) | 11.22 MiB |
| x86_64 安卓模拟器 | [x86_64](https://github.com/younai666/luna/releases/download/v1.0.15/Luna-1.0.15-x86_64.apk) | 12.35 MiB |

[SHA-256 校验值](https://github.com/younai666/luna/releases/download/v1.0.15/SHA256SUMS.txt) · [本版更新说明](docs/releases/v1.0.15.md) · [历史版本](https://github.com/younai666/luna/releases)

**已安装公开版？** 先到「我 → 备份与恢复 → 本地加密备份」导出一份 `.luna` 文件，再直接覆盖安装。请勿卸载原应用，也不要用旧版打开升级后的数据。Luna Preview 单独安装，数据不会自动迁移。

## 第一次打开

1. 进入 **Luna** 的会话，点右上角设置，选择「模型 → 文本模型」。支持 OpenAI 兼容接口、Anthropic 和 Gemini。填写服务地址、必要的密钥并选择模型。
2. 回到聊天页发一句话。在首页点 **「＋」** 可以添加角色或发起群聊。
3. 想打电话，在「模型 → 语音模型」里配置服务和音色。普通通话还需要文本模型，部分服务支持实时通话。

**哪些内容会离开手机？** 模型请求用到的消息、角色设定、相关记忆、图片或语音会发给你选择的服务商。搜索和天气也会访问第三方。分享敏感内容前，请先阅读[数据与隐私说明](docs/PRIVACY.md)。

## 聊过的事，还能接着聊

**「我什么时候说过？」** 角色偶尔会从自己的视角翻出刚才几句对话。气泡换了边，原话没换。引用来自本机的聊天记录。

**「你看得到吗？」** 电话里说不清，就分享一张照片。挂断后，聊天里只留一条通话记录，下一句可以继续打字。看图需要所选服务支持。

**「其实我们认识很久了。」** 在「记忆摘要」里导入私聊记忆，先在本机预览，逐条修改，再决定哪些值得留下。选择「智能整理」并确认后，资料才会发给文本模型。

<details>
<summary>查看角色视角、语音通话与记忆摘要 · Beta 0.2.0</summary>

<p align="center">
  <a href="docs/images/beta020/perspective.webp"><img width="31%" src="docs/images/beta020/perspective.webp" alt="角色视角"></a>
  <a href="docs/images/beta020/call.webp"><img width="31%" src="docs/images/beta020/call.webp" alt="带字幕的语音通话"></a>
  <a href="docs/images/beta020/memories.webp"><img width="31%" src="docs/images/beta020/memories.webp" alt="导入后的记忆流"></a>
</p>

Android 15 模拟器截图，使用虚构资料和本地模拟回复。

</details>

**准备换手机？** 恢复备份会替换目标设备上的本地数据。请保管好备份密码。备份不包含 API 密钥，恢复后需要重新绑定服务，按需开启主动消息。

## 交流与开发

[报告问题](https://github.com/younai666/luna/issues) · [安全反馈](SECURITY.md) · QQ 群 **884866057** [查看二维码](docs/images/qq-group-884866057-qr.jpg)<br>
分享截图或提交问题前，请遮住密钥、私人对话和记忆内容。

Flutter 界面 · Rust 存储与模型协议 · Kotlin 安卓系统集成<br>
[贡献指南](CONTRIBUTING.md) · [架构与测试](docs/ARCHITECTURE.md) · [构建与交接](docs/HANDOFF.md) · [开发记录](docs/DEV_SUMMARY.md)

[younai666](https://github.com/younai666) · [GPL-3.0](LICENSE) · 第三方组件保留各自的许可声明。
