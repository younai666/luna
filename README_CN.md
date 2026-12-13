![Luna · 安卓 AI 角色聊天，私聊与群聊](docs/images/luna.webp)

[English](README.md)　/　**简体中文**　 · 　[发行说明](docs/releases/v1.0.12.md)　 · 　[数据与隐私](docs/PRIVACY.md)

# 有些话，打到一半就想打电话。

现在可以了。

Luna 是一款开源的 Android AI 角色聊天应用。你可以和一个角色聊很久，也可以把几个作息完全不同的人拉进同一个群。聊天记录、记忆和朋友圈保存在手机上。**聊天需要自行配置模型服务**，Luna 不附带模型额度。

## 下载 Beta 0.1.9

Android 7.0 及以上。选一个 APK 即可，**大多数手机选第一行**。

| 安装包 | 适用设备 | 大小 |
| :--- | :--- | ---: |
| [arm64-v8a](https://github.com/younai666/luna/releases/download/v1.0.12/Luna-1.0.12-arm64-v8a.apk) | 主流安卓手机和平板 | 12.03 MiB |
| [armeabi-v7a](https://github.com/younai666/luna/releases/download/v1.0.12/Luna-1.0.12-armeabi-v7a.apk) | 较早的 32 位 ARM 设备 | 11.17 MiB |
| [x86_64](https://github.com/younai666/luna/releases/download/v1.0.12/Luna-1.0.12-x86_64.apk) | x86_64 安卓模拟器 | 12.29 MiB |

[GitHub 发行页](https://github.com/younai666/luna/releases/tag/v1.0.12) · [SHA-256](https://github.com/younai666/luna/releases/download/v1.0.12/SHA256SUMS.txt) · `1.0.12+4022`

**从公开版升级**：先到「我 → 备份与恢复 → 本地加密备份」保存一份 `.luna` 文件，再直接覆盖安装。不要卸载旧版，也不要用旧版打开升级后的数据库。Luna Preview 单独安装，数据不会自动迁移。

## 这一版，试试这三件小事

- **打字打到一半，换成语音。** 私聊、群聊都能按住说话。左滑试听，上滑取消。切回键盘，草稿还在。
- **聊到一半，打个电话。** 在私聊点「＋ → 语音通话」。刚才聊的事不用从头再讲。你可以先开口，也可以等对方先说。
- **挂了电话，回到文字。** 转写留在原来的私聊里。至于那句「下次一定」，得看你们到底约没约好。

[完整更新说明：语音、通话、长期记忆与升级](docs/releases/v1.0.12.md)

## 界面一览

<p align="center">
  <a href="docs/images/alpha018/hero-1-dm-oled.webp"><img width="31%" src="docs/images/alpha018/hero-1-dm-oled.webp" alt="深色私聊"></a>
  <a href="docs/images/alpha018/hero-2-group-ivory.webp"><img width="31%" src="docs/images/alpha018/hero-2-group-ivory.webp" alt="浅色群聊"></a>
  <a href="docs/images/alpha018/hero-3-image-amber.webp"><img width="31%" src="docs/images/alpha018/hero-3-image-amber.webp" alt="聊天内生图"></a>
</p>

界面示例来自 Alpha 0.1.8。点图可查看原图。

<details>
<summary>更多截图 · 群成员、记忆、表情与设置</summary>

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
