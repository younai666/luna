use crate::api::web_search::decode_xml_entities;
use crate::provider_endpoint;
use reqwest::header::CONTENT_TYPE;
use serde_json::Value;
use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use url::Url;
use zeroize::Zeroizing;

use super::{ApiProtocol, EndpointValidationDto};

const MAX_URL_BYTES: usize = 512;

pub(crate) const MAX_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) const MAX_ERROR_RESPONSE_BYTES: u64 = 16 * 1024;

pub(super) fn normalize_and_validate_endpoint(
    protocol: ApiProtocol,
    raw_base_url: String,
) -> EndpointValidationDto {
    validate_base_url(protocol, &raw_base_url, false)
}

pub(super) fn validate_base_url(
    protocol: ApiProtocol,
    trimmed: &str,
    image: bool,
) -> EndpointValidationDto {
    if trimmed.is_empty() {
        return invalid_endpoint("请输入 API 地址（例如 https://api.openai.com/v1）");
    }
    if trimmed.len() > MAX_URL_BYTES {
        return invalid_endpoint("API 地址过长（上限 512 字节）");
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return invalid_endpoint("API 地址不能包含空格或换行符");
    }

    if !trimmed.split_once("://").is_some_and(|(scheme, rest)| {
        (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
            && !rest.starts_with('/')
            && !rest.contains('\\')
    }) {
        return invalid_endpoint("API 地址需以 http:// 或 https:// 开头，并包含有效主机名");
    }
    let mut parsed = match Url::parse(trimmed) {
        Ok(u) => u,
        Err(_) => return invalid_endpoint("API 地址格式不正确，请包含 http:// 或 https:// 前缀"),
    };

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return invalid_endpoint("出于安全规范，禁止在 API 地址中内嵌用户名或密码");
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return invalid_endpoint("API 基础地址不应包含查询参数或锚点");
    }

    let Some(host) = parsed.host() else {
        return invalid_endpoint("API 地址缺少有效主机名");
    };
    let is_loopback = match host {
        url::Host::Domain(host) => host.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|ip| ip.is_loopback())
        }
    };

    // Strip known leaf endpoint suffixes if the user pasted a full chat/models URL.
    let mut path = parsed.path().trim_end_matches('/').to_string();
    if image {
        for suffix in ["/images/generations", "/images/edits"] {
            if path.to_ascii_lowercase().ends_with(suffix) {
                path.truncate(path.len() - suffix.len());
                break;
            }
        }
    }
    for suffix in ["/chat/completions", "/responses", "/messages", "/models"] {
        if path.ends_with(suffix) {
            let new_len = path.len() - suffix.len();
            path.truncate(new_len);
            path = path.trim_end_matches('/').to_string();
        }
    }
    parsed.set_path(if path.is_empty() { "" } else { &path });

    let normalized_base = parsed.as_str().trim_end_matches('/').to_string();
    let (models_endpoint, chat_endpoint) =
        resolve_protocol_endpoints(protocol, &normalized_base, &path);

    EndpointValidationDto {
        is_valid: true,
        normalized_base_url: normalized_base,
        models_endpoint,
        chat_endpoint,
        is_loopback,
        error_message: String::new(),
    }
}

fn resolve_protocol_endpoints(
    protocol: ApiProtocol,
    normalized_base: &str,
    clean_path: &str,
) -> (String, String) {
    let prefix = if clean_path.is_empty() {
        let version = if protocol == ApiProtocol::Gemini {
            "v1beta"
        } else {
            "v1"
        };
        format!("{normalized_base}/{version}")
    } else {
        normalized_base.to_owned()
    };
    let chat = match protocol {
        ApiProtocol::OpenAiCompatible => "chat/completions",
        ApiProtocol::Anthropic => "messages",
        ApiProtocol::Gemini => "models/{model}:generateContent",
    };
    (format!("{prefix}/models"), format!("{prefix}/{chat}"))
}

fn invalid_endpoint(msg: &str) -> EndpointValidationDto {
    EndpointValidationDto {
        is_valid: false,
        normalized_base_url: String::new(),
        models_endpoint: String::new(),
        chat_endpoint: String::new(),
        is_loopback: false,
        error_message: msg.to_string(),
    }
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn block_on_http<F>(fut: F) -> F::Output
where
    F: Future + Send,
    F::Output: Send,
{
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let runtime = RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("luna-http")
            .enable_all()
            .build()
            .expect("tokio runtime for HTTP requests")
    });
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|scope| {
            scope
                .spawn(|| runtime.block_on(fut))
                .join()
                .expect("HTTP worker thread panicked")
        })
    } else {
        runtime.block_on(fut)
    }
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn provider_http_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, reqwest::Error>> = OnceLock::new();
    CLIENT
        .get_or_init(|| provider_http_builder(provider_endpoint::ConfiguredEndpointDns).build())
        .as_ref()
        .map_err(|_| "无法初始化网络连接".to_string())
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn image_provider_http_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, reqwest::Error>> = OnceLock::new();
    // Image generation overrides the total deadline to 150 s, so its idle
    // deadline can still expire first while waiting for headers or a body chunk.
    CLIENT
        .get_or_init(|| {
            provider_http_builder(provider_endpoint::ConfiguredEndpointDns)
                .read_timeout(Duration::from_secs(120))
                .build()
        })
        .as_ref()
        .map_err(|_| "无法初始化网络连接".to_string())
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn external_image_http_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, reqwest::Error>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            provider_http_builder(provider_endpoint::ProviderDns)
                .read_timeout(Duration::from_secs(120))
                .build()
        })
        .as_ref()
        .map_err(|_| "无法初始化网络连接".to_string())
}

fn provider_http_builder(dns: impl reqwest::dns::Resolve + 'static) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent("Luna-Android/1.0")
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(dns))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(4)
        .tcp_keepalive(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(90))
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn apply_reqwest_auth_headers(
    req: reqwest::RequestBuilder,
    protocol: ApiProtocol,
    secret: &str,
) -> reqwest::RequestBuilder {
    let req = if protocol == ApiProtocol::Anthropic {
        req.header("anthropic-version", "2023-06-01")
    } else {
        req
    };
    if secret.is_empty() {
        return req;
    }
    match protocol {
        ApiProtocol::OpenAiCompatible => {
            let header = Zeroizing::new(format!("Bearer {secret}"));
            req.header(reqwest::header::AUTHORIZATION, header.as_str())
        }
        ApiProtocol::Anthropic => req.header("x-api-key", secret),
        // Send Gemini API key via header rather than URL query to avoid proxy/log leaks.
        ApiProtocol::Gemini => req.header("x-goog-api-key", secret),
    }
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) async fn read_bounded_bytes(
    resp: &mut reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if resp
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        return Err("size_limit".to_string());
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取响应流失败: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err("size_limit".to_string());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

#[flutter_rust_bridge::frb(ignore)]
pub(super) async fn read_bounded_json_response(
    mut resp: reqwest::Response,
    max_bytes: usize,
    too_large_msg: &str,
) -> Result<Value, String> {
    let buf = read_bounded_bytes(&mut resp, max_bytes)
        .await
        .map_err(|err| {
            if err == "size_limit" {
                too_large_msg.to_string()
            } else {
                err
            }
        })?;
    serde_json::from_slice::<Value>(&buf).map_err(|e| format!("非有效 JSON 响应: {e}"))
}

pub(super) async fn send_status_only(
    req: reqwest::RequestBuilder,
    secret: &str,
) -> Result<u16, (u16, String, String)> {
    let resp = req
        .send()
        .await
        .map_err(|err| classify_reqwest_error(err, secret))?;
    let status = resp.status();
    if status.is_success() {
        Ok(status.as_u16())
    } else {
        Err(read_error_status_response(resp, secret).await)
    }
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) async fn send_json_request(
    req: reqwest::RequestBuilder,
    max_json_bytes: usize,
    secret: &str,
    too_large_msg: &str,
) -> Result<(u16, Result<Value, String>), (u16, String, String)> {
    let resp = req
        .send()
        .await
        .map_err(|err| classify_reqwest_error(err, secret))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(read_error_status_response(resp, secret).await);
    }
    let json = read_bounded_json_response(resp, max_json_bytes, too_large_msg).await;
    Ok((status.as_u16(), json))
}

#[flutter_rust_bridge::frb(ignore)]
pub(super) async fn read_error_status_response(
    mut resp: reqwest::Response,
    secret: &str,
) -> (u16, String, String) {
    let code = resp.status().as_u16();
    let html = is_html_content_type(
        resp.headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
    );
    let body = read_bounded_bytes(&mut resp, MAX_ERROR_RESPONSE_BYTES as usize).await;
    let raw = match &body {
        Ok(bytes) => String::from_utf8_lossy(bytes),
        Err(_) => "".into(),
    };
    let (summary, detail) = upstream_status_message(code, &raw, secret, html);
    (code, summary, detail)
}

#[flutter_rust_bridge::frb(ignore)]
pub(super) fn classify_reqwest_error(err: reqwest::Error, secret: &str) -> (u16, String, String) {
    let raw_msg = redact_secret(&err.to_string(), secret);
    let lower = raw_msg.to_ascii_lowercase();
    let summary = if let Some(message) = provider_endpoint::dns_error_message(&err) {
        message
    } else if err.is_timeout() || lower.contains("timed out") || lower.contains("timeout") {
        "连接超时，请检查网络或代理"
    } else if lower.contains("tls")
        || lower.contains("certificate")
        || lower.contains("rustls")
        || lower.contains("webpki")
    {
        "TLS 证书校验失败，请确认服务端证书有效"
    } else if lower.contains("dns") || lower.contains("resolve") {
        "无法解析 API 域名，请检查网络和代理 DNS"
    } else {
        "网络连接失败"
    };
    (0, summary.to_string(), raw_msg)
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn upstream_status_message(
    code: u16,
    body_snippet: &str,
    secret: &str,
    html: bool,
) -> (String, String) {
    let message = extract_upstream_error_message(body_snippet, html);
    let safe_snippet = truncate_chars(&redact_secret(&message, secret), 180);
    let summary = match code {
        301 | 302 | 307 | 308 => format!("拒绝重定向 (HTTP {code})"),
        400 => format!("请求参数或协议不匹配 (HTTP {code})"),
        401 if secret.is_empty() => "鉴权失败：未提供 API 密钥 (HTTP 401)".to_string(),
        401 => "鉴权失败：API 密钥无效 (HTTP 401)".to_string(),
        403 => "拒绝访问：权限不足或地区受限 (HTTP 403)".to_string(),
        404 => "接口或模型不存在 (HTTP 404)".to_string(),
        429 => "触发限流或配额不足 (HTTP 429)".to_string(),
        500..=599 => format!("上游服务暂时异常 (HTTP {code})"),
        _ => format!("请求失败 (HTTP {code})"),
    };
    let detail = if safe_snippet.is_empty() {
        match code {
            301 | 302 | 307 | 308 => {
                "出于密钥安全未自动跟随重定向，请核对最终的 API 地址".to_string()
            }
            401 if secret.is_empty() => {
                "未向该地址发送 API 密钥（切换新地址时不会复用旧地址密钥），请先输入并保存密钥"
                    .to_string()
            }
            401 => "请检查 API 密钥是否粘贴完整或已过期".to_string(),
            404 => "请检查 API 地址路径（如是否需要 /v1）或所选主模型 ID".to_string(),
            _ => format!("上游返回状态码 HTTP {code}"),
        }
    } else {
        safe_snippet
    };
    (summary, detail)
}

pub(crate) fn is_html_content_type(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|value| value.split(';').next())
        .is_some_and(|mime| {
            let mime = mime.trim();
            mime.eq_ignore_ascii_case("text/html")
                || mime.eq_ignore_ascii_case("application/xhtml+xml")
        })
}

fn extract_upstream_error_message(raw: &str, html: bool) -> std::borrow::Cow<'_, str> {
    let trimmed = raw.trim().trim_start_matches('\u{feff}').trim_start();
    let structured = serde_json::from_str::<Value>(trimmed).ok();
    let message = structured
        .as_ref()
        .and_then(|json| {
            json.get("error")
                .and_then(|error| error.get("message").or(Some(error)))
                .and_then(Value::as_str)
                .or_else(|| json.get("message").and_then(Value::as_str))
                .or_else(|| json.get("detail").and_then(Value::as_str))
                .or_else(|| json.as_str())
        })
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let candidate = message.unwrap_or(trimmed);
    if candidate.contains('<') {
        let lower = candidate.to_ascii_lowercase();
        let html_tags = lower.split('<').skip(1).any(|suffix| {
            let suffix = suffix.strip_prefix('/').unwrap_or(suffix);
            let end = suffix.find(|ch: char| ch.is_ascii_whitespace() || matches!(ch, '>' | '/'));
            matches!(
                &suffix[..end.unwrap_or(suffix.len())],
                "!doctype"
                    | "html"
                    | "head"
                    | "body"
                    | "title"
                    | "meta"
                    | "script"
                    | "style"
                    | "h1"
                    | "h2"
                    | "p"
                    | "div"
                    | "pre"
                    | "span"
                    | "a"
                    | "br"
            ) || suffix.starts_with("!--")
        });
        if html || html_tags {
            return html_error_heading(candidate, &lower, "<title", "</title>")
                .or_else(|| html_error_heading(candidate, &lower, "<h1", "</h1>"))
                .unwrap_or_default()
                .into();
        }
    }
    match message {
        Some(content) => content.to_owned().into(),
        None => trimmed.into(),
    }
}

fn html_error_heading(raw: &str, lower: &str, open: &str, close: &str) -> Option<String> {
    let after_tag_name = lower.match_indices(open).find_map(|(index, tag)| {
        let after = index + tag.len();
        let next = *lower.as_bytes().get(after)?;
        (next == b'>' || next.is_ascii_whitespace()).then_some(after)
    })?;
    let start = after_tag_name + lower[after_tag_name..].find('>')? + 1;
    let end = start + lower[start..].find(close)?;
    let heading = decode_xml_entities(&raw[start..end]);
    if heading.contains(['<', '>']) {
        return None;
    }
    let heading = heading.split_whitespace().collect::<Vec<_>>().join(" ");
    (!heading.is_empty()).then_some(heading)
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn redact_secret(input: &str, secret: &str) -> String {
    if secret.is_empty() || !input.contains(secret) {
        return input.to_string();
    }
    input.replace(secret, "[REDACTED]")
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn elapsed_ms(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}
