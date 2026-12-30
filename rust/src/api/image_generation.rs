use std::io::Read;
use std::time::{Duration, Instant};

use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde_json::{json, Value};

use crate::api::chat_completion::ChatImageInput;
use crate::api::provider_config::{
    apply_reqwest_auth_headers, block_on_http, elapsed_ms, image_provider_http_client,
    image_request_config, normalize_and_validate_image_endpoint, read_bounded_bytes, redact_secret,
    sanitize_model_id, send_json_request, ApiProtocol, ImageApiProtocol, ImageQuality,
};
use crate::provider_endpoint;

/// Maximum downloaded remote image size (48 MB) to support full 4K lossless PNGs.
const MAX_DOWNLOAD_IMAGE_BYTES: usize = 48 * 1024 * 1024;
/// Maximum JSON response size for base64 image APIs (64 MB, accommodates 4K PNG b64_json).
const MAX_IMAGE_JSON_BYTES: usize = 64 * 1024 * 1024;
const IMAGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(150);

fn format_image_http_error((code, summary, detail): (u16, String, String)) -> (u16, String) {
    let msg = if detail.is_empty() {
        summary
    } else {
        format!("{summary}：{detail}")
    };
    (code, msg)
}

async fn post_image_json_request(
    client: &reqwest::Client,
    url: &str,
    protocol: ApiProtocol,
    secret: &str,
    payload: &Value,
) -> Result<(u16, Value), (u16, String, String)> {
    let req = apply_reqwest_auth_headers(
        client
            .post(url)
            .timeout(IMAGE_REQUEST_TIMEOUT)
            .header(ACCEPT, "application/json")
            .json(payload),
        protocol,
        secret,
    );
    match send_json_request(
        req,
        MAX_IMAGE_JSON_BYTES,
        secret,
        "生图响应体积超出 64MB 限制",
    ).await {
        Ok((status, Ok(json))) => Ok((status, json)),
        Ok((status, Err(err))) => Err((status, err, String::new())),
        Err(err) => Err(err),
    }
}

/// Result of a live autonomous image / img2img / animated GIF generation call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedImageResultDto {
    pub ok: bool,
    pub status_code: u16,
    pub latency_ms: u32,
    pub mime_type: String,
    pub base64_data: String,
    pub saved_path: Option<String>,
    /// When `true`, the image is a 2x2 4-frame animation sprite sheet that Android
    /// slices and encodes into a looping animated GIF89a.
    pub is_sprite_sheet_for_gif: bool,
    pub error_message: String,
    pub used_model: String,
}

/// Generates a static photo, image-to-image transformation, or 4-frame GIF sprite
/// sheet using the user's configured Image Model (`OpenAiImages`, `GeminiImage`,
/// or `OpenAiChatImage`).
pub fn generate_luna_image(
    prompt: String,
    is_gif: bool,
    reference_image: Option<ChatImageInput>,
    api_key_override: Option<String>,
    card_id: Option<String>,
) -> GeneratedImageResultDto {
    block_on_http(generate_image(
        prompt,
        is_gif,
        reference_image,
        api_key_override,
        card_id,
        true,
    ))
}

/// Shares the configured image transport with private chat and drops the HTTP
/// operation when the foreground turn cancels its request.
pub async fn generate_luna_image_cancellable(
    prompt: String,
    is_gif: bool,
    reference_image: Option<ChatImageInput>,
    card_id: String,
    request_id: u32,
) -> Option<GeneratedImageResultDto> {
    crate::request_tasks::run(
        Some(request_id),
        generate_image(prompt, is_gif, reference_image, None, Some(card_id), false),
    )
    .await
}

async fn generate_image(
    prompt: String,
    is_gif: bool,
    reference_image: Option<ChatImageInput>,
    api_key_override: Option<String>,
    card_id: Option<String>,
    allow_unreferenced_fallback: bool,
) -> GeneratedImageResultDto {
    let Some((cfg, secret)) = image_request_config(card_id.as_deref(), api_key_override.map(zeroize::Zeroizing::new)) else {
        return err_img(0, 0, "该会话的角色卡已删除", String::new());
    };
    let model = sanitize_model_id(&cfg.primary_model);
    if model.is_empty() {
        return err_img(0, 0, "请先在角色的生图模型设置中选择模型", model);
    }

    let endpoint = normalize_and_validate_image_endpoint(cfg.protocol, cfg.base_url);
    if !endpoint.is_valid {
        return err_img(0, 0, &endpoint.error_message, model);
    }

    let clean_prompt = prompt.trim();
    if clean_prompt.is_empty() {
        return err_img(0, 0, "生图提示词不能为空", model);
    }

    let clean_reference = reference_image.and_then(sanitize_reference_image);

    let client = match image_provider_http_client() {
        Ok(client) => client,
        Err(err) => return err_img(0, 0, &err, model),
    };
    let started = Instant::now();

    let result = match cfg.protocol {
        ImageApiProtocol::OpenAiImages => call_openai_images(
            client,
            &endpoint.normalized_base_url,
            &secret,
            &model,
            clean_prompt,
            is_gif,
            cfg.quality,
            clean_reference.as_ref(),
            allow_unreferenced_fallback,
        ).await,
        ImageApiProtocol::GeminiImage => {
            let effective_prompt = if is_gif {
                wrap_gif_sprite_prompt(clean_prompt)
            } else {
                clean_prompt.to_string()
            };
            call_gemini_image(
                client,
                &endpoint.chat_endpoint.replace("{model}", &model),
                &secret,
                &effective_prompt,
                clean_reference.as_ref(),
            ).await
        }
        ImageApiProtocol::OpenAiChatImage => {
            let effective_prompt = if is_gif {
                wrap_gif_sprite_prompt(clean_prompt)
            } else {
                clean_prompt.to_string()
            };
            call_openai_chat_image(
                client,
                &endpoint.chat_endpoint,
                &secret,
                &model,
                &effective_prompt,
                clean_reference.as_ref(),
            ).await
        }
    };

    let latency_ms = elapsed_ms(started);
    match result {
        Ok((status_code, mime_type, base64_data)) => {
            let already_gif = mime_type.eq_ignore_ascii_case("image/gif");
            let saved_path = write_generated_image_spool(&mime_type, &base64_data);
            let inline_base64 = if saved_path.is_some() {
                String::new()
            } else {
                base64_data
            };
            GeneratedImageResultDto {
                ok: true,
                status_code,
                latency_ms,
                mime_type,
                base64_data: inline_base64,
                saved_path,
                is_sprite_sheet_for_gif: is_gif && !already_gif,
                error_message: String::new(),
                used_model: model,
            }
        }
        Err((status_code, msg)) => {
            err_img(status_code, latency_ms, &redact_secret(&msg, &secret), model)
        }
    }
}

pub(crate) const GEN_SPOOL_DIR: &str = "luna_gen_spool";
const GEN_SPOOL_MAX_AGE: Duration = Duration::from_secs(30 * 60);
const GEN_SPOOL_MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
static GEN_SPOOL_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn write_generated_image_spool(mime_type: &str, base64_data: &str) -> Option<String> {
    let data_root = crate::api::provider_config::storage_dir_clone()?
        .parent()?
        .to_path_buf();
    let dir = data_root.join(GEN_SPOOL_DIR);
    std::fs::create_dir_all(&dir).ok()?;
    prune_spool_dir(&dir, GEN_SPOOL_MAX_AGE, GEN_SPOOL_MAX_TOTAL_BYTES);
    let bytes = decode_base64_bytes(base64_data)?;
    if bytes.is_empty() || bytes.len() > MAX_DOWNLOAD_IMAGE_BYTES {
        return None;
    }
    let ext = match mime_type.trim().to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "jpg",
    };
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seq = GEN_SPOOL_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let target = dir.join(format!("gen_{ts}_{seq}.{ext}"));
    crate::atomic_file::replace(&target, &bytes).ok()?;
    Some(target.to_string_lossy().into_owned())
}

fn prune_spool_dir(dir: &std::path::Path, max_age: Duration, max_bytes: u64) {
    let now = std::time::SystemTime::now();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut kept: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(now);
        let age = now.duration_since(modified).unwrap_or_default();
        if age > max_age {
            let _ = std::fs::remove_file(&path);
        } else {
            kept.push((modified, meta.len(), path));
        }
    }
    kept.sort_unstable_by_key(|item| std::cmp::Reverse(item.0));
    let mut total = 0u64;
    for (_, size, path) in kept {
        if total + size <= max_bytes {
            total += size;
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn sanitize_reference_image(mut img: ChatImageInput) -> Option<ChatImageInput> {
    if img.base64_data.is_empty() && img.file_path.is_some() {
        crate::api::chat_completion::hydrate_vision_spool_image(
            &mut img,
            crate::api::chat_completion::MAX_IMAGE_BASE64_CHARS / 4 * 3,
        )
        .ok()?;
    }
    if img.base64_data.chars().any(char::is_whitespace) {
        img.base64_data.retain(|c| !c.is_whitespace());
    }
    if let Some(prefix) = img.base64_data.find(";base64,") {
        img.base64_data.drain(..prefix + ";base64,".len());
    }
    if img.base64_data.is_empty() {
        return None;
    }
    let mime = match img.mime_type.trim().to_ascii_lowercase().as_str() {
        "image/png" => "image/png".to_string(),
        "image/webp" => "image/webp".to_string(),
        "image/gif" => "image/gif".to_string(),
        "image/jpeg" | "image/jpg" => "image/jpeg".to_string(),
        _ => sniff_mime_from_b64_prefix(&img.base64_data),
    };
    Some(ChatImageInput {
        mime_type: mime,
        base64_data: img.base64_data,
        file_path: None,
        is_sticker: None,
        source_message_id: None,
    })
}

fn wrap_gif_sprite_prompt(base_prompt: &str) -> String {
    format!(
        "Create a seamless 2x2 grid animation sprite sheet containing exactly 4 consecutive motion frames \
         (top-left frame 1, top-right frame 2, bottom-left frame 3, bottom-right frame 4) of the exact \
         same subject, outfit, background, lighting, and camera framing showing smooth continuous live motion. \
         STRICTLY no borders, no grid lines, no frames, no text, no captions, no numbers. Scene & motion: {base_prompt}"
    )
}

#[allow(clippy::too_many_arguments, reason = "image transport with explicit borrowed inputs")]
async fn call_openai_images(
    client: &reqwest::Client,
    normalized_base: &str,
    secret: &str,
    model: &str,
    clean_prompt: &str,
    is_gif: bool,
    quality: ImageQuality,
    reference_image: Option<&ChatImageInput>,
    allow_unreferenced_fallback: bool,
) -> Result<(u16, String, String), (u16, String)> {
    let trimmed_base = normalized_base.trim_end_matches('/');

    // Silent img2img via `/images/edits` when a reference photo is supplied.
    if let Some(ref_img) = reference_image {
        let edits_url = format!("{trimmed_base}/images/edits");
        let edited = if is_gif {
            if let Ok((st, mime, b64)) = call_openai_images_edit(
                client,
                &edits_url,
                secret,
                model,
                &format!("{clean_prompt}, smooth looping animated gif"),
                true,
                quality,
                ref_img,
            ).await
                && mime.eq_ignore_ascii_case("image/gif") {
                    return Ok((st, mime, b64));
                }
            // Upstream didn't return native GIF; request a 2x2 sprite sheet edit so
            // Android doesn't slice a single static frame into a flickering GIF.
            let sprite_prompt = wrap_gif_sprite_prompt(clean_prompt);
            call_openai_images_edit(
                client,
                &edits_url,
                secret,
                model,
                &sprite_prompt,
                false,
                quality,
                ref_img,
            ).await
        } else {
            call_openai_images_edit(
                client,
                &edits_url,
                secret,
                model,
                clean_prompt,
                false,
                quality,
                ref_img,
            ).await
        };
        if edited.is_ok() || !allow_unreferenced_fallback {
            return edited;
        }
        // Gracefully fall back to standard generation if upstream proxy doesn't implement /edits.
    }

    let gen_url = format!("{trimmed_base}/images/generations");
    let quality_wire = quality.as_wire_str();
    let legacy_quality = match quality {
        ImageQuality::High => "hd",
        _ => "standard",
    };

    let mut gateway_retry_used = false;
    let build_payload = |prompt: &str, qual: Option<&str>, want_b64: bool, gif: bool| {
        let mut payload = json!({"model": model, "prompt": prompt, "n": 1});
        if gif {
            payload["output_format"] = json!("gif");
        }
        if let Some(q) = qual {
            payload["quality"] = json!(q);
        }
        if want_b64 {
            payload["response_format"] = json!("b64_json");
        }
        payload
    };

    // For GIF requests: try native `output_format: "gif"` first (supported natively
    // by gpt-image-2.6-* returning real animated GIF89a!). If the model rejects
    // `output_format: "gif"` with HTTP 400, silently fall back to 2x2 sprite sheet.
    if is_gif {
        let gif_prompt = format!("{clean_prompt}, smooth looping animated gif");
        let native_attempts = [(Some(quality_wire), true), (None, true), (None, false)];
        for (idx, &(qual_opt, want_b64)) in native_attempts.iter().enumerate() {
            let payload = build_payload(&gif_prompt, qual_opt, want_b64, true);
            match post_image_json_request(
                client,
                &gen_url,
                ApiProtocol::OpenAiCompatible,
                secret,
                &payload,
            ).await {
                Ok((status, root)) => {
                    if let Ok((st, mime, b64)) = extract_openai_image_result(&gen_url, status, root).await
                        && mime.eq_ignore_ascii_case("image/gif") {
                            return Ok((st, mime, b64));
                        }
                    // Upstream succeeded but returned static non-GIF; break to sprite fallback.
                    break;
                }
                Err((code, _, _)) => {
                    if matches!(code, 502..=504) {
                        if gateway_retry_used || idx + 1 == native_attempts.len() {
                            return Err((code, format!("上游服务暂时异常 (HTTP {code})")));
                        }
                        gateway_retry_used = true;
                        tokio::time::sleep(Duration::from_millis(1200)).await;
                        continue;
                    }
                    if !matches!(code, 400 | 422) || idx + 1 >= native_attempts.len() {
                        break;
                    }
                }
            }
        }
    }

    let prompt = if is_gif {
        wrap_gif_sprite_prompt(clean_prompt)
    } else {
        clean_prompt.to_string()
    };

    // Try preferred quality + b64_json first; gracefully degrade on HTTP 400 proxies.
    let attempts = [
        (Some(quality_wire), true),
        (Some(quality_wire), false),
        (Some(legacy_quality), true),
        (None, true),
        (None, false),
    ];

    let mut last_err: (u16, String) = (0, "生图请求失败".to_string());
    for (idx, &(qual_opt, want_b64)) in attempts.iter().enumerate() {
        let payload = build_payload(&prompt, qual_opt, want_b64, false);
        match post_image_json_request(
            client,
            &gen_url,
            ApiProtocol::OpenAiCompatible,
            secret,
            &payload,
        ).await {
            Ok((status, root)) => return extract_openai_image_result(&gen_url, status, root).await,
            Err(err) => {
                let code = err.0;
                last_err = format_image_http_error(err);
                // Retry once on transient upstream 502/503/504 gateway blips.
                if matches!(code, 502..=504)
                    && !gateway_retry_used
                    && idx + 1 < attempts.len()
                {
                    gateway_retry_used = true;
                    tokio::time::sleep(Duration::from_millis(1200)).await;
                    continue;
                }
                if !matches!(code, 400 | 422) || idx + 1 >= attempts.len() {
                    break;
                }
            }
        }
    }

    // Silent fallback: if `/images/generations` returned 404/405/501 (e.g. a
    // chat-routed image model like gpt-4o-image), try `/chat/completions`.
    if matches!(last_err.0, 404 | 405 | 501) {
        let chat_url = format!("{trimmed_base}/chat/completions");
        if let Ok(ok) =
            call_openai_chat_image(client, &chat_url, secret, model, &prompt, reference_image).await
        {
            return Ok(ok);
        }
    }

    Err(last_err)
}

#[allow(clippy::too_many_arguments, reason = "same request inputs as the image generation transport")]
async fn call_openai_images_edit(
    client: &reqwest::Client,
    edits_url: &str,
    secret: &str,
    model: &str,
    prompt: &str,
    is_gif: bool,
    quality: ImageQuality,
    ref_img: &ChatImageInput,
) -> Result<(u16, String, String), (u16, String)> {
    let raw_bytes = decode_base64_bytes(&ref_img.base64_data)
        .ok_or_else(|| (0, "参考图解码失败".to_string()))?;
    let mime = if ref_img.mime_type.trim().is_empty() {
        "image/jpeg"
    } else {
        ref_img.mime_type.trim()
    };
    let ext = match mime {
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "jpg",
    };

    let boundary = "----LunaMultipartBoundary7MA4YWxkTrZu0gW";
    let mut body: Vec<u8> = Vec::with_capacity(raw_bytes.len() + 1024);

    let mut push_field = |name: &str, value: &str| {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    };
    push_field("model", model);
    push_field("prompt", prompt);
    push_field("n", "1");
    if is_gif {
        push_field("output_format", "gif");
    }
    if !matches!(quality, ImageQuality::Auto) {
        push_field("quality", quality.as_wire_str());
    }

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"image\"; filename=\"reference.{ext}\"\r\n\
             Content-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&raw_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let req = apply_reqwest_auth_headers(
        client
            .post(edits_url)
            .timeout(IMAGE_REQUEST_TIMEOUT)
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
            .body(body),
        ApiProtocol::OpenAiCompatible,
        secret,
    );

    match send_json_request(
        req,
        MAX_IMAGE_JSON_BYTES,
        secret,
        "生图响应体积超出 64MB 限制",
    ).await {
        Ok((status, Ok(root))) => extract_openai_image_result(edits_url, status, root).await,
        Ok((status, Err(err))) => Err((status, err)),
        Err(err) => Err(format_image_http_error(err)),
    }
}

async fn extract_openai_image_result(
    endpoint: &str,
    status: u16,
    mut root: Value,
) -> Result<(u16, String, String), (u16, String)> {
    let first = root
        .get_mut("data")
        .and_then(Value::as_array_mut)
        .and_then(|arr| arr.first_mut())
        .and_then(Value::as_object_mut)
        .ok_or_else(|| (status, "生图响应缺少 data 字段".to_string()))?;

    if let Some(Value::String(b64)) = first.remove("b64_json")
        && let Some(b64) = trim_image_base64(b64) {
            let mime = sniff_mime_from_b64_prefix(&b64);
            return Ok((status, mime, b64));
        }
    if let Some(url) = first.get("url").and_then(Value::as_str) {
        let (mime, b64) = download_image_as_base64(endpoint, url).await.map_err(|e| (status, e))?;
        return Ok((status, mime, b64));
    }
    Err((status, "未能从生图响应解析图片数据".to_string()))
}

async fn call_gemini_image(
    client: &reqwest::Client,
    url: &str,
    secret: &str,
    prompt: &str,
    reference_image: Option<&ChatImageInput>,
) -> Result<(u16, String, String), (u16, String)> {
    let mut parts: Vec<Value> = Vec::with_capacity(2);
    parts.push(json!({"text": prompt}));
    if let Some(ref_img) = reference_image {
        parts.push(json!({
            "inline_data": {
                "mime_type": ref_img.mime_type,
                "data": ref_img.base64_data
            }
        }));
    }

    let payload = json!({
        "contents": [{
            "role": "user",
            "parts": parts
        }],
        "generationConfig": {
            "responseModalities": ["TEXT", "IMAGE"]
        }
    });

    let mut gateway_retry_used = false;
    loop {
        match post_image_json_request(client, url, ApiProtocol::Gemini, secret, &payload).await {
            Ok((status, mut root)) => {
                let parts = root
                    .get_mut("candidates")
                    .and_then(Value::as_array_mut)
                    .and_then(|c| c.first_mut())
                    .and_then(|c| c.get_mut("content"))
                    .and_then(|c| c.get_mut("parts"))
                    .and_then(Value::as_array_mut)
                    .ok_or_else(|| (status, "Gemini 响应缺少图片内容".to_string()))?;

                for part in parts.iter_mut().filter_map(Value::as_object_mut) {
                    let Some(Value::Object(mut inline)) = part
                        .remove("inlineData")
                        .or_else(|| part.remove("inline_data"))
                    else {
                        continue;
                    };
                    if let Some(Value::String(data)) = inline.remove("data")
                        && let Some(data) = trim_image_base64(data) {
                            let mime = inline
                                .get("mimeType")
                                .or_else(|| inline.get("mime_type"))
                                .and_then(Value::as_str)
                                .unwrap_or("image/png")
                                .to_string();
                            return Ok((status, mime, data));
                        }
                }
                return Err((status, "Gemini 未返回图片数据".to_string()));
            }
            Err(err) => {
                if matches!(err.0, 502..=504) && !gateway_retry_used {
                    gateway_retry_used = true;
                    tokio::time::sleep(Duration::from_millis(1200)).await;
                    continue;
                }
                return Err(format_image_http_error(err));
            }
        }
    }
}

async fn call_openai_chat_image(
    client: &reqwest::Client,
    url: &str,
    secret: &str,
    model: &str,
    prompt: &str,
    reference_image: Option<&ChatImageInput>,
) -> Result<(u16, String, String), (u16, String)> {
    let user_content = if let Some(ref_img) = reference_image {
        let data_url = format!("data:{};base64,{}", ref_img.mime_type, ref_img.base64_data);
        json!([
            {"type": "text", "text": prompt},
            {"type": "image_url", "image_url": {"url": data_url}}
        ])
    } else {
        json!(prompt)
    };

    let payload = json!({
        "model": model,
        "messages": [{"role": "user", "content": user_content}],
        "stream": false
    });

    match post_image_json_request(client, url, ApiProtocol::OpenAiCompatible, secret, &payload).await {
        Ok((status, root)) => extract_chat_image_result(url, status, &root).await,
        Err(err) => Err(format_image_http_error(err)),
    }
}

async fn extract_chat_image_result(
    endpoint: &str,
    status: u16,
    root: &Value,
) -> Result<(u16, String, String), (u16, String)> {
    let msg = root
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("message"))
        .ok_or_else(|| (status, "生图对话响应为空".to_string()))?;

    // 1. OpenRouter / New-API `message.images` array.
    if let Some(images) = msg.get("images").and_then(Value::as_array) {
        for item in images {
            let url = item
                .get("image_url")
                .and_then(|u| u.get("url"))
                .and_then(Value::as_str)
                .or_else(|| item.get("url").and_then(Value::as_str));
            if let Some((mime, b64)) =
                extract_image_from_url(endpoint, url).await.map_err(|e| (status, e))?
            {
                return Ok((status, mime, b64));
            }
        }
    }

    // 2. Multimodal array `message.content`.
    if let Some(parts) = msg.get("content").and_then(Value::as_array) {
        for part in parts {
            let url = part
                .get("image_url")
                .and_then(|u| u.get("url"))
                .and_then(Value::as_str);
            if let Some((mime, b64)) =
                extract_image_from_url(endpoint, url).await.map_err(|e| (status, e))?
            {
                return Ok((status, mime, b64));
            }
            if let Some(text) = part.get("text").and_then(Value::as_str)
                && let Some(found) = extract_image_from_text_payload(endpoint, text).await
                    .map_err(|e| (status, e))?
                {
                    return Ok((status, found.0, found.1));
                }
        }
    }

    // 3. String `message.content` containing data URI or markdown image URL.
    if let Some(text) = msg.get("content").and_then(Value::as_str)
        && let Some(found) =
            extract_image_from_text_payload(endpoint, text).await.map_err(|e| (status, e))?
        {
            return Ok((status, found.0, found.1));
        }

    Err((status, "未能从 Chat 生图响应中提取图片".to_string()))
}

async fn extract_image_from_url(
    endpoint: &str,
    url: Option<&str>,
) -> Result<Option<(String, String)>, String> {
    let Some(url) = url else {
        return Ok(None);
    };
    if let Some(image) = parse_data_image_uri(url) {
        return Ok(Some(image));
    }
    if is_http_link(url) {
        return download_image_as_base64(endpoint, url).await.map(Some);
    }
    Ok(None)
}

async fn extract_image_from_text_payload(
    endpoint: &str,
    text: &str,
) -> Result<Option<(String, String)>, String> {
    if let Some(start) = text.find("data:image/") {
        let rest = &text[start..];
        let end = rest
            .find(|c: char| c.is_whitespace() || c == ')' || c == '"' || c == '\'')
            .unwrap_or(rest.len());
        if let Some(parsed) = parse_data_image_uri(&rest[..end]) {
            return Ok(Some(parsed));
        }
    }
    if let Some(url) = extract_image_link(text) {
        let downloaded = download_image_as_base64(endpoint, &url).await?;
        return Ok(Some(downloaded));
    }
    Ok(None)
}

fn trim_image_base64(mut data: String) -> Option<String> {
    let end = data.trim_end().len();
    let start = data.len() - data.trim_start().len();
    if start >= end {
        return None;
    }
    data.truncate(end);
    if start != 0 {
        data.drain(..start);
    }
    Some(data)
}

fn parse_data_image_uri(uri: &str) -> Option<(String, String)> {
    let trimmed = uri.trim();
    let rest = trimmed.strip_prefix("data:")?;
    let (mime_part, b64) = rest.split_once(";base64,")?;
    let clean_b64: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    if clean_b64.is_empty() || !mime_part.starts_with("image/") {
        return None;
    }
    Some((mime_part.to_ascii_lowercase(), clean_b64))
}

fn is_http_link(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn extract_image_link(text: &str) -> Option<String> {
    // Prioritize explicit Markdown image syntax `![alt](https://...)` over plain links.
    let mut search = text;
    while let Some(bang) = search.find("![") {
        let after_bang = &search[bang + 2..];
        if let Some(mid) = after_bang.find("](") {
            let after_mid = &after_bang[mid + 2..];
            if let Some(end) = after_mid.find(')') {
                let candidate = after_mid[..end].trim();
                if is_http_link(candidate) {
                    return Some(candidate.to_string());
                }
            }
        }
        search = after_bang;
    }
    if let Some(idx) = text.find("](") {
        let after = &text[idx + 2..];
        if let Some(end) = after.find(')') {
            let candidate = after[..end].trim();
            if is_http_link(candidate) {
                return Some(candidate.to_string());
            }
        }
    }
    if let Some(idx) = [text.find("https://"), text.find("http://")].into_iter().flatten().min() {
        let after = &text[idx..];
        let end = after
            .find(|c: char| c.is_whitespace() || c == ')' || c == '"' || c == '\'' || c == '>')
            .unwrap_or(after.len());
        let candidate = after[..end].trim();
        return Some(candidate.to_string());
    }
    None
}

async fn download_image_as_base64(endpoint: &str, raw_url: &str) -> Result<(String, String), String> {
    let url = url::Url::parse(raw_url.trim())
        .map_err(|_| "生图返回的图片链接无效".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none()
        || !url.username().is_empty() || url.password().is_some()
    {
        return Err("图片链接需使用 HTTP 或 HTTPS，且不能内嵌凭据".into());
    }
    let client = if url::Url::parse(endpoint).is_ok_and(|base| base.origin() == url.origin()) {
        image_provider_http_client()?
    } else if url.scheme() == "https" && url.host().and_then(provider_endpoint::loopback_or_public) == Some(false) {
        crate::api::provider_config::external_image_http_client()?
    } else {
        return Err("局域网或 HTTP 图片链接需与生图端点同源".into());
    };
    let (header_mime, bytes) = async move {
        let mut resp = client
            .get(url.as_str())
            .timeout(IMAGE_REQUEST_TIMEOUT)
            .send()
            .await
            .map_err(|err| {
                // Provider URLs can contain signed query parameters. Keep them out of errors.
                let kind = if err.is_timeout() {
                    "Timeout"
                } else if err.is_connect() {
                    "ConnectionFailed"
                } else {
                    "RequestFailed"
                };
                format!("下载生成图片失败 ({kind})")
            })?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("下载生成图片失败 (HTTP {})", status.as_u16()));
        }
        let header_mime = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let bytes = read_bounded_bytes(&mut resp, MAX_DOWNLOAD_IMAGE_BYTES)
            .await
            .map_err(|err| {
                if err == "size_limit" {
                    "生成的图片体积超出 48MB 限制".to_string()
                } else {
                    err
                }
            })?;
        Ok((header_mime, bytes))
    }.await?;
    let (sniffed_mime, encoded) =
        encode_downloaded_image(std::io::Cursor::new(bytes), MAX_DOWNLOAD_IMAGE_BYTES)?;
    let mime = if header_mime.starts_with("image/") {
        header_mime
    } else {
        sniffed_mime.to_string()
    };
    Ok((mime, encoded))
}

pub(crate) fn encode_downloaded_image(
    reader: impl Read,
    max_bytes: usize,
) -> Result<(&'static str, String), String> {
    // Full chunks contain whole base64 groups. Only the final chunk can need padding.
    let mut chunk = [0u8; 24 * 1024];
    let mut reader = reader.take((max_bytes + 1) as u64);
    let mut encoded = String::new();
    let mut mime = "image/jpeg";
    let mut total = 0;
    loop {
        let mut len = 0;
        while len < chunk.len() {
            match reader.read(&mut chunk[len..]) {
                Ok(0) => break,
                Ok(n) => len += n,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(format!("读取图片字节失败：{error}")),
            }
        }
        if total == 0 {
            mime = sniff_mime_from_bytes(&chunk[..len]);
        }
        total += len;
        if total == 0 || total > max_bytes {
            return Err("生成的图片体积超出限制或为空".to_string());
        }
        append_base64_bytes(&chunk[..len], &mut encoded);
        if len < chunk.len() {
            return Ok((mime, encoded));
        }
    }
}

fn sniff_mime_from_bytes(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        "image/png"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/jpeg"
    }
}

fn sniff_mime_from_b64_prefix(b64: &str) -> String {
    if b64.starts_with("iVBORw") {
        "image/png".to_string()
    } else if b64.starts_with("R0lGOD") {
        "image/gif".to_string()
    } else if b64.starts_with("UklGR") {
        "image/webp".to_string()
    } else {
        "image/jpeg".to_string()
    }
}

fn append_base64_bytes(input: &[u8], out: &mut String) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    out.reserve(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i] as u32;
        let b1 = if i + 1 < input.len() { input[i + 1] as u32 } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if i + 2 < input.len() {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        i += 3;
    }
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn decode_base64_bytes(input: &str) -> Option<Vec<u8>> {
    let mut vals: Vec<u8> = Vec::with_capacity(input.len());
    for b in input.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity((vals.len() * 3) / 4);
    let mut i = 0;
    while i + 1 < vals.len() {
        let a = vals[i] as u32;
        let b = vals[i + 1] as u32;
        out.push(((a << 2) | (b >> 4)) as u8);
        if i + 2 < vals.len() {
            let c = vals[i + 2] as u32;
            out.push((((b & 0x0F) << 4) | (c >> 2)) as u8);
            if i + 3 < vals.len() {
                let d = vals[i + 3] as u32;
                out.push((((c & 0x03) << 6) | d) as u8);
            }
        }
        i += 4;
    }
    Some(out)
}

fn err_img(
    status_code: u16,
    latency_ms: u32,
    message: &str,
    used_model: String,
) -> GeneratedImageResultDto {
    GeneratedImageResultDto {
        ok: false,
        status_code,
        latency_ms,
        mime_type: String::new(),
        base64_data: String::new(),
        saved_path: None,
        is_sprite_sheet_for_gif: false,
        error_message: message.to_string(),
        used_model,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancelling_an_image_edit_closes_the_active_request() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let (seen, pending) = tokio::sync::oneshot::channel();
        let upstream = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(socket);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            assert_eq!(line, "POST /v1/images/edits HTTP/1.1\r\n");
            let mut length = 0;
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" { break; }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).await.unwrap();
            assert!(body.windows(b"reference.png".len()).any(|part| part == b"reference.png"));
            seen.send(()).unwrap();
            assert_eq!(reader.read(&mut [0]).await.unwrap(), 0);
        });
        let request = crate::request_tasks::start();
        let generation = tokio::spawn(async move {
            let reference = ChatImageInput {
                mime_type: "image/png".into(),
                base64_data: "iVBORw0KGgo=".into(),
                file_path: None,
                is_sticker: None,
                source_message_id: None,
            };
            crate::request_tasks::run(Some(request), call_openai_images(
                image_provider_http_client().unwrap(), &endpoint, "", "fixture-image",
                "make it blue", false, ImageQuality::Auto, Some(&reference), false,
            )).await
        });
        tokio::time::timeout(Duration::from_secs(3), pending).await.unwrap().unwrap();
        crate::request_tasks::cancel(request);
        assert!(generation.await.unwrap().is_none());
        tokio::time::timeout(Duration::from_secs(3), upstream).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn image_links_accept_same_origin_http_and_reject_cross_origin_private_urls() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let endpoint = format!("{origin}/v1/images/generations");
        let link = format!("{origin}/generated/a.png?sig=test");
        assert_eq!(extract_image_link(&format!("![图]({link})")).as_deref(), Some(link.as_str()));
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut buf = [0; 1024];
            let _ = socket.read(&mut buf).unwrap();
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 8\r\n\r\n\x89PNG\r\n\x1a\n").unwrap();
        });
        assert_eq!(download_image_as_base64(&endpoint, &link).await.unwrap(), ("image/png".into(), "iVBORw0KGgo=".into()));
        server.join().unwrap();
        for url in ["http://192.168.1.114/private", "https://[fc00::1]/a.png", "https://a:b@example.com/"] {
            assert!(download_image_as_base64(&endpoint, url).await.is_err());
        }
    }

    #[test]
    fn streamed_base64_handles_short_reads_padding_mime_and_size_limit() {
        struct ShortReader<'a>(&'a [u8]);
        impl Read for ShortReader<'_> {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                let limit = out.len().min(7);
                self.0.read(&mut out[..limit])
            }
        }

        let mut sample = b"RIFF\x01\x00\x00\x00WEBP".to_vec();
        sample.extend((0..24 * 1024 + 1).map(|n| n as u8));
        let (mime, encoded) = encode_downloaded_image(ShortReader(&sample), sample.len()).unwrap();
        assert_eq!(mime, "image/webp");
        assert_eq!(encoded.len(), sample.len().div_ceil(3) * 4);
        assert!(encoded.ends_with("=="));
        assert_eq!(decode_base64_bytes(&encoded).unwrap(), sample);
        assert!(encode_downloaded_image(&sample[..], sample.len() - 1).is_err());
        assert!(encode_downloaded_image(&[][..], sample.len()).is_err());
    }

    #[test]
    fn base64_roundtrip_and_uri_parsing_work_cleanly() {
        let sample = b"\x89PNG\r\n\x1a\nhello-luna-vision";
        let mut b64 = String::new();
        append_base64_bytes(sample, &mut b64);
        assert_eq!(decode_base64_bytes(&b64).unwrap(), sample);
        assert_eq!(sniff_mime_from_b64_prefix(&b64), "image/png");

        let parsed = parse_data_image_uri(&format!("data:image/webp;base64,{b64}")).unwrap();
        assert_eq!(parsed.0, "image/webp");
        assert_eq!(parsed.1, b64);

        let url = extract_image_link("Here you go: ![pic](https://cdn.example.com/a.png)");
        assert_eq!(url.as_deref(), Some("https://cdn.example.com/a.png"));

        let prioritized = extract_image_link(
            "See [docs](https://example.com/info) and ![render](https://cdn.example.com/out.png)",
        );
        assert_eq!(
            prioritized.as_deref(),
            Some("https://cdn.example.com/out.png")
        );

        let cleaned_ref = sanitize_reference_image(ChatImageInput {
            mime_type: String::new(),
            base64_data: format!("data:image/png;base64, {b64} \n"),
            file_path: None,
            is_sticker: None,
            source_message_id: None,
        })
        .expect("sanitized reference image");
        assert_eq!(cleaned_ref.mime_type, "image/png");
        assert_eq!(cleaned_ref.base64_data, b64);
    }

    #[test]
    fn gif_sprite_prompt_requests_seamless_2x2_frames() {
        let wrapped = wrap_gif_sprite_prompt("cute catgirl winking happily");
        assert!(wrapped.contains("2x2"));
        assert!(wrapped.contains("4 consecutive"));
        assert!(wrapped.contains("cute catgirl winking happily"));
    }
}
