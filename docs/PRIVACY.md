# Data and privacy

## On this device

- Luna stores conversations and attachments in its Android app-private storage. The conversation snapshot includes titles, message text, reply links, reactions, device-local message dates, and attachment references. Recovery files may hold copies of the snapshot. Unsent composer text, quote IDs, and copies of selected draft photos are saved in app-private storage so they can be restored. A separate SQLite database holds role-specific impressions, observation history, conversation checkpoints, and a searchable copy of indexed text. Character cards and custom wallpapers also live in app-private storage.
- Model settings such as endpoints and model IDs are also stored locally. API keys are encrypted at rest with Android Keystore. Conversation, memory, configuration, and media files rely on Android app-private storage for access control.
- Delete a conversation to remove it and its app-owned attachments. Use the character's memory controls to remove facts or clear the card's memory separately. Clearing cached photos affects temporary copies. Removing an attachment inside Luna leaves the original photo you selected from your device library intact. These controls delete app data logically; device-level recovery and data already sent to other services are subject to their own retention rules.
- Android automatic app backup is disabled in the manifest. Manual `.luna` backups include databases, configuration and media, including Moments drafts and their selected photos, but exclude API key bindings. The password-encrypted file is written to the location you choose. Restoring replaces local data after confirmation and restart; reconnect providers and re-enable proactive messages if needed. Treat any manual copies of app data, emulator snapshots, and diagnostics as sensitive.

## Voice and calls / 语音与通话

语音为可选功能。发送语音或通话时，录音会交给你配置的服务识别；实时通话在未静音时持续发送麦克风音频，可能包括环境声。合成会发送待朗读的文字，实时通话还会发送相关角色资料、历史和记忆。通话可在后台继续，离开页面不等于挂断。悬浮窗另行授权。试听、识别、合成、开场和通话都可能计费。

- Voice clips are WAV files in app-private chat media. Their text and call transcripts are part of chat history and may inform memory. Luna does not save a continuous call recording. Expanding a clip's text reuses the transcript. Manual backups can contain clips and transcripts, not the encrypted voice configuration or its key. On another device configure the voice service again.
- Recording uses the microphone. An ongoing Android notification lets you return to or end a background call. Leaving the screen does not hang up. Optional display-over-other-apps access shows an avatar and timer outside Luna; denying it does not prevent calls. Nearby people may see the avatar or hear playback.

## Sent from this device

| Feature | What Luna sends and where |
| --- | --- |
| Chat, vision, and status | Recent conversation content, relevant character settings and memory, and selected images when needed go to the configured text provider. The current reply request also includes device-local time and its UTC offset. Quoted messages contribute text or an image count. Background requests can plan typing rhythm or summarize context. |
| Voice messages and previews | To send a clip, the configured recognition service receives your recording. Synthesis sends the text, voice and relevant model parameters. Testing recognition uses the generated preview. |
| Standard calls | The voice service receives spoken segments for transcription and reply text for synthesis. The text model receives the transcript with relevant character, history and memory context. A generated greeting may incur a request before you speak. |
| Real-time calls | The selected real-time service receives microphone audio while unmuted, including possible background sound, plus instructions with role, recent conversation, relevant memory and local time. Providers may charge for calls, previews, recognition and synthesis. |
| Moments | Posts, photos, comments, likes and visibility are stored locally. Explicitly inviting a role sends its character settings and either the post text for a comment, or public-scene context and recent posts by that role for a new post, to the configured text provider. The invitation does not attach the post image. A private chat can also send up to two relevant post excerpts from the last three days to the text provider: that role’s own posts or your posts the role has commented on. This recall excludes muted roles, draft content, photos and comment bodies. |
| Character memory | Background observation and consolidation send selected dialogue evidence, message dates, and relevant observations to the configured text provider. Chat search and ranking run locally. A private memory summary can enter a group prompt only with an active grant for that group. Revoking permission affects future requests, not data already sent. |
| Image and GIF generation | A generation prompt and any reference image used by the request go to the configured image provider. A provider may return a link, which Luna requests to retrieve the media. |
| Backup DNS | Luna uses recognized Fake-IP answers from system DNS while an Android VPN is active. If system DNS cannot resolve a public provider hostname, or returns only recognized Fake-IP addresses without an active Android VPN, Luna can send the hostname to Cloudflare over HTTPS to look up its public IP addresses. |
| Web search and weather | A query may be derived automatically from the chat or suggested by the model. Luna sends the query to public search services, which can include Bilibili, Yahoo! JAPAN, DuckDuckGo, Google News, 360 Search, Bing, or Wikipedia. X and Douyin lookups use publicly indexed posts and videos. Weather requests may go to Open-Meteo. Retrieved snippets may be sent to the configured text provider when composing the reply. |

Providers receive the information needed to process their requests, including the network metadata they receive from any connection. Authentication keys are sent to their configured provider when required. Provider policies govern data retention and account activity on those services. Use an endpoint you trust and review its policy before submitting sensitive material.

User-configured text and image providers support HTTP and HTTPS, including LAN and VPN addresses. Requests to HTTP endpoints travel unencrypted. Providers that do not require an API key can be used without one. Review the endpoint and model separately for text and images before enabling live requests.
