use super::*;

#[test]
fn fixed_html_windows_respect_utf8_boundaries() {
    let prefix = "<a href='https://example.org/article' class='result-link'>中文搜索</a> <td class='result-snippet'>结果</td>";
    let html = format!(
        "{}{}{}",
        prefix,
        " ".repeat(3071 - prefix.len()),
        "中文".repeat(100)
    );
    assert!(!html.is_char_boundary(3072));
    let hits = parse_ddg_lite_html(&html, 5);
    assert_eq!(hits[0].title, "中文搜索");
    assert_eq!(hits[0].snippet, "结果");

    let prefix = "res-list><h3>中文标题</h3>";
    let html = format!("{}{}中文", prefix, " ".repeat(4095 - prefix.len()));
    assert!(!html.is_char_boundary(4096));
    assert_eq!(parse_so360_html(&html, 5)[0].title, "中文标题");
}

#[test]
fn parses_rss_bing_html_and_so360_html_cleanly() {
    let rss = r#"<?xml version="1.0" encoding="utf-8" ?>
    <rss version="2.0"><channel>
      <item>
        <title><![CDATA[东京今天天气 &amp; 温度预报]]></title>
        <link>https://example.com/tokyo?a=1&amp;b=2</link>
        <pubDate>Sat, 28 Nov 2026 14:30:00 GMT</pubDate>
        <description>今天东京多云转晴，<b>18&#x2103;</b>，微风舒适。</description>
      </item>
    </channel></rss>"#;

    let hits = parse_rss_items(rss, "bing_cn_rss", 5);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "东京今天天气 & 温度预报");
    assert_eq!(hits[0].pub_date.as_deref(), Some("2026-11-28"));
    assert_eq!(hits[0].snippet, "今天东京多云转晴， 18℃ ，微风舒适。");

    let so360 = r#"<ul><li class="res-list"><h3><a data-mdurl="https://so.example.cn/news/1" href="https://www.so.com/link"><em>东京</em>晴空万里</a></h3><p class="res-desc">今日最高 18 度，适合散步。</p></li></ul>"#;
    let s_hits = parse_so360_html(so360, 5);
    assert_eq!(s_hits.len(), 1);
    assert_eq!(s_hits[0].title, "东京 晴空万里");
    assert_eq!(s_hits[0].url, "https://so.example.cn/news/1");
    assert!(s_hits[0].snippet.contains("18 度"));

    let yjp_html = r#"<div class="sw-Card Algo"><a class="sw-Card__titleInner" href="https://docs.flutter.dev/release"><h3>Flutter 3.50 Release Notes</h3></a><p class="sw-Card__summary">Flutter 3.50.1 is the latest stable release.</p></div>"#;
    let y_hits = parse_yahoojp_html(yjp_html, 5);
    assert_eq!(y_hits.len(), 1);
    assert_eq!(y_hits[0].title, "Flutter 3.50 Release Notes");
    assert!(y_hits[0].snippet.contains("3.50.1"));
    assert_eq!(y_hits[0].url, "https://docs.flutter.dev/release");

    let ddg_html = r#"<tr><td><a href="//duckduckgo.com/l/?uddg=..." class='result-link'>Flutter SDK Archive</a></td></tr><tr><td class='result-snippet'>Latest <b>Flutter</b> stable version is 3.50.1.</td></tr><tr><td><span class='link-text'>docs.flutter.dev/install/archive</span></td></tr>"#;
    let d_hits = parse_ddg_lite_html(ddg_html, 5);
    assert_eq!(d_hits.len(), 1);
    assert_eq!(d_hits[0].title, "Flutter SDK Archive");
    assert!(d_hits[0].snippet.contains("3.50.1"));
    assert_eq!(d_hits[0].url, "https://docs.flutter.dev/install/archive");
}

#[test]
fn coherence_guard_rejects_off_topic_dictionary_hijacks() {
    let mixed = vec![
        WebSearchHit {
            title: "英語「latest」の意味・読み方".to_string(),
            snippet: "latest 最新の意味".to_string(),
            url: "https://ejje.weblio.jp/content/latest".to_string(),
            pub_date: None,
            source: "bing_cn_rss",
        },
        WebSearchHit {
            title: "Flutter 3.47 Decouples UI".to_string(),
            snippet: "Flutter 3.47 stable release announcement.".to_string(),
            url: "https://news.google.com/1".to_string(),
            pub_date: Some("2026-11-26".to_string()),
            source: "google_news",
        },
    ];
    let kept = filter_coherent_hits("latest stable Flutter version", mixed);
    assert_eq!(kept.len(), 1);
    assert!(kept[0].title.contains("Flutter 3.47"));
}

#[test]
fn article_enrichment_keeps_the_exact_subject_and_the_indexed_explanation() {
    let mut hit = sample_hit("网络用语参考", "https://example.org/reference");
    let original = "爱你老己源自游戏中的腕豪台词。";
    hit.snippet = original.into();
    add_article_excerpt(
        &mut hit,
        Some("爱你老己"),
        "这是一个网络用语总览，不涉及所查询的具体概念。".repeat(20),
    );
    assert_eq!(hit.snippet, original);
    let addition = "人们用爱你老己表达自我关照，也会举出日常照顾自己的例子。";
    add_article_excerpt(&mut hit, Some("爱你老己"), addition.repeat(100));
    assert!(hit.snippet.starts_with(original));
    assert!(hit.snippet.contains(addition));
    assert_eq!(hit.snippet.chars().count(), MAX_ARTICLE_CHARS);
}

#[test]
fn short_news_anchors_only_match_whole_words_and_specific_titles_rank_first() {
    let hits = filter_coherent_hits(
        "Anthropic AI",
        vec![
            sample_hit("New mail system", "https://example.org/mail"),
            sample_hit("AI investments", "https://example.org/investing"),
            sample_hit("Anthropic delays new AI model", "https://example.org/model"),
        ],
    );
    assert_eq!(hits.len(), 2);
    assert!(hits[0].title.starts_with("Anthropic"));
}

#[test]
fn exponential_circuit_breaker_handles_hard_walls_soft_errors_and_recovery() {
    let t0 = Instant::now();

    // Hard wall (CAPTCHA/403/429) benches immediately on strike 1!
    mark_engine_outcome(SearchEngine::So360Html, Err(FailureKind::HardWall), t0);
    assert!(!is_engine_ready(
        SearchEngine::So360Html,
        t0 + Duration::from_secs(10)
    ));
    assert!(is_engine_ready(
        SearchEngine::So360Html,
        t0 + Duration::from_secs(BASE_COOLDOWN_SECS + 1)
    ));

    // A second failure within the next recovery cycle doubles cooldown.
    let t1 = t0 + Duration::from_secs(BASE_COOLDOWN_SECS + 2);
    mark_engine_outcome(SearchEngine::So360Html, Err(FailureKind::HardWall), t1);
    assert!(!is_engine_ready(
        SearchEngine::So360Html,
        t1 + Duration::from_secs(BASE_COOLDOWN_SECS + 30)
    ));
    assert!(is_engine_ready(
        SearchEngine::So360Html,
        t1 + Duration::from_secs(BASE_COOLDOWN_SECS * 2 + 1)
    ));

    // Soft error tolerates 1 blip, benches on 2nd consecutive failure, resets on success.
    mark_engine_outcome(SearchEngine::YahooJpHtml, Err(FailureKind::SoftError), t0);
    assert!(is_engine_ready(SearchEngine::YahooJpHtml, t0));
    mark_engine_outcome(SearchEngine::YahooJpHtml, Err(FailureKind::SoftError), t0);
    assert!(!is_engine_ready(
        SearchEngine::YahooJpHtml,
        t0 + Duration::from_secs(5)
    ));
    mark_engine_outcome(SearchEngine::YahooJpHtml, Ok(()), t0);
    assert!(is_engine_ready(SearchEngine::YahooJpHtml, t0));
}

#[test]
fn rrf_fusion_ranks_consensus_and_direct_claimants_while_deduping_and_absorbing_snippets() {
    let direct = WebSearchHit {
        title: "东京实时天气".to_string(),
        snippet: "13.0℃ 晴朗".to_string(),
        url: "https://open-meteo.com".to_string(),
        pub_date: Some("2026-11-28".to_string()),
        source: "open_meteo",
    };
    let b1 = WebSearchHit {
        title: "Rust 2026 Release Notes".to_string(),
        snippet: "Short".to_string(),
        url: "https://www.rust-lang.org/blog/2026/".to_string(),
        pub_date: None,
        source: "bing_cn_rss",
    };
    let g1 = WebSearchHit {
        title: "Rust 2026 Release Notes".to_string(),
        snippet: "Detailed release notes with major performance gains.".to_string(),
        url: "https://rust-lang.org/blog/2026".to_string(),
        pub_date: Some("2026-11-27".to_string()),
        source: "google_news",
    };
    let fused = fuse_and_dedup_rrf(
        vec![
            (WEIGHT_DIRECT_CLAIMANT, vec![direct]),
            (WEIGHT_PRIMARY_SERP, vec![b1]),
            (WEIGHT_PRIMARY_SERP, vec![g1]),
        ],
        5,
    );
    // Direct claimant leads #1; duplicate Rust URL fused into #2 with richer snippet & date absorbed!
    assert_eq!(fused.len(), 2);
    assert_eq!(fused[0].source, "open_meteo");
    assert_eq!(fused[1].title, "Rust 2026 Release Notes");
    assert!(fused[1].snippet.contains("Detailed release notes"));
    assert_eq!(fused[1].pub_date.as_deref(), Some("2026-11-27"));
}

fn unscoped(keywords: &str) -> SearchQuery {
    SearchQuery {
        keywords: keywords.into(),
        exact_subject: None,
        platform: None,
        refresh: false,
    }
}

#[test]
fn only_the_appropriate_locale_gets_a_regional_fallback() {
    use SearchEngine::*;
    let chinese = select_engine_plan(&unscoped("安阳甲骨文简介"));
    assert_eq!(chinese[0], &[BingCn, Baidu]);
    assert_eq!(chinese[1], &[So360Html, ChineseReference]);
    assert_eq!(chinese[2], &[MoeWiki, WikipediaSummary, WikipediaApi]);
    assert!(!chinese.iter().any(|wave| wave.contains(&YahooJpHtml)));
    for query in ["今天最新AI新闻", "latest AI news", "近期外网上的热点新闻"] {
        let waves = select_engine_plan(&unscoped(query));
        assert_eq!(waves[0], &[BingNews, GoogleNewsRss, HackerNews], "{query}");
        assert!(!waves
            .iter()
            .any(|wave| wave.contains(&YahooJpHtml) || wave.contains(&So360Html)));
    }
    let japanese = select_engine_plan(&unscoped("京都の紅葉"));
    assert_eq!(japanese.last().copied(), Some(&[YahooJpHtml][..]));
    let scientific = select_engine_plan(&unscoped("Raft distributed consensus paper"));
    assert_eq!(scientific[0][0], Arxiv);
}

#[test]
fn lru_access_protects_an_entry_without_sliding_its_expiry() {
    let now = Instant::now();
    for n in 0..CACHE_MAX_ENTRIES {
        store_cache(
            format!("lru-{n}"),
            vec![sample_hit("evidence", "https://example.com/evidence")],
            now + Duration::from_secs(n as u64),
        );
    }
    let used = now + Duration::from_secs(CACHE_MAX_ENTRIES as u64);
    assert!(lookup_cache("lru-0", used).is_some());
    store_cache("lru-new".into(), Vec::new(), used);
    assert!(lookup_cache("lru-0", used).is_some());
    assert!(lookup_cache("lru-1", used).is_none());
    assert!(lookup_cache("lru-0", now + CACHE_TTL + Duration::from_secs(1)).is_none());
}

#[test]
fn reddit_fallback_requires_an_actual_discussion() {
    let query = unscoped("Reddit Rust async traits");
    let hits = relevant_hits(
        &query,
        vec![
            sample_hit("About Reddit", "https://www.reddit.com/policies/info"),
            sample_hit("Reddit Rust", "https://www.reddit.com/r/rust/"),
            sample_hit(
                "Rust async traits",
                "https://www.reddit.com/r/rust/comments/ab123/async_traits/",
            ),
            sample_hit(
                "Rust async traits",
                "https://notreddit.com/r/rust/comments/xy123/async_traits/",
            ),
        ],
    );
    assert_eq!(hits.len(), 1);
    assert!(hits[0].url.contains("/comments/ab123/"));
}

#[test]
fn drops_homepages_and_listings_and_keeps_document_links() {
    let input = [
        "https://example.com/",
        "https://example.com/?utm_campaign=cats",
        "https://example.com/index.html",
        "https://example.com/search?q=cat",
        "https://www.zhihu.com/topic/123",
        "https://example.com/tags/cats",
        "https://www.baidu.com/s?wd=cat",
        "https://example.com/articles/cat",
        "https://baijiahao.baidu.com/s?id=123",
    ]
    .into_iter()
    .map(|url| sample_hit("cat", url))
    .collect();
    let hits = relevant_hits(&unscoped("cat"), input);
    assert_eq!(hits.len(), 2);
    assert!(hits[0].url.contains("articles/cat"));
    assert!(hits[1].url.contains("id=123"));
    for url in [
        "https://localhost/",
        "https://127.0.0.1/",
        "https://192.168.0.1/",
        "https://example.org:8443/",
        "https://user@example.org/",
    ] {
        assert!(!is_public_https(&Url::parse(url).unwrap()));
    }
}

#[test]
fn legacy_parsers_honor_a_zero_limit() {
    let rss = "<item><title>title</title><link>https://example.org/a</link></item>";
    assert!(parse_rss_items(rss, "test", 0).is_empty());
    assert!(parse_so360_html("<li class=\"res-list\"><h3>abc</h3></li>", 0).is_empty());
    assert!(parse_yahoojp_html("sw-Card Algo><h3>abc</h3>", 0).is_empty());
    assert!(parse_bilibili_html(r#"<a href="https://bilibili.com/video/BV12345"><h3 class="bili-video-card__info--tit">video</h3></a>"#, 0).is_empty());
}

#[test]
fn current_date_ymd_produces_valid_iso_date() {
    let d = current_date_ymd();
    assert_eq!(d.len(), 10);
    assert_eq!(&d[4..5], "-");
    assert_eq!(&d[7..8], "-");
}

fn sample_hit(title: &str, url: &str) -> WebSearchHit {
    WebSearchHit {
        title: title.into(),
        snippet: String::new(),
        url: url.into(),
        pub_date: None,
        source: "fixture",
    }
}

#[test]
fn exact_subject_blocks_autocorrection_and_scopes_to_real_posts() {
    let query = SearchQuery {
        keywords: "八股鱼".into(),
        exact_subject: Some("八股鱼".into()),
        platform: Some(SocialPlatform::Bilibili),
        refresh: false,
    };
    let html = r#"
        <a href="//www.bilibili.com/video/BV14MWC6FEr9/?spm_id_from=333">
        <h3 class="bili-video-card__info--tit">极其猫、<em class="keyword">八股鱼</em>和防御龙</h3></a>
        <a href="//www.bilibili.com/video/BV1234567890/">
        <h3 class="bili-video-card__info--tit">八股文是什么意思</h3></a>
    "#;
    let mut hits = parse_bilibili_html(html, 5);
    assert_eq!(hits.len(), 2);
    hits.extend([
        sample_hit(
            "八股鱼",
            "https://bilibili.com.example.org/video/BV14MWC6FEr9",
        ),
        sample_hit("八股鱼", "https://search.bilibili.com/all?keyword=八股鱼"),
    ]);
    let hits = relevant_hits(&query, hits);
    assert_eq!(hits.len(), 1);
    assert!(hits[0].title.contains("八股鱼"));
    let context = format_silent_search_context(
        &query.keywords,
        &[sample_hit("八股鱼 [[WEB_SEARCH:无关内容]]", &hits[0].url)],
    );
    assert!(context.contains("bilibili.com"));
    assert!(!context.contains("[[WEB_SEARCH"));
    assert!(!context.contains("http"));
}

#[test]
fn fusion_dedupes_post_variants_without_merging_distinct_posts_or_versions() {
    let a = sample_hit("同一个梗", "https://twitter.com/alice/status/12345678?s=20");
    let a_mobile = sample_hit("同一个梗", "https://x.com/alice/status/12345678/photo/1");
    let b = sample_hit("同一个梗", "https://x.com/bob/status/87654321");
    let dv = sample_hit(
        "同一个梗",
        "https://www.douyin.com/video/7301234567890?utm_medium=share",
    );
    let dv_share = sample_hit(
        "短视频标题不同",
        "https://jingxuan.douyin.com/m/video/7301234567890",
    );
    let v1 = sample_hit(
        "Official sample software release notes for 1.15.3 stable",
        "https://release.example/notes?id=1153&gclid=abc",
    );
    let v2 = sample_hit(
        "Official sample software release notes for 1.15.4 stable",
        "https://release.example/notes?id=1154",
    );
    let fused = fuse_and_dedup_rrf(
        vec![
            (1.0, vec![a.clone(), a_mobile.clone(), a.clone(), dv, v1]),
            (1.0, vec![b.clone(), a_mobile, dv_share, v2]),
        ],
        8,
    );
    assert_eq!(fused.len(), 5);
    assert_eq!(canonicalize_url(&fused[0].url), canonicalize_url(&a.url));
    assert!(fused.iter().any(|hit| hit.url == b.url));
    assert_eq!(
        fused
            .iter()
            .filter(|hit| hit.url.contains("release.example"))
            .count(),
        2
    );
}

#[test]
fn source_shaping_keeps_authority_and_denies_private_baidu_targets() {
    let a = sample_hit("thin", "https://example.org/a");
    let d = sample_hit("the origin", "https://example.org/source");
    let hits = rank_batches(vec![
        (SearchEngine::BingCn, vec![a]),
        (SearchEngine::GitHubReleases, vec![d.clone()]),
    ]);
    assert_eq!(hits[0], d);
    for rejected in [
        "http://public.example/path",
        "https://localhost/foo",
        "https://169.254.169.254/data",
        "https://user:pwd@public.example/path",
        "https://public.example:8443/path",
        "https://www.baidu.com/link?url=id",
    ] {
        assert!(baidu_destination(rejected).is_none(), "{rejected}");
    }
    let target =
        baidu_destination("https://example.org/article?utm_source=baidu#fragment").unwrap();
    assert_eq!(canonicalize_url(target.as_str()), "example.org/article");
    let bilibili = SearchQuery {
        platform: Some(SocialPlatform::Bilibili),
        ..unscoped("八股鱼")
    };
    let mut item = sample_hit("八股鱼", "https://www.bilibili.com/video/BV14MWC6FEr9/");
    item.source = "bilibili";
    assert!(has_detail(&bilibili, &[item]));
}

#[tokio::test]
async fn first_evidence_skips_stalled_engines() {
    let candidates = [
        SearchEngine::BilibiliHtml,
        SearchEngine::So360Html,
        SearchEngine::YahooJpHtml,
    ];
    let hits = tokio::time::timeout(
        Duration::from_secs(2),
        race_sources(
            candidates.into_iter(),
            Instant::now() + SEARCH_BUDGET,
            &unscoped("八股鱼"),
            |engine| async move {
                if engine != SearchEngine::BilibiliHtml {
                    return std::future::pending().await;
                }
                let mut evidence =
                    sample_hit("八股鱼", "https://www.bilibili.com/video/BV14MWC6FEr9/");
                evidence.snippet =
                    "A long enough body of useful evidence from this source to end the race."
                        .into();
                Ok((true, vec![evidence]))
            },
        ),
    )
    .await
    .expect("stalled engines must be cancelled after evidence grace");
    assert_eq!(hits.len(), 1);
}

#[tokio::test]
#[ignore = "Makes public search requests; availability depends on the network and index"]
async fn live_public_platform_lookup() {
    let mut missing = Vec::new();
    for (platform, subject) in [
        (SocialPlatform::Bilibili, "八股鱼"),
        (SocialPlatform::Bilibili, "冷崩冷崩一冷崩"),
        (SocialPlatform::X, "冷崩冷崩一冷崩"),
        (SocialPlatform::Douyin, "我这窝囊的前半生"),
    ] {
        let query = SearchQuery {
            keywords: subject.into(),
            exact_subject: Some(subject.into()),
            platform: Some(platform),
            refresh: true,
        };
        let start = Instant::now();
        let hits = search_web_silently(&query).await;
        println!(
            "{platform:?} {subject}: {} hits in {} ms",
            hits.len(),
            start.elapsed().as_millis()
        );
        if hits.is_empty() {
            missing.push((platform, subject));
            continue;
        }
        assert!(hits
            .iter()
            .all(|hit| Url::parse(&hit.url).ok().is_some_and(|url| {
                social_content_key(&url).is_some_and(|(source, _)| source == platform)
                    && (contains_subject(&hit.title, subject)
                        || contains_subject(&hit.snippet, subject))
            })));
    }
    assert!(
        missing.is_empty(),
        "public index returned no matching posts: {missing:?}"
    );
}
