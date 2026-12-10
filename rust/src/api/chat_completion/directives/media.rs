use crate::api::chat_completion::ImageGenDirectiveDto;
use serde_json::Value;

fn parse_image_directive_value(val: &Value, is_gif: bool) -> Option<ImageGenDirectiveDto> {
    let prompt = val
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if prompt.is_empty() {
        return None;
    }
    let use_img2img = val
        .get("img2img")
        .or_else(|| val.get("use_img2img"))
        .or_else(|| val.get("image_to_image"))
        .and_then(|v| match v {
            Value::Bool(b) => Some(*b),
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => Some(true),
                "false" | "0" | "no" => Some(false),
                _ => None,
            },
            _ => None,
        })
        .unwrap_or(false);
    let effective_gif = is_gif
        || val
            .get("is_gif")
            .or_else(|| val.get("gif"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
    Some(ImageGenDirectiveDto {
        prompt,
        is_gif: effective_gif,
        use_img2img,
    })
}

/// Repairs common LLM JSON typos inside `GEN_IMAGE`/`GEN_GIF` directives:
/// - Missing comma between string value and next key (e.g. `"soft pastel tones""img2img": false`)
/// - Trailing comma before `}`
/// - Missing closing `}` on truncated JSON objects
fn repair_malformed_directive_json(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut expect_value = false;

    while i < len {
        let ch = chars[i];
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
                // If we just closed a string VALUE (not a key) and the next non-whitespace
                // char is `"`, a comma was omitted before the next key.
                if expect_value {
                    let mut j = i + 1;
                    while j < len && chars[j].is_whitespace() {
                        j += 1;
                    }
                    if j < len && chars[j] == '"' {
                        out.push(',');
                        expect_value = false;
                    }
                }
            }
            i += 1;
            continue;
        }

        match ch {
            '"' => {
                in_string = true;
                out.push(ch);
            }
            ':' => {
                expect_value = true;
                out.push(ch);
            }
            ',' => {
                // Skip trailing comma directly before `}`.
                let mut j = i + 1;
                while j < len && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < len && chars[j] == '}' {
                    i += 1;
                    continue;
                }
                expect_value = false;
                out.push(ch);
            }
            '}' => {
                expect_value = false;
                out.push(ch);
            }
            _ => out.push(ch),
        }
        i += 1;
    }

    let trimmed = out.trim_end();
    if trimmed.starts_with('{') && !trimmed.ends_with('}') {
        let mut closed = trimmed.to_string();
        if in_string {
            closed.push('"');
        }
        closed.push('}');
        return closed;
    }
    out
}

fn extract_image_fields_lenient(raw: &str, is_gif: bool) -> Option<ImageGenDirectiveDto> {
    let lower = raw.to_ascii_lowercase();
    let key_idx = lower
        .find("\"prompt\"")
        .or_else(|| lower.find("'prompt'"))?;
    let after_key = &raw[key_idx + 8..];
    let colon_idx = after_key.find(':')?;
    let after_colon = after_key[colon_idx + 1..].trim_start();
    let quote = after_colon.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }

    let mut prompt = String::new();
    let mut escaped = false;
    let mut closed = false;
    for ch in after_colon[quote.len_utf8()..].chars() {
        if escaped {
            match ch {
                'n' => prompt.push(' '),
                't' => prompt.push(' '),
                '\\' | '"' | '\'' => prompt.push(ch),
                other => prompt.push(other),
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            closed = true;
            break;
        } else {
            prompt.push(ch);
        }
    }
    let clean_prompt = prompt.trim().to_string();
    if clean_prompt.is_empty() || (!closed && clean_prompt.len() < 4) {
        return None;
    }

    let use_img2img = [
        "\"img2img\"",
        "'img2img'",
        "\"use_img2img\"",
        "\"image_to_image\"",
    ]
    .iter()
    .find_map(|k| {
        let idx = lower.find(k)?;
        let tail = lower[idx + k.len()..].trim_start();
        let tail = tail.strip_prefix(':')?.trim_start();
        if tail.starts_with("true") || tail.starts_with("\"true\"") {
            Some(true)
        } else if tail.starts_with("false") || tail.starts_with("\"false\"") {
            Some(false)
        } else {
            None
        }
    })
    .unwrap_or(false);

    Some(ImageGenDirectiveDto {
        prompt: clean_prompt,
        is_gif,
        use_img2img,
    })
}

pub(super) fn parse_image_directive_json(
    payload: &str,
    is_gif: bool,
) -> Option<ImageGenDirectiveDto> {
    let trimmed = payload.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return parse_image_directive_value(&val, is_gif);
    }
    if trimmed.starts_with('{') {
        let repaired = repair_malformed_directive_json(trimmed);
        if let Ok(val) = serde_json::from_str::<Value>(&repaired) {
            return parse_image_directive_value(&val, is_gif);
        }
        return extract_image_fields_lenient(trimmed, is_gif);
    }
    // Reject obvious broken JSON fragments that aren't valid plain prompts.
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("\"prompt\"") || lower.contains("\"img2img\"") {
        return extract_image_fields_lenient(trimmed, is_gif);
    }
    // Fallback if model wrote plain prompt text inside `[[GEN_IMAGE:...]]`.
    Some(ImageGenDirectiveDto {
        prompt: trimmed.to_string(),
        is_gif,
        use_img2img: false,
    })
}

/// Finds the byte index immediately after the matching `}` of a JSON object starting at index 0.
pub(super) fn find_json_object_end(s: &str) -> Option<usize> {
    if !s.starts_with('{') {
        return None;
    }
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx + ch.len_utf8());
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) const INLINE_FAKE_MEDIA_PHRASES: &[&str] = &[
    "用户发送了一张图片",
    "用户发了一张图片",
    "发送了一张图片",
    "对方发送了一张图片",
    "发送了图片",
    "发了一张图片",
    "已发送图片",
];

pub(super) fn match_described_media_placeholder(after_open: &str, close: char) -> Option<usize> {
    let trimmed = after_open.trim_start_matches([' ', '\t']);
    let label = ["图片", "照片", "动图"]
        .iter()
        .find(|&&tag| trimmed.starts_with(tag))?;
    let after_label = trimmed[label.len()..].trim_start_matches([' ', '\t']);
    let after_colon = after_label.strip_prefix([':', '：'])?;
    let end = after_colon.find(close)?;
    let prefix_len = after_open.len() - after_colon.len();
    Some(prefix_len + end + close.len_utf8())
}

pub(super) fn is_fake_media_placeholder_token(inner: &str) -> bool {
    let trimmed = inner.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return false;
    }
    let mut buf = [0u8; 64];
    let mut len = 0usize;
    for ch in trimmed.chars().filter(|c| !c.is_whitespace()) {
        let lower = ch.to_ascii_lowercase();
        let char_len = lower.len_utf8();
        lower.encode_utf8(&mut buf[len..]);
        len += char_len;
    }
    let compact = std::str::from_utf8(&buf[..len]).expect("encoded characters are UTF-8");
    INLINE_FAKE_MEDIA_PHRASES.contains(&compact)
        || matches!(
            compact,
            "图片"
                | "照片"
                | "动图"
                | "image"
                | "photo"
                | "picture"
                | "gif"
                | "usersentanimage"
                | "sentanimage"
                | "sentaphoto"
        )
}
