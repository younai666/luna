# Data and privacy

## On this device

- Luna stores conversations and attachments in its Android app-private storage. The conversation snapshot includes titles, message text, reply links, reactions, device-local message dates, and attachment references. Recovery files may hold copies of the snapshot. Unsent composer text, quote IDs, and copies of selected draft photos are saved in app-private storage so they can be restored. A separate SQLite database holds role-specific impressions, observation history, conversation checkpoints, and a searchable copy of indexed text. Character cards and custom wallpapers also live in app-private storage.
- Model settings such as endpoints and model IDs are also stored locally. API keys are encrypted at rest with Android Keystore. Conversation, memory, configuration, and media files rely on Android app-private storage for access control.
- Delete a conversation to remove it and its app-owned attachments. Use the character's memory controls to remove facts or clear the card's memory separately. Clearing cached photos affects temporary copies. Removing an attachment inside Luna leaves the original photo you selected from your device library intact. These controls delete app data logically; device-level recovery and data already sent to other services are subject to their own retention rules.
- Android automatic app backup is disabled in the manifest. Manual `.luna` backups include databases, configuration and media, including Moments, but exclude API key bindings. The password-encrypted file is written to the location you choose. Restoring replaces local data after confirmation and restart; reconnect providers and re-enable proactive messages if needed. Treat any manual copies of app data, emulator snapshots, and diagnostics as sensitive.

## Sent from this device

| Feature | What Luna sends and where |
| --- | --- |
| Chat, vision, and status | Recent conversation content, relevant character settings and memory, and selected images when needed go to the configured text provider. The current reply request also includes device-local time and its UTC offset. Quoted messages contribute text or an image count. Background requests can plan typing rhythm or summarize context. |
| Moments | Posts, photos, comments, likes and visibility are stored locally. Explicitly inviting a role sends its character settings and either the post text for a comment, or public-scene context and recent posts by that role for a new post, to the configured text provider. The invitation does not attach the post image. |
| Character memory | Background observation and consolidation send selected dialogue evidence, message dates, and relevant observations to the configured text provider. Chat search and ranking run locally. A private memory summary can enter a group prompt only with an active grant for that group. Revoking permission affects future requests, not data already sent. |
| Image and GIF generation | A generation prompt and any reference image used by the request go to the configured image provider. A provider may return a link, which Luna requests to retrieve the media. |
| Backup DNS | Luna uses recognized Fake-IP answers from system DNS while an Android VPN is active. If system DNS cannot resolve a public provider hostname, or returns only recognized Fake-IP addresses without an active Android VPN, Luna can send the hostname to Cloudflare over HTTPS to look up its public IP addresses. |
| Web search and weather | A query may be derived automatically from the chat or suggested by the model. Luna sends the query to public search services, which can include Bilibili, Yahoo! JAPAN, DuckDuckGo, Google News, 360 Search, Bing, or Wikipedia. X and Douyin lookups use publicly indexed posts and videos. Weather requests may go to Open-Meteo. Retrieved snippets may be sent to the configured text provider when composing the reply. |

Providers receive the information needed to process their requests, including the network metadata they receive from any connection. Authentication keys are sent to their configured provider when required. Provider policies govern data retention and account activity on those services. Use an endpoint you trust and review its policy before submitting sensitive material.

User-configured text and image providers support HTTP and HTTPS, including LAN and VPN addresses. Requests to HTTP endpoints travel unencrypted. Providers that do not require an API key can be used without one. Review the endpoint and model separately for text and images before enabling live requests.
