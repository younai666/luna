# Data and privacy

## On this device

- Luna stores conversations and attachments in its Android app-private storage. The conversation snapshot includes titles, message text, reply links, reactions, device-local message dates, and attachment references. Recovery files may hold copies of the snapshot. A separate SQLite database holds role-specific impressions, observation history, conversation checkpoints, and a searchable copy of indexed text. Character cards and custom wallpapers also live in app-private storage.
- Model settings such as endpoints and model IDs are also stored locally. API keys are encrypted at rest with Android Keystore. Conversation, memory, configuration, and media files rely on Android app-private storage for access control.
- Delete a conversation to remove it and its app-owned attachments. Use the character's memory controls to remove facts or clear the card's memory separately. Clearing cached photos affects temporary copies. Removing an attachment inside Luna leaves the original photo you selected from your device library intact. These controls delete app data logically; device-level recovery and data already sent to other services are subject to their own retention rules.
- Android app backup is disabled in the manifest. Treat any manual copies of app data, emulator snapshots, and diagnostics as sensitive.

## Sent from this device

| Feature | What Luna sends and where |
| --- | --- |
| Chat, vision, and status | Recent conversation content, relevant character settings and memory, and selected images when needed go to the configured text provider. The current reply request also includes device-local time and its UTC offset. Quoted messages contribute text or an image count. Background requests can plan typing rhythm or summarize context. |
| Character memory | Background observation and consolidation send selected dialogue evidence, message dates, and relevant observations to the configured text provider. Chat search and ranking run locally. |
| Image and GIF generation | A generation prompt and any reference image used by the request go to the configured image provider. A provider may return a link, which Luna requests to retrieve the media. |
| Backup DNS | If system DNS cannot resolve a public hostname for a provider request or returns only recognized VPN Fake-IP addresses, Luna can send that hostname to Cloudflare over HTTPS to look up its public IP addresses. |
| Web search and weather | A query may be derived automatically from the chat or suggested by the model. Luna sends the query to search services, which can include Yahoo! JAPAN, DuckDuckGo, Google News, 360 Search, Bing, or Wikipedia. Weather requests may go to Open-Meteo. Retrieved snippets may be sent to the configured text provider when composing the reply. |

Providers receive the information needed to process their requests, including the network metadata they receive from any connection. Authentication keys are sent to their configured provider when required. Provider policies govern data retention and account activity on those services. Use an endpoint you trust and review its policy before submitting sensitive material.

The app uses HTTPS for external model endpoints. Local HTTP model endpoints are supported on the device loopback interface. Review the endpoint and model separately for text and images before enabling live requests.
