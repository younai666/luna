//! One configured origin serves clips and calls. No audio
//! history, provider keys or raw upstream errors are retained here.
use super::provider_config::{normalize_and_validate_endpoint, provider_http_client, ApiProtocol};
use serde_json::{json, Value};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use zeroize::Zeroizing;

static ENABLED: AtomicBool = AtomicBool::new(false);
const MARKER: &str = "[[VOICE]]";
const LIMIT: usize = 8 * 1024 * 1024;

pub fn set_voice_available(available: bool) {
    ENABLED.store(available, Ordering::Relaxed);
}

pub(crate) const GUIDANCE: &str =
    "想用语音条发送时，在正文前加 [[VOICE]]（仅首条气泡读出，其余为文字）。";

pub(crate) fn available() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub(crate) fn choice(text: &str, enabled: bool) -> (bool, String) {
    let mut spoken = false;
    let mut fence = super::chat_completion::Fence::default();
    let mut cleaned = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if fence.consume(trimmed) || fence.inside() {
            cleaned.push_str(line);
            continue;
        }
        if !spoken {
            let mut probe = trimmed;
            loop {
                if probe.starts_with(MARKER) {
                    spoken = true;
                    break;
                }
                if let Some(after_open) = probe.strip_prefix("[[")
                    && let Some(close) = after_open.find("]]") {
                        probe = after_open[close + 2..].trim_start();
                        continue;
                    }
                break;
            }
        }
        cleaned.push_str(&line.replace(MARKER, ""));
    }
    (enabled && spoken, cleaned)
}

// A copied history label is not a request to synthesize speech.
pub(crate) fn strip_history_prefix(mut line: &str) -> &str {
    loop {
        let start = line.trim_start();
        let (body, close) = match start.chars().next() {
            Some('[') => (&start[1..], ']'),
            Some('【') => (&start['【'.len_utf8()..], '】'),
            Some('［') => (&start['［'.len_utf8()..], '］'),
            _ => return line,
        };
        let Some((label, rest)) = body.split_once(close) else { return line };
        if !matches!(label.trim(), "语音" | "语音条") {
            return line;
        }
        line = rest.trim_start();
    }
}

use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::RequestBuilder;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Provider {
    Compatible,
    DeepSeek,
    Ali,
    Volcano,
    MiniMax,
    Eleven,
    Breeze,
}
struct Service {
    provider: Provider,
    root: String,
    key: Zeroizing<String>,
}
impl Service {
    fn new(base: String, key: String) -> Result<Self, String> {
        let key = Zeroizing::new(key);
        if key.trim().is_empty() {
            return Err("请输入语音密钥".into());
        }
        let ep = normalize_and_validate_endpoint(ApiProtocol::OpenAiCompatible, base);
        if !ep.is_valid {
            return Err(ep.error_message);
        }
        let url = url::Url::parse(&ep.normalized_base_url).map_err(|_| "语音地址无效")?;
        if !ep.is_loopback && url.scheme() != "https" {
            return Err("语音服务需要 HTTPS".into());
        }
        let provider = match url.host_str().unwrap_or_default() {
            "api.deepseek.com" => Provider::DeepSeek,
            "dashscope.aliyuncs.com" | "dashscope-intl.aliyuncs.com" => Provider::Ali,
            h if h.ends_with(".maas.aliyuncs.com") => Provider::Ali,
            "openspeech.bytedance.com" => Provider::Volcano,
            "api.minimaxi.com" | "api.minimax.io" => Provider::MiniMax,
            "api.elevenlabs.io" => Provider::Eleven,
            "api.breeze.blue" => Provider::Breeze,
            _ => Provider::Compatible,
        };
        let root = if provider == Provider::Compatible {
            let base = ep.models_endpoint
                .strip_suffix("/models")
                .ok_or("语音地址无效")?;
            // A pasted speech or transcription URL shares its prefix with the other routes.
            base.strip_suffix("/audio/speech")
                .or_else(|| base.strip_suffix("/audio/transcriptions"))
                .unwrap_or(base).to_owned()
        } else {
            url.origin().ascii_serialization()
        };
        Ok(Self {
            provider,
            root,
            key,
        })
    }
    fn request(&self, path: &str) -> Result<RequestBuilder, String> {
        let client = provider_http_client()?;
        let url = if self.provider == Provider::Breeze && path == "models" {
            format!("{}/v1/models", self.root)
        } else {
            format!("{}/{path}", self.root)
        };
        let req = if path == "models" {
            client.get(url)
        } else {
            client.post(url)
        }
        .timeout(Duration::from_secs(35));
        let key = self.key.trim();
        Ok(match self.provider {
            Provider::Eleven | Provider::Breeze => req.header("xi-api-key", key),
            Provider::Volcano => req.header("X-Api-Key", key).header(
                "X-Api-Request-Id",
                crate::background_inbox::unique_id("voice"),
            ),
            _ => req.bearer_auth(key),
        })
    }
}

async fn receive(req: reqwest::RequestBuilder, raw_pcm: bool, secret: &str) -> Result<Vec<u8>, String> {
    let mut response = req.send().await.map_err(|error| {
        if error.is_timeout() {
            "语音请求超时"
        } else {
            "无法连接语音服务"
        }
    })?;
    if !response.status().is_success() {
        let code = response.status().as_u16();
        let html = super::provider_config::is_html_content_type(
            response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
        );
        let body = super::provider_config::read_bounded_bytes(&mut response, 4096)
            .await
            .ok()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        let (_, detail) = super::provider_config::upstream_status_message(code, &body, secret, html);
        let hint = match code {
            401 | 403 => "请检查语音密钥和模型权限".into(),
            404 => "请检查语音地址和模型名称".into(),
            429 => "语音服务受限，请检查额度或稍后再试".into(),
            status => format!("语音服务 HTTP {status}"),
        };
        return Err(if detail.is_empty() || detail.starts_with("上游返回状态码") {
            hint
        } else {
            format!("{hint}：{detail}")
        });
    }
    if raw_pcm {
        let mime = response.headers().get("content-type")
            .and_then(|h| h.to_str().ok()).unwrap_or_default().to_ascii_lowercase();
        if mime.contains("json") || mime.starts_with("text/") {
            return Err("语音服务未返回音频，请检查模型和音色".into());
        }
    }
    super::provider_config::read_bounded_bytes(&mut response, 2 * LIMIT + 4096)
        .await
        .map_err(|reason| {
            if reason == "size_limit" {
                "语音响应过大"
            } else {
                "语音传输中断"
            }
            .to_owned()
        })
}

pub async fn voice_models(base: String, key: String) -> Result<Vec<String>, String> {
    let service = Service::new(base, key)?;
    let raw = receive(service.request("models")?, false, service.key.trim()).await?;
    parse_voice_models(service.provider, &raw)
}

fn parse_voice_models(provider: Provider, raw: &[u8]) -> Result<Vec<String>, String> {
    let root: Value = serde_json::from_slice(raw).map_err(|_| "模型列表无效")?;
    let mut ids: Vec<String> = if provider == Provider::Breeze {
        let items = root.as_array().ok_or("Breeze 未返回模型列表，请检查语音配置")?;
        items.iter()
            .filter(|item| item["can_do_text_to_speech"] != false)
            .map(|item| {
                item["model_id"].as_str().map(str::trim)
                    .filter(|id| !id.is_empty()).map(str::to_owned)
                    .ok_or("Breeze 模型缺少 ID")
            })
            .collect::<Result<_, _>>()?
    } else {
        let items = super::provider_config::catalog_items(ApiProtocol::OpenAiCompatible, &root)
            .ok_or("模型列表无效")?;
        let ids: Vec<_> = items
            .iter()
            .filter_map(|v| v.as_str().or_else(|| v["id"].as_str()))
            .map(str::trim)
            .filter(|id| !id.is_empty() && !id.contains(char::is_control))
            .map(str::to_owned)
            .collect();
        if !items.is_empty() && ids.is_empty() {
            return Err("模型列表缺少有效 ID".into());
        }
        ids
    };
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn pcm_wav(pcm: &[u8]) -> Result<Vec<u8>, String> {
    if pcm.is_empty() || pcm.len() % 2 != 0 || pcm.len() + 44 > LIMIT {
        return Err("无效语音数据".into());
    }
    let mut wav =
        b"RIFF0000WAVEfmt \x10\0\0\0\x01\0\x01\0\xc0\x5d\0\0\x80\xbb\0\0\x02\0\x10\0data".to_vec();
    wav[4..8].copy_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    wav.extend((pcm.len() as u32).to_le_bytes());
    wav.extend(pcm);
    Ok(wav)
}
fn frames(raw: &[u8], ali: bool) -> Result<Vec<u8>, String> {
    let mut pcm = Vec::new();
    let mut done = false;
    for line in std::str::from_utf8(raw)
        .map_err(|_| "语音流损坏")?
        .lines()
        .map(str::trim)
    {
        let data = line.strip_prefix("data:").unwrap_or(line).trim();
        if data.is_empty()
            || data == "[DONE]"
            || data.starts_with(':')
            || data.starts_with("event:")
            || data.starts_with("id:")
        {
            continue;
        }
        let v: Value = serde_json::from_str(data).map_err(|_| "语音流无效")?;
        let frame = if ali {
            if v.get("output").is_none() {
                return Err("百炼合成失败".into());
            }
            done |= v["output"]["finish_reason"] == "stop";
            &v["output"]["audio"]["data"]
        } else {
            match v["code"].as_i64() {
                Some(0) => (),
                Some(20000000) => done = true,
                _ => return Err("豆包合成失败".into()),
            };
            &v["data"]
        };
        if let Some(part) = frame.as_str() {
            STANDARD
                .decode_vec(part, &mut pcm)
                .map_err(|_| "语音数据损坏")?;
        }
    }
    if !done {
        return Err("语音流提前结束".into());
    }
    pcm_wav(&pcm)
}

pub async fn synthesize_voice(
    base: String,
    key: String,
    model: String,
    voice: String,
    speed: f64,
    text: String,
) -> Result<Vec<u8>, String> {
    let service = Service::new(base, key)?;
    let p = service.provider;
    if !(0.5..=2.).contains(&speed)
        || (model.trim().is_empty() && p != Provider::DeepSeek)
        || voice.trim().is_empty()
        || text.trim().is_empty()
        || text.chars().count() > 4096
    {
        return Err("检查音色、语速或文字长度".into());
    }
    let req = synthesis_request(&service, &model, &voice, speed, &text)?;
    let raw = receive(
        req,
        matches!(p, Provider::DeepSeek | Provider::Eleven | Provider::Breeze),
        service.key.trim(),
    )
    .await?;
    decode_speech(p, raw)
}
fn synthesis_request(
    service: &Service,
    model: &str,
    voice: &str,
    speed: f64,
    text: &str,
) -> Result<RequestBuilder, String> {
    let req = match service.provider {
        Provider::Compatible => service.request("audio/speech")?.json(&json!({
            "model":model, "voice":voice, "speed":speed, "input":text, "response_format":"wav"
        })),
        Provider::DeepSeek => service.request("v1/tools/tts")?.json(&json!({
            "text":text, "voice_id":voice, "format":"pcm"
        })),
        Provider::Ali => service.request("api/v1/services/aigc/multimodal-generation/generation")?
            .header("X-DashScope-SSE", "enable").json(&json!({
                "model":model, "input":{"text":text, "voice":voice, "language_type":"Auto"}
            })),
        Provider::Volcano => service.request("api/v3/tts/unidirectional/sse")?
            .header("X-Api-Resource-Id",model).json(&json!({
                "user":{"uid":"luna"}, "req_params":{"text":text,"speaker":voice,
                "audio_params":{"format":"pcm","sample_rate":24000,"speech_rate":((speed-1.0)*100.0).round() as i32}}
            })),
        Provider::MiniMax => service.request("v1/t2a_v2")?.json(&json!({
            "model":model, "text":text, "stream":false, "output_format":"hex",
            "voice_setting":{"voice_id":voice,"speed":speed},
            "audio_setting":{"format":"wav","channel":1,"sample_rate":24000}
        })),
        Provider::Eleven | Provider::Breeze => {
            if !voice.bytes().all(|c| c.is_ascii_alphanumeric() || c==b'_' || c==b'-') {
                return Err("请填写有效的音色 ID".into());
            }
            service.request(&format!("v1/text-to-speech/{voice}?output_format=pcm_24000"))?
                .json(&json!({"model_id":model,"text":text}))
        }
    };
    Ok(req)
}

fn decode_speech(p: Provider, raw: Vec<u8>) -> Result<Vec<u8>, String> {
    let bytes = match p {
        Provider::Ali | Provider::Volcano => return frames(&raw, p == Provider::Ali),
        // A streamed WAV may have unknown chunk sizes. Android's extractor needs a
        // finalized file, so build its RIFF header after receiving all PCM frames.
        Provider::DeepSeek | Provider::Eleven | Provider::Breeze => {
            if raw.starts_with(b"RIFF") || (matches!(raw.trim_ascii_start().first(), Some(b'{' | b'['))
                && serde_json::from_slice::<Value>(&raw).is_ok()) {
                return Err("语音服务未返回原始 PCM".into());
            }
            return pcm_wav(&raw);
        }
        Provider::MiniMax => {
            let v: Value = serde_json::from_slice(&raw).map_err(|_| "合成响应无效")?;
            let hex = v["data"]["audio"]
                .as_str()
                .filter(|s| s.is_ascii() && s.len() % 2 == 0)
                .ok_or("MiniMax 合成失败")?;
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
                .collect::<Result<Vec<u8>, _>>()
                .map_err(|_| "合成音频损坏")?
        }
        _ => raw,
    };
    finish_wav(bytes)
}

// Keep ancillary chunks. Finalize streaming lengths only, never conceal truncated samples.
fn finish_wav(mut bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    const BAD: &str = "语音服务未返回完整的 PCM WAV";
    if bytes.len() > LIMIT || !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(BAD.into());
    }
    let size = (bytes.len() - 8) as u32;
    let declared = u32::from_le_bytes(bytes.get(4..8).and_then(|s| s.try_into().ok()).ok_or(BAD)?);
    if declared != 0 && declared != u32::MAX && declared != size {
        return Err(BAD.into());
    }
    let mut offset = 12;
    let mut frame = 0;
    while let Some(header) = bytes.get(offset..offset + 8) {
        let len = u32::from_le_bytes(header.get(4..8).and_then(|s| s.try_into().ok()).ok_or(BAD)?);
        offset += 8;
        let remaining = bytes.len() - offset;
        if &header[..4] == b"data" {
            let count = if len == u32::MAX || len == 0 && matches!(declared, 0 | u32::MAX) {
                remaining
            } else {
                len as usize
            };
            if frame == 0 || count == 0 || count > remaining || count % frame != 0 {
                return Err(BAD.into());
            }
            bytes[4..8].copy_from_slice(&size.to_le_bytes());
            bytes[offset-4..offset].copy_from_slice(&(count as u32).to_le_bytes());
            return Ok(bytes);
        }
        let len = len as usize;
        if len > remaining { return Err(BAD.into()); }
        if &header[..4] == b"fmt " && len >= 16 {
            let fmt = &bytes[offset..offset+16];
            if fmt[..2] != [1,0] || fmt[14..] != [16,0] || fmt[4..8] == [0;4] {
                return Err(BAD.into());
            }
            frame = match &fmt[2..4] {
                [1,0] => 2,
                [2,0] => 4,
                _ => return Err(BAD.into()),
            };
        }
        offset += len + len % 2;
    }
    Err(BAD.into())
}

pub async fn transcribe_voice(
    base: String,
    key: String,
    model: String,
    audio: Vec<u8>,
) -> Result<String, String> {
    let service = Service::new(base, key)?;
    let p = service.provider;
    if audio.len() > LIMIT
        || (model.trim().is_empty() && p != Provider::DeepSeek)
        || !audio.starts_with(b"RIFF")
        || audio.get(8..12) != Some(b"WAVE")
        || model.contains(['\r', '\n'])
    {
        return Err("无效录音或模型".into());
    }
    let req = recognition_request(&service, &model, audio)?;
    let raw = receive(req, false, service.key.trim()).await?;
    let root: Value = serde_json::from_slice(&raw).map_err(|_| "转写接口响应无效")?;
    transcript(p, &root)
}

fn transcript(p: Provider, root: &Value) -> Result<String, String> {
    if !root["error"].is_null() {
        return Err("转写服务返回错误，请检查识别模型和权限".into());
    }
    let content = match p {
        Provider::Ali => &root["choices"][0]["message"]["content"],
        Provider::Volcano => &root["result"]["text"],
        _ => &root["text"],
    };
    let parts;
    let text = if let (Provider::Ali, Some(items)) = (p, content.as_array()) {
        parts = items.iter().filter(|v| v["type"] == "text")
            .filter_map(|v| v["text"].as_str()).collect::<String>();
        parts.trim()
    } else {
        content.as_str().ok_or("转写接口缺少文字字段")?.trim()
    };
    if text.is_empty() { return Err("未识别到语音".into()); }
    if text.chars().count() > 8000 {
        return Err("转写文字过长".into());
    }
    Ok(text.to_owned())
}

fn recognition_request(
    service: &Service,
    model: &str,
    audio: Vec<u8>,
) -> Result<RequestBuilder, String> {
    let req = match service.provider {
        Provider::MiniMax | Provider::Breeze => return Err("该服务仅支持语音合成".into()),
        Provider::Ali => service.request("compatible-mode/v1/chat/completions")?.json(&json!({
            "model":model, "messages":[{"role":"user","content":[{"type":"input_audio",
            "input_audio":{"data":format!("data:audio/wav;base64,{}",STANDARD.encode(audio))}}]}]
        })),
        Provider::Volcano => service.request("api/v3/auc/bigmodel/flash")?
            .header("X-Api-Resource-Id",model).header("X-Api-Sequence","-1").json(&json!({
                "user":{"uid":"luna"}, "audio":{"data":STANDARD.encode(audio)}, "request":{"model_name":"bigmodel"}
            })),
        _ => {
            let (route,field)=match service.provider {
                Provider::Eleven => ("v1/speech-to-text","model_id"),
                Provider::DeepSeek => ("v1/tools/asr",""),
                _ => ("audio/transcriptions","model"),
            };
            let boundary=crate::background_inbox::unique_id("luna");
            let mut body=Vec::new();
            if !field.is_empty() {
                body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{model}\r\n").bytes());
            }
            body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"voice.wav\"\r\nContent-Type: audio/wav\r\n\r\n").bytes());
            body.extend(audio);
            body.extend(format!("\r\n--{boundary}--\r\n").bytes());
            service.request(route)?.header("Content-Type",format!("multipart/form-data; boundary={boundary}")).body(body)
        }
    };
    Ok(req)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn voice_choice_is_explicit_and_never_leaks_into_text() {
        assert_eq!(
            choice(" [[VOICE]]在路上\n快到了", true),
            (true, " 在路上\n快到了".into())
        );
        assert_eq!(choice("[[VOICE]]你好", false), (false, "你好".into()));
        assert!(!choice("我想听语音", true).0);
    }

    #[test]
    fn deepseek_uses_tools_without_text_models_or_speed() {
        let service =
            Service::new("https://api.deepseek.com/v1/".into(), "fixture".into()).unwrap();
        let tts = synthesis_request(&service, "deepseek-flash", "tide", 1.2, "早安")
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(tts.url().as_str(), "https://api.deepseek.com/v1/tools/tts");
        assert_eq!(tts.headers()["authorization"], "Bearer fixture");
        assert!(!tts.headers().contains_key("xi-api-key"));
        assert_eq!(
            serde_json::from_slice::<Value>(tts.body().unwrap().as_bytes().unwrap()).unwrap(),
            json!({"text":"早安","voice_id":"tide","format":"pcm"})
        );
        let wav = decode_speech(service.provider, vec![1, 2, 3, 4]).unwrap();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[4..8], &40u32.to_le_bytes());
        assert_eq!(&wav[24..28], &24000u32.to_le_bytes());
        assert_eq!(&wav[40..44], &4u32.to_le_bytes());
        assert_eq!(&wav[44..], &[1, 2, 3, 4]);
        let asr = recognition_request(&service, "deepseek-flash", b"RIFF0000WAVE".to_vec())
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(asr.url().path(), "/v1/tools/asr");
        assert_eq!(asr.headers()["authorization"], "Bearer fixture");
        assert!(!asr.headers().contains_key("xi-api-key"));
        let form = std::str::from_utf8(asr.body().unwrap().as_bytes().unwrap()).unwrap();
        assert!(
            form.contains("name=\"file\"")
                && !form.contains("model")
                && !form.contains("deepseek-flash")
        );
    }
    #[test]
    fn breeze_catalog_and_speech_use_native_routes() {
        for base in ["https://api.breeze.blue", "https://api.breeze.blue/v1/"] {
            let service = Service::new(base.into(), "fixture".into()).unwrap();
            let list = service.request("models").unwrap().build().unwrap();
            assert_eq!(list.method(), reqwest::Method::GET);
            assert_eq!(list.url().as_str(), "https://api.breeze.blue/v1/models");
            assert_eq!(list.headers()["xi-api-key"], "fixture");
            assert!(!list.headers().contains_key("authorization"));
            let speech = synthesis_request(&service, "breeze-tts-2", "voc_demo", 1.0, "你好")
                .unwrap().build().unwrap();
            assert_eq!(speech.method(), reqwest::Method::POST);
            assert_eq!(speech.url().as_str(), "https://api.breeze.blue/v1/text-to-speech/voc_demo?output_format=pcm_24000");
            assert_eq!(speech.headers()["xi-api-key"], "fixture");
            let body: Value = serde_json::from_slice(speech.body().unwrap().as_bytes().unwrap()).unwrap();
            assert_eq!(body, json!({"model_id":"breeze-tts-2", "text":"你好"}));
            assert_eq!(&decode_speech(service.provider, vec![1,2]).unwrap()[44..], &[1,2]);
            assert!(recognition_request(&service, "whisper-1", vec![]).is_err());
        }
        let proxy = Service::new("https://api.breeze.blue.example.org/v1".into(), "fixture".into()).unwrap();
        let req = proxy.request("models").unwrap().build().unwrap();
        assert_eq!(req.url().path(), "/v1/models");
        assert!(req.headers().contains_key("authorization"));
        assert!(!req.headers().contains_key("xi-api-key"));
    }

    #[test]
    fn breeze_catalog_is_isolated_from_compatible_providers() {
        let raw = br#"[{"model_id":"breeze-tts-2","name":"Display name","can_do_text_to_speech":true},
            {"model_id":"not-synthesis","can_do_text_to_speech":false}]"#;
        assert_eq!(parse_voice_models(Provider::Breeze, raw).unwrap(), ["breeze-tts-2"]);
        assert!(parse_voice_models(Provider::Breeze, b"[]").unwrap().is_empty());
        assert!(parse_voice_models(Provider::Breeze, br#"[{"name":"Display only"}]"#).is_err());
        assert!(parse_voice_models(Provider::Compatible, raw).is_err());
        let compatible = br#"{"data":[{"id":"whisper-1","can_do_text_to_speech":false},
            {"id":"tts-1","model_id":"ignore"},{"id":"tts-1"}]}"#;
        assert_eq!(parse_voice_models(Provider::Compatible, compatible).unwrap(), ["tts-1","whisper-1"]);
        assert!(parse_voice_models(Provider::Breeze, compatible).is_err());
    }

    #[test]
    fn compatible_leaf_urls_catalog_and_native_transcripts() {
        for leaf in ["speech", "transcriptions"] {
            let service = Service::new(format!("https://example.org/proxy/v1/audio/{leaf}/"), "fixture".into()).unwrap();
            assert_eq!(service.root, "https://example.org/proxy/v1");
        }
        for body in [r#"{"models":[" whisper-1 ","whisper-1"]}"#,r#"[{"id":"whisper-1"}]"#] {
            assert_eq!(parse_voice_models(Provider::Compatible, body.as_bytes()).unwrap(), ["whisper-1"]);
        }
        assert!(parse_voice_models(Provider::Compatible, br#"{"data":[{"id":" "}]}"#).is_err());
        let ali = json!({"choices":[{"message":{"content":[{"type":"text","text":"早"},{"type":"text","text":"安"}]}}]});
        assert_eq!(transcript(Provider::Ali, &ali).unwrap(), "早安");
        assert_eq!(transcript(Provider::Volcano, &json!({"result":{"text":" 听到 "}})).unwrap(), "听到");
        assert!(transcript(Provider::DeepSeek, &json!({"error":{},"text":"not speech"})).is_err());
    }

    #[test]
    fn streaming_wav_is_finalized_but_damaged_audio_and_json_are_not_played() {
        let wav = pcm_wav(&[1,2,3,4]).unwrap();
        let mut stream = wav.clone();
        stream[4..8].fill(255);
        stream[40..44].fill(255);
        assert_eq!(decode_speech(Provider::Compatible,stream).unwrap(),wav);
        assert!(decode_speech(Provider::Compatible,wav[..46].to_vec()).is_err());
        assert!(decode_speech(Provider::Compatible,b"RIFF0000WAVE".to_vec()).is_err());
        assert!(decode_speech(Provider::DeepSeek,br#"{"error":"no"}"#.to_vec()).is_err());
    }

    #[test]
    fn native_requests_keep_their_origin_and_auth() {
        for (host, path, auth) in [
            (
                "dashscope.aliyuncs.com",
                "/api/v1/services/aigc/multimodal-generation/generation",
                "authorization",
            ),
            (
                "openspeech.bytedance.com",
                "/api/v3/tts/unidirectional/sse",
                "x-api-key",
            ),
            (
                "api.elevenlabs.io",
                "/v1/text-to-speech/voice",
                "xi-api-key",
            ),
            ("api.minimaxi.com", "/v1/t2a_v2", "authorization"),
            (
                "api.deepseek.com.example.org",
                "/v1/audio/speech",
                "authorization",
            ),
        ] {
            let service = Service::new(format!("https://{host}"), "fixture".into()).unwrap();
            let request = synthesis_request(&service, "model", "voice", 1.0, "hi")
                .unwrap()
                .build()
                .unwrap();
            assert_eq!(request.url().host_str(), Some(host));
            assert_eq!(request.url().path(), path);
            assert!(request.headers().contains_key(auth));
            assert_eq!(
                request.headers().contains_key("authorization"),
                auth == "authorization"
            );
        }
    }
    #[test]
    fn pcm_frames_require_terminal_success_and_even_samples() {
        for (ali, data, done) in [
            (
                true,
                "data: {\"output\":{\"audio\":{\"data\":\"AQI=\"}}}",
                "data: {\"output\":{\"finish_reason\":\"stop\"}}",
            ),
            (
                false,
                "{\"code\":0,\"data\":\"AQI=\"}",
                "{\"code\":20000000}",
            ),
        ] {
            assert!(frames(data.as_bytes(), ali).is_err());
            let wav = frames(format!("{data}\n{data}\n{done}\n").as_bytes(), ali).unwrap();
            assert_eq!(&wav[44..], &[1, 2, 1, 2]);
            assert_eq!(&wav[24..28], &24000u32.to_le_bytes());
        }
        assert!(pcm_wav(&[0]).is_err());
    }
    #[tokio::test]
    async fn speech_and_recognition_share_one_endpoint_without_a_catalog_request() {
        use tokio::{
            io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
            net::TcpListener,
        };
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", server.local_addr().unwrap());
        let worker = tokio::spawn(async move {
            for (route, response) in [
                ("speech", pcm_wav(&[1,2]).unwrap()),
                ("transcriptions", r#"{"text":" 早安 "}"#.as_bytes().to_vec()),
            ] {
                let mut socket = BufReader::new(server.accept().await.unwrap().0);
                let mut header = String::new();
                while !header.ends_with("\r\n\r\n") {
                    assert_ne!(socket.read_line(&mut header).await.unwrap(), 0);
                }
                assert!(header.starts_with(&format!("POST /v1/audio/{route} ")));
                let lower = header.to_ascii_lowercase();
                assert!(lower.contains("authorization: bearer fixture"));
                let length = lower
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                let mut body = vec![0; length];
                socket.read_exact(&mut body).await.unwrap();
                if route == "speech" {
                    let data: Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(
                        data,
                        json!({"input":"早安","model":"speak","voice":"soft","speed":1.25,"response_format":"wav"})
                    );
                } else {
                    let form = String::from_utf8_lossy(&body);
                    assert!(
                        lower.contains("multipart/form-data; boundary=")
                            && form.contains("\r\n\r\nlisten\r\n")
                            && form.contains("RIFF") && form.contains("WAVE")
                    );
                }
                socket.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",response.len()).as_bytes()).await.unwrap();
                socket.get_mut().write_all(&response).await.unwrap();
            }
        });
        let wav = synthesize_voice(
            base.clone(),
            "fixture".into(),
            "speak".into(),
            "soft".into(),
            1.25,
            "早安".into(),
        )
        .await
        .unwrap();
        assert_eq!(
            transcribe_voice(base, "fixture".into(), "listen".into(), wav)
                .await
                .unwrap(),
            "早安"
        );
        worker.await.unwrap();
    }
}
