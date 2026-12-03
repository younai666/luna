use super::*;
use crate::api::chat_completion::ChatTurnInput;
use chrono::{Duration as CalendarDuration, NaiveDate};

async fn live_lookup(text: &str) -> Vec<WebSearchHit> {
    let start = Instant::now();
    let turns = [ChatTurnInput {
        role: "user".into(),
        content: text.into(),
        images: Vec::new(),
        message_times: None,
        reply_quotes: None,
        reply_targets: None,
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
    let today = NaiveDate::parse_from_str(&current_date_ymd(), "%Y-%m-%d").unwrap();
    let recent: Vec<_> = news
        .iter()
        .filter(|hit| {
            matches!(hit.source, "bing_news" | "google_news" | "hacker_news")
                && hit
                    .pub_date
                    .as_deref()
                    .and_then(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
                    .is_some_and(|date| {
                        (today - CalendarDuration::days(21)..=today).contains(&date)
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
        (BingNews, "recent Anthropic AI news"),
        (GoogleNewsRss, "recent Anthropic AI news"),
        (HackerNews, "recent Anthropic AI news"),
        (DuckDuckGoLite, "Boustrophedon ancient writing direction"),
        (ChineseReference, "福格行为模型"),
        (WikipediaApi, "Boustrophedon"),
        (Arxiv, "Raft distributed consensus"),
        (BilibiliHtml, "八股鱼"),
        (So360Html, "冷崩一冷崩"),
        (YahooJpHtml, "京都 紅葉 見頃"),
    ] {
        let query = SearchQuery {
            keywords: keywords.into(),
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
        (SearchEngine::Gdelt, "recent international news climate change"),
        (SearchEngine::Reddit, "Reddit rustlang"),
    ] {
        let query = SearchQuery { keywords: keywords.into(), exact_subject: None, platform: None, refresh: true };
        let started = Instant::now();
        let outcome = run_single_engine(engine, &query, started + SEARCH_REQUEST_BUDGET).await;
        println!("{engine:?} returned {:?} in {} ms", outcome.map(|(_, hits)| hits.len()), started.elapsed().as_millis());
    }
}
