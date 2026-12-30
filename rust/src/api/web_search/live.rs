use super::*;
use crate::api::chat_completion::ChatTurnInput;
use crate::chat_time::{parse_date_fmt, SignedDuration};

async fn live_lookup(text: &str) -> Vec<WebSearchHit> {
    let start = Instant::now();
    let turns = [ChatTurnInput {
        role: "user".into(),
        content: text.into(),
        images: Vec::new(),
        message_times: None,
        reply_quotes: None,
        reply_targets: None,
        bubbles: None,
    }];
    let query = crate::api::chat_completion::query_for_live_test(&turns)
        .unwrap_or_else(|| panic!("chat did not plan a live lookup for {text:?}"));
    let hits = search_web_silently(&query).await;
    println!(
        "case {text:?} query={:?}: {} hits in {} ms",
        query.keywords,
        hits.len(),
        start.elapsed().as_millis()
    );
    for hit in hits.iter().take(6) {
        println!(
            "  {} {:?} {} | {} | {}",
            hit.source,
            hit.pub_date,
            hit.title,
            hit.snippet.chars().take(210).collect::<String>(),
            hit.url
        );
    }
    assert!(!hits.is_empty(), "no live evidence for {text:?}");
    hits
}

fn words_in_hits(hits: &[WebSearchHit]) -> String {
    hits.iter()
        .map(|hit| format!("{} {}", hit.title, hit.snippet))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[tokio::test]
#[ignore = "Real public weather lookup for a city-only request"]
async fn live_routing_city_weather() {
    let hits = live_lookup("东京今天天气怎么样？").await;
    let forecast = &hits[0];
    assert!(matches!(forecast.source, "open_meteo" | "wttr_in"));
    assert!(forecast.title.starts_with("东京未来"));
    if forecast.source == "open_meteo" {
        assert!(forecast.snippet.starts_with("Asia/Tokyo "));
    }
    assert!(forecast.snippet.contains("降水"));
}

#[tokio::test]
#[ignore = "Real public web search for a general historical query"]
async fn live_routing_general_search() {
    let hits = live_lookup("Search for Boustrophedon ancient writing direction").await;
    let text = words_in_hits(&hits);
    assert!(text.contains("boustrophedon"));
    assert!(["right-to-left", "alternating", "opposite direction", "ox"]
        .iter()
        .any(|word| text.contains(word)));
}

#[tokio::test]
#[ignore = "Real public network acceptance with geographic, meaning/origin, news and technical evidence assertions"]
async fn live_free_search_acceptance() {
    reset_engine_health_for_test();
    for (question, expected_place) in [
        ("无锡惠山区新街家园未来24小时天气", "无锡"),
        ("四川省成都市新都区桂湖街道未来24小时天气", "新都"),
    ] {
        let hits = live_lookup(question).await;
        let weather = &hits[0];
        assert_eq!(weather.source, "open_meteo");
        assert!(weather.title.contains(expected_place) && !weather.title.contains("北京"));
        assert!(weather
            .url
            .starts_with("https://api.open-meteo.com/v1/forecast?"));
        assert!(!weather.url.contains("新街家园") && !weather.title.contains("桂湖街道"));
        let days: Vec<_> = weather.snippet.lines().skip(1).collect();
        assert_eq!(days.len(), 24);
        assert!(days.iter().all(|row| {
            let fields: Vec<_> = row.split_whitespace().collect();
            fields.len() == 6
                && fields[1].ends_with(":00")
                && fields[2]
                    .strip_suffix('℃')
                    .is_some_and(|temp| temp.parse::<f64>().is_ok())
                && fields[4]
                    .strip_suffix("mm")
                    .is_some_and(|rain| rain.parse::<f64>().is_ok())
        }));
    }
    for (question, meaning, origin) in [
        (
            "爱你老己是什么梗？",
            &["爱自己", "自我关怀", "善待自己"][..],
            &["英雄联盟", "腕豪"][..],
        ),
        (
            "冷崩一冷崩是什么梗？",
            &["窝囊", "半生", "东北伤痕"][..],
            &["抖音", "弗雷尔卓德", "东北神曲"][..],
        ),
    ] {
        let hits = live_lookup(question).await;
        let combined = words_in_hits(&hits);
        assert!(
            meaning.iter().any(|word| combined.contains(word)),
            "meaning missing for {question}"
        );
        assert!(
            origin.iter().any(|word| combined.contains(word)),
            "origin missing for {question}"
        );
        assert!(hits.iter().any(|hit| hit.snippet.chars().count() >= 48));
    }
    let news = live_lookup("近期外网 Anthropic AI 热点新闻").await;
    let today = parse_date_fmt("%Y-%m-%d", &current_date_ymd()).unwrap();
    let recent: Vec<_> = news
        .iter()
        .filter(|hit| {
            matches!(hit.source, "bing_news" | "google_news" | "hacker_news")
                && hit
                    .pub_date
                    .as_deref()
                    .and_then(|date| parse_date_fmt("%Y-%m-%d", date))
                    .is_some_and(|date| {
                        let start = today.checked_sub(SignedDuration::from_hours(21 * 24)).unwrap();
                        (start..=today).contains(&date)
                    })
                && hit.title.to_ascii_lowercase().contains("anthropic")
        })
        .collect();
    assert!(recent.len() >= 2 && recent.iter().any(|hit| hit.snippet.chars().count() >= 65));

    let historical = live_lookup("Search for Boustrophedon ancient writing direction").await;
    let historical = words_in_hits(&historical);
    assert!(
        historical.contains("boustrophedon")
            && ["right-to-left", "alternating", "opposite direction", "ox"]
                .iter()
                .any(|word| historical.contains(word))
    );
    let technical = live_lookup("Search for Raft distributed consensus paper").await;
    let technical = words_in_hits(&technical);
    assert!(
        technical.contains("raft")
            && technical.contains("consensus")
            && ["election", "replication", "protocol", "paxos"]
                .iter()
                .any(|word| technical.contains(word))
    );
}

#[tokio::test]
#[ignore = "Measures individual engines against real public endpoints without affecting routing"]
async fn live_free_search_engine_timings() {
    use SearchEngine::*;
    for (engine, keywords) in [
        (BingCn, "冷崩一冷崩"),
        (Baidu, "爱你老己"),
        (BingNewsZh, "爱你老己"),
        (BingNewsZh, "冷崩一冷崩"),
        (BingNews, "recent Anthropic AI news"),
        (GoogleNewsRss, "recent Anthropic AI news"),
        (HackerNews, "recent Anthropic AI news"),
        (DuckDuckGoLite, "Boustrophedon ancient writing direction"),
        (ChineseReference, "福格行为模型"),
        (WikipediaApi, "Boustrophedon"),
        (Arxiv, "Raft distributed consensus"),
        (BilibiliJson, "八股鱼"),
        (So360Html, "冷崩一冷崩"),
        (YahooJpHtml, "京都 紅葉 見頃"),
    ] {
        let query = SearchQuery {
            keywords: keywords.into(),
            release: None,
            exact_subject: None,
            platform: None,
            refresh: true,
        };
        let start = Instant::now();
        let result = run_single_engine(engine, &query, start + SEARCH_REQUEST_BUDGET).await;
        match result {
            Ok((parsed, hits)) => println!(
                "engine {engine:?} {keywords:?}: {} admitted in {} ms, parsed={parsed}, first={:?}",
                hits.len(),
                start.elapsed().as_millis(),
                hits.first().map(|hit| hit.title.as_str())
            ),
            Err(error) => println!(
                "engine {engine:?} {keywords:?}: {error:?} in {} ms",
                start.elapsed().as_millis()
            ),
        }
    }
}

#[tokio::test]
#[ignore = "Real public network acceptance for expanded no-key sources"]
async fn live_free_search_expanded_sources() {
    reset_engine_health_for_test();
    let cases = [
        "萌娘百科 初音未来",
        "GitHub rust-lang/rust 最新 release",
        "PyPI requests 最新版本",
        "npm vue 最新版本",
        "crates.io serde 最新版本",
        "美元兑日元汇率",
        "Wikipedia Ada Lovelace",
    ];
    let mut completed = 0;
    for case in cases {
        let hits = live_lookup(case).await;
        if hits.iter().any(|hit| {
            matches!(
                hit.source,
                "moe_wiki"
                    | "wikipedia_summary"
                    | "github_releases"
                    | "pypi"
                    | "npm"
                    | "crates_io"
                    | "frankfurter"
            )
        }) {
            completed += 1;
        }
    }
    assert_eq!(completed, cases.len());
    for (engine, keywords) in [
        (
            SearchEngine::Gdelt,
            "recent international news climate change",
        ),
        (SearchEngine::Reddit, "Reddit rustlang"),
    ] {
        let query = SearchQuery {
            keywords: keywords.into(),
            release: None,
            exact_subject: None,
            platform: None,
            refresh: true,
        };
        let started = Instant::now();
        let outcome = run_single_engine(engine, &query, started + SEARCH_REQUEST_BUDGET).await;
        println!(
            "{engine:?} returned {:?} in {} ms",
            outcome.map(|(_, hits)| hits.len()),
            started.elapsed().as_millis()
        );
    }
}

#[tokio::test]
#[ignore = "Real public evidence for a recent internet meme"]
async fn live_w1_meme_context() {
    reset_engine_health_for_test();
    let hits = live_lookup("最近火起来的奶蛙是什么梗？").await;
    let text = words_in_hits(&hits);
    assert!(text.contains("奶蛙"));
    assert!(["商标", "二创", "创作者", "涂鸦", "表情包"]
        .iter()
        .any(|clue| text.contains(clue)));
    assert!(hits.iter().any(|hit| hit.snippet.chars().count() >= 45));
}

#[tokio::test]
#[ignore = "Real Bilibili video search for a narrow topic"]
async fn live_w1_bilibili_niche() {
    reset_engine_health_for_test();
    let hits = live_lookup("B站搜八股鱼").await;
    assert!(hits.iter().any(|hit| {
        contains_subject(&hit.title, "八股鱼")
            && hit.source == "bilibili_json"
            && hit.pub_date.is_some()
    }));
    assert!(hits.iter().all(|hit| {
        public_result_url(&hit.url).is_some_and(|url| {
            ranking::social_content_key(&url)
                .is_some_and(|(platform, _)| platform == SocialPlatform::Bilibili)
        })
    }));
}

#[tokio::test]
#[ignore = "Real Chinese news will vary throughout the day"]
async fn live_w1_chinese_news_today() {
    reset_engine_health_for_test();
    let today = current_date_ymd();
    let hits = live_lookup("帮我查今天中国的热点新闻").await;
    assert!(
        hits.iter().any(|hit| {
            matches!(hit.source, "bing_news_zh" | "google_news_rss_zh")
                && hit.pub_date.as_deref() == Some(today.as_str())
                && contains_cjk(&hit.title)
        }),
        "No Chinese news feed result published on {today}"
    );
}

#[tokio::test]
#[ignore = "Real Baidu SERP containing paid placements"]
async fn live_w1_baidu_ad_filter() {
    let mut observations = Vec::new();
    for query in ["上海搬家公司", "北京搬家公司", "深圳家庭装修报价"] {
        let mut url = Url::parse("https://www.baidu.com/s").unwrap();
        url.query_pairs_mut()
            .extend_pairs([("wd", query), ("rn", "10"), ("ie", "utf-8")]);
        let body = match transport::fetch_text(
            url.as_str(),
            transport::BROWSER_UA,
            Instant::now() + SEARCH_REQUEST_BUDGET,
            transport::MAX_BAIDU_BODY_BYTES,
            false,
        )
        .await
        {
            Ok(body) => body,
            Err(error) => {
                observations.push(format!("{query}: {error:?}"));
                continue;
            }
        };
        let body_has_ads = body.contains(">广告<")
            && ["data-tuiguang", "ec-tuiguang", "ec_tuiguang"]
                .into_iter()
                .any(|marker| body.contains(marker));
        if !body_has_ads {
            observations.push(format!(
                "{query}: {} bytes with no recognizable paid placements",
                body.len()
            ));
            continue;
        }
        let hits = parse_baidu_html(&body, CANDIDATES_PER_SOURCE);
        println!(
            "Baidu {query:?}: {} organic candidates from {} bytes with paid placements",
            hits.len(),
            body.len()
        );
        assert!(!hits.is_empty(), "No organic items remained");
        assert!(hits.iter().all(|hit| {
            !hit.url.contains("eclick.baidu.com")
                && !hit.url.contains("cpro.baidu.com")
                && !hit.url.contains("recommend_list.baidu.com")
                && !hit.title.contains("百度推广")
        }));
        return;
    }
    panic!("No readable live Baidu page with paid placements: {observations:?}");
}

#[tokio::test]
#[ignore = "Real article retrieval with DNS and redirect guards enabled"]
async fn live_w1_public_url() {
    reset_engine_health_for_test();
    let url = public_article_url("https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html")
        .expect("a public Rust Book chapter should be allowed");
    let started = Instant::now();
    let hits = read_url_silently(&url).await;
    for hit in &hits {
        println!(
            "URL source={} title={:?}, {} chars in {} ms",
            hit.source,
            hit.title,
            hit.snippet.chars().count(),
            started.elapsed().as_millis()
        );
    }
    let text = words_in_hits(&hits);
    assert!(
        text.contains("ownership") && text.contains("memory"),
        "The article's body was not available"
    );
}

#[tokio::test]
#[ignore = "Real Jina Reader fallback from a public page with no local article body"]
async fn live_w1_public_url_reader() {
    reset_engine_health_for_test();
    let url = public_article_url("https://www.threads.com/@nasa")
        .expect("the public NASA profile should be allowed");
    let started = Instant::now();
    let hits = read_url_silently(&url).await;
    for hit in &hits {
        println!(
            "URL source={} title={:?}, {} chars in {} ms",
            hit.source,
            hit.title,
            hit.snippet.chars().count(),
            started.elapsed().as_millis()
        );
    }
    assert!(
        hits.iter().any(|hit| {
            hit.source == "jina_reader"
                && format!("{} {}", hit.title, hit.snippet).contains("NASA")
                && hit.snippet.chars().count() > 85
        }),
        "The public profile did not produce a usable Jina Reader fallback"
    );
}

#[tokio::test]
#[ignore = "Diagnostic probes use external public search engines"]
async fn live_w1_engine_health() {
    use SearchEngine::*;
    let mut unavailable = Vec::new();
    for (engine, keywords, core) in [
        (BraveHtml, "Rust release notes", false),
        (BilibiliJson, "花灯", true),
        (SogouHtml, "花灯", false),
        (BingNewsZh, "中国地震台网", true),
        (GoogleNewsRssZh, "中国地震台网", true),
    ] {
        let query = SearchQuery {
            keywords: keywords.into(),
            release: None,
            exact_subject: None,
            platform: None,
            refresh: true,
        };
        let started = Instant::now();
        let outcome = run_single_engine(engine, &query, started + SEARCH_REQUEST_BUDGET).await;
        match &outcome {
            Ok((parsed, hits)) => println!(
                "{engine:?}: {} admitted in {} ms, parsed={parsed}, first={:?}",
                hits.len(),
                started.elapsed().as_millis(),
                hits.first().map(|hit| (&hit.title, &hit.pub_date))
            ),
            Err(kind) => println!(
                "{engine:?}: {kind:?} in {} ms",
                started.elapsed().as_millis()
            ),
        }
        if core && !outcome.is_ok_and(|(_, hits)| !hits.is_empty()) {
            unavailable.push(engine);
        }
    }
    assert!(
        unavailable.is_empty(),
        "Core engines unavailable: {unavailable:?}"
    );
}

#[tokio::test]
#[ignore = "Uses public model metadata and paper indexes"]
async fn live_official_model_and_research_paper() {
    let hits = live_lookup("搜索gpt的最新模型").await;
    assert_eq!(hits[0].source, "official_release");
    assert!(hits[0].url.starts_with("https://developers.openai.com/"));
    assert!(hits[0].title.contains("gpt-"));
    let papers = live_lookup("搜索 大语言模型 KV cache 量化 KIVI 论文").await;
    assert!(papers
        .iter()
        .any(|paper| paper.url.ends_with("/2402.02750") && paper.title.contains("KIVI")));
}
