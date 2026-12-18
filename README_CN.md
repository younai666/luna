![Luna · 安卓 AI 角色聊天，私聊与群聊](docs/images/luna.webp)

[English](README.md)　/　**简体中文**　 · 　[发行说明](docs/releases/v1.0.14.md)　 · 　[数据与隐私](docs/PRIVACY.md)

# 晚安。

二十五秒后：对了。

Luna 是一款开源的 Android AI 角色聊天应用。跟一个人慢慢聊，把几个夜猫子拉进同一个群，或者聊到一半，打个电话。聊天记录、记忆和朋友圈都保存在手机上。

**需要自备文本模型服务**，不附带额度。语音和生图可选。

## Luna Beta 0.2.0

[**下载安卓安装包 · 大多数手机**](https://github.com/younai666/luna/releases/download/v1.0.14/Luna-1.0.14-arm64-v8a.apk)　·　[完整更新说明](docs/releases/v1.0.14.md)

Android 7.0 及以上，选一个 APK 即可。

| 安装包 | 适用设备 | 大小 |
| :--- | :--- | ---: |
| [arm64-v8a](https://github.com/younai666/luna/releases/download/v1.0.14/Luna-1.0.14-arm64-v8a.apk) | 主流安卓手机和平板 | 12.12 MiB |
| [armeabi-v7a](https://github.com/younai666/luna/releases/download/v1.0.14/Luna-1.0.14-armeabi-v7a.apk) | 较早的 32 位 ARM 设备 | 11.26 MiB |
| [x86_64](https://github.com/younai666/luna/releases/download/v1.0.14/Luna-1.0.14-x86_64.apk) | x86_64 安卓模拟器 | 12.39 MiB |

[GitHub 发行页](https://github.com/younai666/luna/releases/tag/v1.0.14) · [SHA-256](https://github.com/younai666/luna/releases/download/v1.0.14/SHA256SUMS.txt) · `1.0.14+4024`

**从公开版升级**：先到「我 → 备份与恢复 → 本地加密备份」保存一份 `.luna` 文件，再直接覆盖安装。不要卸载旧版，也不要用旧版打开升级后的数据库。Luna Preview 单独安装，数据不会自动迁移。

## 不用再从「你好」开始

**认识很久了？** 在「记忆摘要」里带入你愿意保留的事。先预览，改一改，再决定哪些值得记住。普通预览在本机完成，智能整理需确认后才调用模型。

**「我什么时候说过？」** 角色偶尔能从自己的视角翻出刚才几句对话。气泡换了边，原话没换。引用来自本机记录，不用生图。

**打电话说不清？** 分享一张照片。挂断后聊天里只留一条通话记录，下一句可以继续打字。图片理解需要所选服务支持。

## 在 Luna 里

<p align="center">
  <a href="docs/images/beta020/perspective.webp"><img width="31%" src="docs/images/beta020/perspective.webp" alt="角色视角"></a>
  <a href="docs/images/beta020/call.webp"><img width="31%" src="docs/images/beta020/call.webp" alt="通话字幕与照片入口"></a>
  <a href="docs/images/beta020/memories.webp"><img width="31%" src="docs/images/beta020/memories.webp" alt="导入后的记忆流"></a>
</p>

Beta 0.2.0 · Android 15 模拟器截图，使用虚构资料和本地模拟回复。点击可放大。

<details>
<summary>回看 Alpha 0.1.8 · 私聊、群聊与外观</summary>

<p align="center">
  <a href="docs/images/alpha018/hero-1-dm-oled.webp"><img width="31%" src="docs/images/alpha018/hero-1-dm-oled.webp" alt="深色私聊"></a>
  <a href="docs/images/alpha018/hero-2-group-ivory.webp"><img width="31%" src="docs/images/alpha018/hero-2-group-ivory.webp" alt="浅色群聊"></a>
  <a href="docs/images/alpha018/hero-3-image-amber.webp"><img width="31%" src="docs/images/alpha018/hero-3-image-amber.webp" alt="聊天内生图"></a>
</p>

<p align="center">
  <a href="docs/images/alpha018/feature-group-mention.webp"><img width="31%" src="docs/images/alpha018/feature-group-mention.webp" alt="群聊点名"></a>
  <a href="docs/images/alpha018/feature-memory.webp"><img width="31%" src="docs/images/alpha018/feature-memory.webp" alt="角色记忆"></a>
  <a href="docs/images/alpha018/feature-sticker-drawer.webp"><img width="31%" src="docs/images/alpha018/feature-sticker-drawer.webp" alt="表情抽屉"></a>
</p>

<p align="center">
  <a href="docs/images/alpha018/feature-providers.webp"><img width="31%" src="docs/images/alpha018/feature-providers.webp" alt="模型服务"></a>
  <a href="docs/images/alpha018/feature-theme.webp"><img width="31%" src="docs/images/alpha018/feature-theme.webp" alt="外观设置"></a>
  <a href="docs/images/alpha018/feature-me-backup.webp"><img width="31%" src="docs/images/alpha018/feature-me-backup.webp" alt="本地备份"></a>
</p>

</details>

## 第一次打开

1. 打开 Luna 的会话，点右上角设置，进入「模型 → 文本模型」。填写服务地址、必要的密钥并选择模型。支持 OpenAI 兼容接口、Anthropic 和 Gemini。生图模型可选。
2. 回到聊天页发一句话。想换个人聊，点首页右上角的「＋」添加角色或发起群聊。
3. 语音可选。在「模型 → 语音模型」配置服务，选择音色与语速。普通通话还需要文本模型，部分服务支持实时通话。
4. 想换手机，在「我 → 备份与恢复」导出加密备份。恢复会替换目标设备上的现有数据，文件不含 API 密钥。请记好密码，恢复后重新绑定服务，按需开启主动消息。

**本地保存不等于离线推理。** 对话所需的消息、角色设定、相关记忆、必要的图片或语音会发给你配置的服务，可能产生费用。搜索、天气等功能也会访问第三方。详见[数据流向和隐私说明](docs/PRIVACY.md)。

## 参与项目

[报告问题](https://github.com/younai666/luna/issues) · [贡献指南](CONTRIBUTING.md) · [架构与测试](docs/ARCHITECTURE.md) · [构建与交接](docs/HANDOFF.md) · [开发摘要](docs/DEV_SUMMARY.md) · [安全反馈](SECURITY.md)

QQ 交流群 **884866057** · [查看二维码](docs/images/qq-group-884866057-qr.jpg)。反馈问题时，请遮住密钥和私人对话。

[younai666](https://github.com/younai666) · [GPL-3.0](LICENSE) · 第三方代码保留各自的许可声明。
