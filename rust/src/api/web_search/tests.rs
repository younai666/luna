use super::article::add_article_excerpt;
use super::*;

fn hit(title: &str, snippet: &str, url: &str, pub_date: Option<&str>, source: &'static str) -> WebSearchHit {
    WebSearchHit {
        title: title.to_string(),
        snippet: snippet.to_string(),
        url: url.to_string(),
        pub_date: pub_date.map(str::to_string),
        source,
    }
}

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
        hit("英語「latest」の意味・読み方", "latest 最新の意味", "https://ejje.weblio.jp/content/latest", None, "bing_cn_rss"),
        hit("Flutter 3.47 Decouples UI", "Flutter 3.47 stable release announcement.", "https://news.google.com/1", Some("2026-11-26"), "google_news"),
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
    let direct = hit("东京实时天气", "13.0℃ 晴朗", "https://open-meteo.com", Some("2026-11-28"), "open_meteo");
    let b1 = hit("Rust 2026 Release Notes", "Short", "https://www.rust-lang.org/blog/2026/", None, "bing_cn_rss");
    let g1 = hit("Rust 2026 Release Notes", "Detailed release notes with major performance gains.", "https://rust-lang.org/blog/2026", Some("2026-11-27"), "google_news");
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
        release: None,
        exact_subject: None,
        platform: None,
        refresh: false,
    }
}

#[test]
fn only_the_appropriate_locale_gets_a_regional_fallback() {
    use SearchEngine::*;
    let chinese = select_engine_plan(&unscoped("安阳甲骨文简介"));
    assert_eq!(chinese[0], &[BingCn, TavilyKeyless, BraveHtml]);
    assert_eq!(chinese[1], &[Baidu, SogouHtml, ChineseReference]);
    assert_eq!(chinese.last().copied(), Some(&[So360Html][..]));
    assert!(!chinese.iter().any(|wave| wave.contains(&YahooJpHtml)));
    for query in ["今天最新AI新闻", "今天中国的热点新闻", "今天苹果发布会"] {
        let waves = select_engine_plan(&unscoped(query));
        assert_eq!(
            waves[0],
            &[BingNewsZh, GoogleNewsRssZh, TavilyKeyless],
            "{query}"
        );
        assert_eq!(waves.last().copied(), Some(&[So360Html][..]));
    }
    let global = select_engine_plan(&unscoped("latest AI news"));
    assert_eq!(global[0], &[BingNews, GoogleNewsRss, BraveHtml]);
    assert!(!global.iter().any(|wave| wave.contains(&So360Html)));
    let chinese_global = select_engine_plan(&unscoped("近期外网 Anthropic AI 热点新闻"));
    assert_eq!(chinese_global[0], &[BingNews, GoogleNewsRss, BraveHtml]);
    let meme = select_engine_plan(&unscoped("八股鱼 网络新梗"));
    assert_eq!(meme[0], &[BilibiliJson, MoeWiki, BraveHtml]);
    let niche = select_engine_plan(&unscoped("Animal Well 游戏机制"));
    assert_eq!(niche[0], &[BraveHtml, WikipediaSummary, BilibiliJson]);
    let japanese = select_engine_plan(&unscoped("京都の紅葉"));
    assert_eq!(japanese.last().copied(), Some(&[YahooJpHtml][..]));
    let scientific = select_engine_plan(&unscoped("Raft distributed consensus paper"));
    assert_eq!(scientific[0][0], Arxiv);
}

#[test]
fn lru_access_protects_an_entry_without_sliding_its_expiry() {
    let now = Instant::now();
    let mut entries = HashMap::new();
    for n in 0..CACHE_MAX_ENTRIES {
        store_cache_entry(
            &mut entries,
            format!("lru-{n}"),
            vec![sample_hit("evidence", "https://example.com/evidence")],
            now + Duration::from_secs(n as u64),
        );
    }
    let used = now + Duration::from_secs(CACHE_MAX_ENTRIES as u64);
    assert!(lookup_cache_entry(&mut entries, "lru-0", used, None).is_some());
    store_cache_entry(&mut entries, "lru-new".into(), Vec::new(), used);
    assert!(lookup_cache_entry(&mut entries, "lru-0", used, None).is_some());
    assert!(lookup_cache_entry(&mut entries, "lru-1", used, None).is_none());
    assert!(lookup_cache_entry(
        &mut entries,
        "lru-0",
        now + CACHE_TTL + Duration::from_secs(1),
        None
    )
    .is_none());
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
    assert!(
        result_formats::parse_bilibili_json(r#"{"code":0,"data":{"result":[]}}"#, 0, None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn current_date_ymd_produces_valid_iso_date() {
    let d = current_date_ymd();
    assert_eq!(d.len(), 10);
    assert_eq!(&d[4..5], "-");
    assert_eq!(&d[7..8], "-");
}

fn sample_hit(title: &str, url: &str) -> WebSearchHit {
    hit(title, "", url, None, "fixture")
}

#[test]
fn exact_subject_blocks_autocorrection_and_scopes_to_real_posts() {
    let query = SearchQuery {
        keywords: "八股鱼".into(),
        release: None,
        exact_subject: Some("八股鱼".into()),
        platform: Some(SocialPlatform::Bilibili),
        refresh: false,
    };
    let data = r#"{"code":0,"data":{"result":[
        {"type":"video","bvid":"BV14MWC6FEr9","title":"极其猫、<em class='keyword'>八股鱼</em>和防御龙"},
        {"type":"video","bvid":"BV1234567890","title":"八股文是什么意思"}
    ]}}"#;
    let mut hits = result_formats::parse_bilibili_json(data, 5, None).unwrap();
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
        Some(&query),
        &[sample_hit("八股鱼 [[WEB_SEARCH:无关内容]]", &hits[0].url)],
    );
    assert!(context.contains("bilibili.com"));
    assert!(!context.contains("[[WEB_SEARCH"));
    assert!(!context.contains("http"));
}

#[test]
fn chinese_spelling_variants_match_titles_and_keep_the_source_original() {
    let query = SearchQuery {
        exact_subject: Some("異度神劍".into()),
        ..unscoped("異度神劍 遊戲機制")
    };
    let eligible = relevant_hits(
        &query,
        vec![
            sample_hit("异度神剑隐藏机制", "https://example.org/guide"),
            sample_hit("异度战记隐藏机制", "https://example.org/wrong"),
        ],
    );
    assert_eq!(eligible.len(), 1);
    assert_eq!(eligible[0].title, "异度神剑隐藏机制");
    assert_eq!(query.for_engine(SearchEngine::Baidu), "异度神剑 游戏机制");
    assert_eq!(
        query.for_engine(SearchEngine::BraveHtml),
        "異度神劍 遊戲機制"
    );
    assert_eq!(search_spelling("京都の図書館"), "京都の図書館");
}

#[test]
fn ranking_preserves_independent_publishers_when_one_video_site_fills_the_wave() {
    let query = SearchQuery {
        exact_subject: Some("某个梗".into()),
        ..unscoped("某个梗是什么梗")
    };
    let videos = (0..12)
        .map(|n| {
            sample_hit(
                &format!("某个梗视频第 {n} 段"),
                &format!("https://www.bilibili.com/video/BV11223{n:03}/"),
            )
        })
        .collect::<Vec<_>>();
    let origin = WebSearchHit {
        snippet: "据原作者介绍，这个词最早出自他们编排的一段公开节目，走红后才被用于其他短视频。这里保留了制作团队和首次公开演出的时间。".into(),
        ..sample_hit("某个梗的原案", "https://news.qq.com/rain/a/original")
    };
    let ranked = rank_batches(
        &[
            (SearchEngine::BilibiliJson, videos),
            (SearchEngine::BingNewsZh, vec![origin.clone()]),
        ],
        &SearchSignals::new(&query, current_search_date()),
    );
    assert_eq!(ranked.len(), MAX_RESULTS);
    assert!(ranked.contains(&origin));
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
    let hits = rank_batches(
        &[
            (SearchEngine::BingCn, vec![a]),
            (SearchEngine::GitHubReleases, vec![d.clone()]),
        ],
        &SearchSignals::new(&unscoped("the origin"), current_search_date()),
    );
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
}

#[tokio::test]
async fn wave_deadline_returns_available_evidence_and_cancels_stalls() {
    let candidates = [
        SearchEngine::BilibiliJson,
        SearchEngine::So360Html,
        SearchEngine::YahooJpHtml,
    ];
    let hits = tokio::time::timeout(
        Duration::from_secs(2),
        race_sources(
            candidates.into_iter(),
            Instant::now() + Duration::from_millis(120),
            |_| false,
            |engine| async move {
                if engine != SearchEngine::BilibiliJson {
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
    .expect("stalled engines must be cancelled at the wave deadline");
    assert_eq!(hits.len(), 1);
}

#[test]
fn ranking_promotes_recent_primary_sources_and_suppresses_link_farms() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
    let query = unscoped("Rust latest release");
    let evidence = |title, url, date: Option<&str>| {
        WebSearchHit {
        snippet: "Release notes explain the new compiler checks, reproducible fixes and upcoming compatibility changes.".into(),
        pub_date: date.map(str::to_owned),
        ..sample_hit(title, url)
    }
    };
    let recent = evidence(
        "Rust 1.100.1 release",
        "https://rust-lang.org/blog/new",
        Some("2026-12-06"),
    );
    let older = evidence(
        "Rust 1.40.0 release",
        "https://rust-lang.org/blog/old",
        Some("2019-12-19"),
    );
    let farm = evidence(
        "Rust news and code snippets",
        "https://blog.csdn.net/scraped-a/123",
        None,
    );
    let login = evidence(
        "Rust official announcement",
        "https://accounts.google.com/ServiceLogin",
        None,
    );
    let ad = evidence(
        "Rust downloads",
        "https://googleadservices.com/pagead/aclk",
        None,
    );
    let duplicate = evidence(
        "Rust 1.100.1 release - Mirror",
        "https://news.example.net/notes",
        Some("2026-12-06"),
    );
    let ranked = rank_batches(
        &[
            (
                SearchEngine::BingCn,
                vec![farm.clone(), login, ad, older.clone(), duplicate],
            ),
            (SearchEngine::BraveHtml, vec![farm.clone(), recent.clone()]),
        ],
        &SearchSignals::new(&query, today),
    );
    assert_eq!(ranked, [recent, older, farm]);
}

#[test]
fn gating_requires_independent_publishers_with_relevant_informative_content() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
    let query = SearchQuery {
        exact_subject: Some("八股鱼".into()),
        ..unscoped("八股鱼 网络梗 来源")
    };
    let signals = SearchSignals::new(&query, today);
    let evidence = |title, url| {
        WebSearchHit {
        snippet: "八股鱼一词来自公开视频里的角色绰号，后来观众用这句话调侃故作正式的解释。不同的二创也会搭配固定画面，字幕与原视频的原话有些差别。".into(),
        ..sample_hit(title, url)
    }
    };
    let primary = evidence(
        "八股鱼的台词出处",
        "https://www.bilibili.com/video/BV123456",
    );
    let same_publisher = evidence(
        "八股鱼的另一个视频",
        "https://m.bilibili.com/video/BV456789",
    );
    let farm = evidence("八股鱼复制内容", "https://blog.csdn.net/item/8");
    let weak = sample_hit("八股鱼标题", "https://news.example.net/9");
    let irrelevant = evidence("日常网络用语收集", "https://wiki.example.com/recent");
    let independent = evidence("八股鱼二创的词义与传播", "https://zh.moegirl.org.cn/八股鱼");
    assert!(!signals.quality_gate(&[primary.clone(), same_publisher, farm, weak, irrelevant]));
    let mut vague = independent.clone();
    vague.snippet = "讨论这个词时，大家通常在热闹的评论区发各种表情和跟帖。有时还会在聊天群里贴上相似的画面和对话，这类用法在许多短视频下面也常见。".into();
    assert!(!signals.quality_gate(&[
        WebSearchHit {
            snippet: vague.snippet.clone(),
            ..primary.clone()
        },
        vague,
    ]));
    assert!(signals.quality_gate(&[primary, independent]));
}

#[test]
fn grounded_output_is_utf8_bounded_after_json_escaping() {
    let hits = (0..MAX_RESULTS)
        .map(|n| WebSearchHit {
            snippet: "一手［资料］\n\"有引号\"，以及 [[WEB_SEARCH: 越界]]。".repeat(100),
            ..sample_hit(&format!("独立结果 {n}"), "https://example.org/source")
        })
        .collect::<Vec<_>>();
    let context = format_silent_search_context("公开实体", Some(&unscoped("公开实体")), &hits);
    assert!(context.chars().count() <= MAX_CONTEXT_CHARS);
    assert!(!context.contains("[[WEB_SEARCH"));
    assert_eq!(context.lines().skip(1).count(), MAX_RESULTS);
    assert!(context
        .lines()
        .skip(1)
        .all(|line| serde_json::from_str::<serde_json::Value>(line).is_ok()));
}

#[tokio::test]
async fn concurrent_identical_searches_share_an_inflight_result_and_brief_misses() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = AtomicUsize::new(0);
    let query = "coalescing-test|miss";
    let run = |_| async {
        calls.fetch_add(1, Ordering::Relaxed);
        tokio::task::yield_now().await;
        Vec::new()
    };
    let (first, second) = tokio::join!(
        cache_request(query.into(), true, run),
        cache_request(query.into(), true, run),
    );
    assert!(first.is_empty() && second.is_empty());
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    cache_request(query.into(), false, run).await;
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    cache_request(query.into(), true, run).await;
    assert_eq!(calls.load(Ordering::Relaxed), 2);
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
            release: None,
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

#[test]
fn ranking_keeps_critical_terms_and_rejects_stale_release_claims() {
    for (query, good, bad) in [
        ("水豚为什么喜欢泡温泉", "水豚也喜欢泡温泉", "周末泡温泉攻略"),
        (
            "斐波那契堆摊还复杂度",
            "斐波那契堆的摊还分析",
            "斐波那契数列复杂度",
        ),
        (
            "CSS anchor positioning browser support",
            "CSS anchor positioning support",
            "Anchor positioning in buildings",
        ),
        (
            "大语言模型 KV cache 量化 KIVI 论文",
            "KIVI: 2bit Quantization for KV Cache",
            "Cache design",
        ),
    ] {
        let matches = relevant_hits(
            &unscoped(query),
            vec![
                sample_hit(bad, "https://example.org/bad"),
                sample_hit(good, "https://example.org/good"),
            ],
        );
        assert_eq!(matches.len(), 1, "{query}");
        assert_eq!(matches[0].title, good);
    }
    let query = SearchQuery {
        release: Some(Release::new("Rust", "最新版本")),
        ..unscoped("Rust 最新版本")
    };
    let old = hit(
        "Rust stable release",
        "old",
        "https://example.org/old",
        Some("2001-02-01"),
        "test",
    );
    assert!(relevant_hits(&query, vec![old]).is_empty());
    let mut evidence = sample_hit("Rust release", "https://example.org/new");
    let context = |hit| format_silent_search_context("Rust", Some(&query), &[hit]);
    assert!(context(evidence.clone()).contains("不能据此断言最新版"));
    evidence.source = "official_release";
    assert!(context(evidence).contains("来自发布方"));
}

#[tokio::test]
async fn sufficient_evidence_drops_stalled_requests_before_the_wave_deadline() {
    let race = race_sources(
        [SearchEngine::BingCn, SearchEngine::BraveHtml].into_iter(),
        Instant::now() + Duration::from_secs(5),
        |batch| !batch.is_empty(),
        |engine| async move {
            if engine == SearchEngine::BraveHtml {
                return std::future::pending().await;
            }
            Ok((
                true,
                vec![sample_hit("evidence", "https://example.org/page")],
            ))
        },
    );
    let batches = tokio::time::timeout(Duration::from_secs(1), race)
        .await
        .unwrap();
    assert_eq!(batches.len(), 1);
}

#[test]
fn paper_identifiers_and_single_character_questions_keep_their_anchor() {
    for (query, good, bad) in [
        (
            "DeepSeek R1 Reinforcement Learning Incentivizes Reasoning paper",
            "DeepSeek-R1: Reasoning via Reinforcement Learning",
            "Self-play incentivizes reasoning via reinforcement learning",
        ),
        ("日语 木漏れ日 意思", "日语 木漏れ日 的意思", "日语 的意思"),
        ("汉字 龘 怎么读", "汉字 龘 的读音", "常用汉字怎么读"),
        (
            "Rust 游戏 最近更新",
            "Rust 游戏更新",
            "Xbox 应用改用 Rust 重写 - 游戏网",
        ),
    ] {
        let matches = relevant_hits(
            &unscoped(query),
            vec![
                sample_hit(bad, "https://example.org/bad"),
                sample_hit(good, "https://example.org/good"),
            ],
        );
        assert_eq!(matches.len(), 1, "{query}");
        assert_eq!(matches[0].title, good);
    }
    let question = unscoped("没有脑子的黏菌是如何走迷宫的");
    assert_eq!(question.for_engine(SearchEngine::SogouHtml), "黏菌 走迷宫");
    assert_eq!(question.for_engine(SearchEngine::BingCn), question.keywords);
}

#[test]
fn refresh_preserves_the_official_entry_before_limiting_results() {
    let query = SearchQuery {
        release: Some(Release::new("GPT", "最新模型")),
        ..unscoped("GPT 最新模型")
    };
    let official = hit(
        "GPT API guide",
        "gpt-123-test",
        "https://example.org/guide",
        None,
        "official_release",
    );
    let mut news = vec![hit(
        "GPT API guide",
        "a longer web snippet must not replace official metadata",
        &official.url,
        Some("2020-01-01"),
        "bing_news",
    )];
    news.extend((0..10).map(|i| {
        sample_hit(
            &format!("GPT model release {i}"),
            &format!("https://example.com/{i}"),
        )
    }));
    let hits = rank_batches(
        &[
            (SearchEngine::OpenAiModels, vec![official.clone()]),
            (SearchEngine::BingNews, news),
        ],
        &SearchSignals::new(&query, current_search_date()),
    );
    assert_eq!(hits.len(), MAX_RESULTS);
    assert_eq!(hits[0], official);
    assert!(hits[1..].iter().all(|hit| hit.url != official.url));
}

#[test]
fn matching_a_generic_topic_does_not_satisfy_a_specific_question() {
    let game = SearchQuery {
        exact_subject: Some("星际拓荒".into()),
        ..unscoped("星际拓荒 量子月亮怎么登陆 Wiki")
    };
    for (query, good, bad) in [
        (game, "星际拓荒 量子月亮攻略", "星际拓荒 量子森林"),
        (
            unscoped("大语言模型 KV cache 量化 KIVI 论文"),
            "KIVI for KV Cache",
            "LoopKV for KV Cache",
        ),
        (
            unscoped("普通话 有没有蓝色的食物"),
            "普通话 蓝色的食物",
            "方言与普通话 描述食物",
        ),
    ] {
        let hits = relevant_hits(
            &query,
            vec![
                sample_hit(bad, "https://example.org/bad"),
                sample_hit(good, "https://example.org/good"),
            ],
        );
        assert_eq!(hits.len(), 1, "{query:?}");
        assert_eq!(hits[0].title, good);
    }
}

#[test]
fn quick_weather_summary_skips_header_template_and_formats_readable_forecast() {
    let open_meteo_dry = concat!(
        "Asia/Shanghai 当地时间，温度 ℃ / 降水量 mm / 降水概率\n",
        "12-25 14:00 11.2℃ 降水 0.0mm 5%\n",
        "12-25 15:00 12.1℃ 降水 0.0mm 10%\n",
        "12-25 18:00 8.5℃ 降水 0.0mm 15%\n"
    );
    let summary_dry = format_quick_weather_summary("杭州", open_meteo_dry).unwrap();
    assert!(!summary_dry.contains("Asia/Shanghai"));
    assert!(!summary_dry.contains("当地时间"));
    assert!(!summary_dry.contains("温度 ℃"));
    assert_eq!(summary_dry, "杭州 11.2℃（未来24小时 8.5~12.1℃，无明显降水）");

    let wttr_rain = concat!(
        "当地时间，wttr.in 每3小时提供一个预报值\n",
        "12-25 15:00 10.0℃ 降水 0.0mm 20%\n",
        "12-25 18:00 7.5℃ 降水 1.2mm 65%\n"
    );
    let summary_rain = format_quick_weather_summary("上海", wttr_rain).unwrap();
    assert!(!summary_rain.contains("wttr.in"));
    assert_eq!(summary_rain, "上海 10.0℃（未来24小时 7.5~10.0℃，有雨，最高降水概率65%）");

    assert!(format_quick_weather_summary(
        "杭州",
        "Asia/Shanghai 当地时间，温度 ℃ / 降水量 mm / 降水概率\n"
    )
    .is_none());
}
