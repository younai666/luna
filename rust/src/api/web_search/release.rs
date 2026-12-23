//! Keep the product name separate from the requested release and the engine's locale.
use super::{contains_subject, FailureKind, Instant, SearchEngine, WebSearchHit, APP_UA};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Release {
    pub(super) entity: String,
    models: bool,
}

impl Release {
    pub(crate) fn new(entity: &str, request: &str) -> Self {
        Self {
            entity: entity.to_owned(),
            models: request.contains("模型") || request.to_ascii_lowercase().contains(" model"),
        }
    }

    pub(super) fn waves(&self, refresh: bool) -> Vec<&'static [SearchEngine]> {
        use SearchEngine::*;
        // Fixed publisher URLs need no user text. Follow up with web engines on
        // a miss or when asked to refresh and cross-check.
        let primary: &'static [SearchEngine] =
            match (self.entity.to_ascii_lowercase().as_str(), self.models) {
                ("gpt" | "openai" | "openai gpt", true) => &[OpenAiModels],
                ("claude" | "anthropic" | "anthropic claude", true) => &[ClaudeModels],
                ("gemini" | "google gemini", true) => &[GeminiModels],
                ("deepseek", true) => &[DeepSeekModels],
                ("rust", false) => &[RustStable],
                (_, false) if self.is_game() => &[RustGameNews],
                ("linux", false) => &[LinuxStable],
                ("python", false) => &[PythonStable],
                ("flutter", false) => &[FlutterStable],
                ("dart", false) => &[DartStable],
                _ => &[DuckDuckGoLite, BingCn, BraveHtml],
            };
        let secondary: &'static [SearchEngine] = if refresh {
            &[GoogleNewsRss, SogouHtml, BingNews]
        } else {
            &[BingNews, Baidu, GoogleNewsRss]
        };
        let web: &'static [SearchEngine] = &[DuckDuckGoLite, BingCn, BraveHtml];
        if primary == web {
            vec![web, secondary]
        } else if refresh {
            vec![primary, secondary, web]
        } else {
            vec![primary, web, secondary]
        }
    }

    pub(super) fn terms(&self, engine: SearchEngine, refresh: bool) -> String {
        use SearchEngine::*;
        let chinese = matches!(engine, BingCn | Baidu | SogouHtml);
        let name = &self.entity;
        if self.is_game() {
            return "Rust game update site:rust.facepunch.com".into();
        }
        let terms = match (self.models, chinese, refresh) {
            (true, true, false) => "最新模型 官方发布",
            (true, true, true) => "模型 更新日志 最新上线",
            (true, false, false) => "latest model official release",
            (true, false, true) => "new model announcements changelog",
            (false, true, false) => "最新稳定版 发布日期",
            (false, true, true) => "正式版 更新日志",
            (false, false, false) => "latest stable release version",
            (false, false, true) => "stable release notes changelog",
        };
        format!("{name} {terms}")
    }

    fn is_game(&self) -> bool {
        matches!(
            self.entity.to_ascii_lowercase().as_str(),
            "rust 游戏" | "rust游戏" | "rust game"
        )
    }

    pub(super) fn matches(&self, hit: &WebSearchHit) -> bool {
        if self.is_game() {
            return hit.url.starts_with("https://rust.facepunch.com/news/");
        }
        let text = format!("{} {}", hit.title, hit.snippet).to_ascii_lowercase();
        if !contains_subject(&text, &self.entity) {
            return false;
        }
        let cues: &[&str] = if self.models {
            &["model", "模型", "发布", "introducing", "launch", "release"]
        } else {
            &[
                "version",
                "release",
                "stable",
                "changelog",
                "announcing",
                "版本",
                "发布",
                "稳定版",
                "更新日志",
            ]
        };
        let title = hit.title.to_ascii_lowercase();
        cues.iter().any(|cue| title.contains(cue))
            || text.split_whitespace().any(|word| {
                contains_subject(word, &self.entity)
                    && word.contains('-')
                    && word.bytes().any(|ch| ch.is_ascii_digit())
            })
    }
}

pub(super) async fn fetch(
    engine: SearchEngine,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    use SearchEngine::*;
    let url = match engine {
        OpenAiModels => "https://developers.openai.com/api/docs/guides/latest-model.md",
        ClaudeModels => "https://platform.claude.com/docs/en/models/overview.md",
        RustStable => "https://static.rust-lang.org/dist/channel-rust-stable.toml",
        RustGameNews => "https://rust.facepunch.com/rss/news",
        LinuxStable => "https://www.kernel.org/releases.json",
        FlutterStable => {
            "https://storage.googleapis.com/flutter_infra_release/releases/releases_linux.json"
        }
        DartStable => {
            "https://storage.googleapis.com/dart-archive/channels/stable/release/latest/VERSION"
        }
        PythonStable => {
            "https://www.python.org/api/v2/downloads/release/?is_published=true&pre_release=false"
        }
        GeminiModels => "https://aistudio.google.com/docs/latest-model",
        DeepSeekModels => "https://api-docs.deepseek.com/quick_start/pricing/",
        _ => unreachable!("not a release source"),
    };
    // The stable channel manifest also enumerates every target after the Rust package header.
    let body = if engine == RustStable {
        super::fetch_text(url, APP_UA, deadline, 128 * 1024, false).await?
    } else {
        super::fetch_bounded_text(url, APP_UA, deadline).await?
    };
    if engine == RustGameNews {
        let mut news = super::parse_rss_items(&body, "official_news", 4);
        news.retain(|hit| {
            hit.url.starts_with("https://rust.facepunch.com/news/")
                && hit.pub_date.is_some()
                && !hit.snippet.is_empty()
        });
        if news.is_empty() {
            return Err(FailureKind::SilentEmpty);
        }
        return Ok(news);
    }
    parse(engine, url, &body)
        .map(|hit| vec![hit])
        .ok_or(FailureKind::SilentEmpty)
}

fn parse(engine: SearchEngine, url: &str, body: &str) -> Option<WebSearchHit> {
    use SearchEngine::*;
    let (title, snippet, pub_date) = match engine {
        OpenAiModels => {
            let header = body.strip_prefix("---")?.split_once("\n---")?.0;
            let model = header
                .split_once("latestModelInfo:")?
                .1
                .lines()
                .find_map(|line| line.trim().strip_prefix("model: "))?
                .trim();
            if !model.starts_with("gpt-")
                || !model.bytes().any(|c| c.is_ascii_digit())
                || !model
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c))
            {
                return None;
            }
            (format!("OpenAI API — latest GPT model: {model}"),
             format!("OpenAI API 最新模型指南标注的模型 ID 为 {model}。仅适用于 API 指南，不能据此推断 ChatGPT 默认模型或发布日。"), None)
        }
        ClaudeModels => {
            let section = body.split_once("## Latest models")?.1.trim_start();
            let paragraph = section.split("\n\n").next()?.trim();
            if !paragraph.contains("[Claude ")
                || !paragraph.contains("https://platform.claude.com/docs/")
            {
                return None;
            }
            (
                "Anthropic — latest Claude models".into(),
                paragraph.chars().take(1000).collect(),
                None,
            )
        }
        GeminiModels => {
            let section = body.split_once("# Latest Gemini models")?.1;
            let ids: Vec<_> = section
                .lines()
                .filter_map(|line| {
                    line.split_once("*Model ID* ")?
                        .1
                        .trim()
                        .strip_prefix('`')?
                        .split_once('`')
                        .map(|v| v.0)
                })
                .filter(|id| {
                    id.starts_with("gemini-")
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                })
                .take(8)
                .collect();
            if ids.is_empty() {
                return None;
            }
            ("Google — latest Gemini models".into(),format!("Google 最新模型对照页列出的部分 Gemini 模型 ID 为 {}。列表顺序不代表发布日期。",ids.join("、")),None)
        }
        DeepSeekModels => {
            let row = body
                .split_once("MODEL VERSION</td>")?
                .1
                .split_once("</tr>")?
                .0;
            let versions = row
                .split("<td>")
                .skip(1)
                .filter_map(|v| v.split_once("</td>").map(|v| v.0))
                .filter(|v| {
                    v.starts_with("DeepSeek-")
                        && v.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                })
                .collect::<Vec<_>>();
            if versions.is_empty() {
                return None;
            }
            (
                "DeepSeek API model versions".into(),
                format!(
                    "DeepSeek 官方列出的 API 模型版本为 {}，不同系列并行提供。",
                    versions.join("、")
                ),
                None,
            )
        }
        PythonStable | DartStable | FlutterStable | LinuxStable => {
            let doc: serde_json::Value = serde_json::from_str(body).ok()?;
            let (name, version, date) = match engine {
                FlutterStable => {
                    let hash = doc["current_release"]["stable"].as_str()?;
                    let item = doc["releases"]
                        .as_array()?
                        .iter()
                        .find(|item| item["channel"] == "stable" && item["hash"] == hash)?;
                    (
                        "Flutter",
                        item["version"].as_str()?,
                        item["release_date"].as_str()?,
                    )
                }
                DartStable => ("Dart", doc["version"].as_str()?, doc["date"].as_str()?),
                PythonStable => {
                    let item = doc.as_array()?.iter().find(|item| {
                        item["is_latest"] == true
                            && item["is_published"] == true
                            && item["pre_release"] == false
                            && item["version"] == 3
                            && item["name"]
                                .as_str()
                                .is_some_and(|s| s.starts_with("Python 3."))
                    })?;
                    (
                        "Python",
                        item["name"].as_str()?.strip_prefix("Python ")?,
                        item["release_date"].as_str()?,
                    )
                }
                LinuxStable => {
                    let item = doc["releases"]
                        .as_array()?
                        .iter()
                        .find(|item| item["moniker"] == "stable")?;
                    (
                        "Linux kernel",
                        item["version"].as_str()?,
                        item["released"]["isodate"].as_str()?,
                    )
                }
                _ => unreachable!(),
            };
            stable(name, version, date)?
        }
        RustStable => {
            let date = body
                .lines()
                .find_map(|l| l.strip_prefix("date = \""))?
                .strip_suffix('"')?;
            let version = body
                .split_once("[pkg.rust]")?
                .1
                .trim_start()
                .strip_prefix("version = \"")?
                .split_once(' ')?
                .0;
            stable("Rust", version, date)?
        }
        _ => return None,
    };
    Some(WebSearchHit {
        title,
        snippet,
        pub_date,
        url: url.into(),
        source: "official_release",
    })
}

fn stable(name: &str, version: &str, date: &str) -> Option<(String, String, Option<String>)> {
    let date = chrono::NaiveDate::parse_from_str(date.get(..10)?, "%Y-%m-%d").ok()?;
    if !(2..=3).contains(&version.split('.').count())
        || !version.split('.').all(|n| n.parse::<u32>().is_ok())
    {
        return None;
    }
    Some((
        format!("{name} stable {version}"),
        format!("{name} 官方稳定版清单列出 {version}，日期 {date}。"),
        Some(date.to_string()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use SearchEngine::*;

    #[test]
    fn official_metadata_is_scoped_to_its_product_and_section() {
        let doc = "---\nlatestModelInfo:\n  model: gpt-123-test\n---\nmodel: gpt-999\n";
        let hit = parse(OpenAiModels, "https://example.org", doc).unwrap();
        assert!(hit.title.contains("gpt-123-test"));
        assert!(!hit.title.contains("999"));
        for bad in [
            "gpt-123",
            "---\nmodel: gpt-123\n---",
            "---\nlatestModelInfo:\n  model: gpt-1 <tag>\n---",
        ] {
            assert!(parse(OpenAiModels, "", bad).is_none());
        }
        assert_eq!(
            Release::new("gPt", "最新模型").waves(false)[0],
            &[OpenAiModels]
        );
        assert!(!Release::new("ChatGPT", "最新模型").waves(false)[0].contains(&OpenAiModels));
        assert!(!Release::new("Rust", "最新模型").waves(false)[0].contains(&RustStable));
    }

    #[test]
    fn stable_releases_do_not_depend_on_row_order_or_a_prerelease() {
        for (source, doc) in [
            (LinuxStable, r#"{"releases":[{"moniker":"mainline","version":"9.0-rc1"},{"moniker":"stable","version":"1.2.3","released":{"isodate":"2025-02-01"}}]}"#),
            (FlutterStable, r#"{"current_release":{"stable":"a"},"releases":[{"channel":"stable","hash":"b","version":"8.9.9"},{"channel":"stable","hash":"a","version":"1.2.3","release_date":"2025-02-01T00:00:00Z"}]}"#),
            (RustStable, "date = \"2025-02-01\"\n[pkg.cargo]\nversion = \"9.0.0 (x)\"\n[pkg.rust]\nversion = \"1.2.3 (y)\""),
            (DartStable, r#"{"version":"1.2.3","date":"2025-02-01"}"#),
        ] {
            let hit = parse(source, "", doc).unwrap();
            assert!(hit.title.ends_with("1.2.3"));
            assert_eq!(hit.pub_date.as_deref(), Some("2025-02-01"));
            assert!(parse(source, "", "unavailable").is_none());
        }
        let python = r#"[{"name":"Python 2.7","is_latest":true,"version":2},{"name":"Python 3.99.0","version":3,"is_latest":true,"pre_release":false,"is_published":true,"release_date":"2025-02-01"}]"#;
        assert!(parse(PythonStable, "", python)
            .unwrap()
            .title
            .ends_with("3.99.0"));
        assert!(parse(PythonStable, "", &python.replace("false", "true")).is_none());
        assert!(stable("SDK", "1.2-rc1", "2025-02-01").is_none());
    }
}
