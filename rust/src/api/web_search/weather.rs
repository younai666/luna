use std::time::{Duration, Instant};

use chrono::{Duration as CalendarDuration, NaiveDateTime};
use serde_json::Value;
use tokio::task::JoinSet;
use url::Url;

use super::{
    fetch_bounded_text, is_engine_ready, mark_engine_outcome, unix_now, FailureKind, SearchEngine,
    WebSearchHit, APP_UA,
};

const GEO: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST: &str = "https://api.open-meteo.com/v1/forecast";
const HOURLY_COUNT: usize = 24;
const OPEN_METEO_STAGE_BUDGET: Duration = Duration::from_secs(4);
const WTTR_REQUEST_BUDGET: Duration = Duration::from_millis(3500);
const MIN_WTTR_HEADROOM: Duration = Duration::from_secs(2);

const WEATHER_ZH: &[&str] = &["天气", "气温", "降水", "下雨", "雨量"];

pub(crate) fn is_weather_query(query: &str) -> bool {
    let lower = query.to_ascii_lowercase();
    WEATHER_ZH.iter().any(|kind| query.contains(kind))
        || (query.contains("温度")
            && ["今天", "现在", "实时"]
                .iter()
                .any(|word| query.contains(word)))
        || lower
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|word| matches!(word, "weather" | "forecast"))
        || (lower.contains("temperature")
            && ["today", "now", "current"]
                .iter()
                .any(|word| lower.contains(word)))
}

#[derive(Debug, Eq, PartialEq)]
struct Candidate {
    name: String,
    parent: Option<String>,
    inferred_city: bool,
}

#[derive(Debug)]
struct Location {
    requested: String,
    province: Option<String>,
    china: bool,
    candidates: Vec<Candidate>,
}

fn normalized_location(query: &str) -> Option<Location> {
    let zh = query.chars().any(|c| matches!(c, '\u{3400}'..='\u{9fff}'));
    let mut cleaned = query.to_owned();
    for phrase in [
        "交叉验证核实",
        "交叉验证",
        "天气预报",
        "天气怎么样",
        "降水概率",
        "降水量",
        "实时天气",
        "下一小时",
        "逐小时",
        "每小时",
        "未来24小时",
        "未来 24 小时",
        "24小时",
        "24 小时",
        "二十四小时",
        "未来一天",
        "接下来",
        "帮我查一下",
        "帮我查",
        "帮我看一下",
        "请问",
        "请查",
        "查一下",
        "会不会",
        "怎么样",
        "多少度",
        "什么时候",
        "现在",
        "今天",
        "明天",
        "后天",
        "今晚",
        "当前",
        "实时",
        "未来",
        "预报",
        "温度",
        "有没有",
        "是否",
        "要不要",
    ]
    .into_iter()
    .chain(WEATHER_ZH.iter().copied())
    {
        cleaned = cleaned.replace(phrase, " ");
    }
    let location = if zh {
        cleaned
            .split(|c: char| {
                c.is_whitespace()
                    || c.is_ascii_punctuation()
                    || matches!(c, '，' | '。' | '！' | '？' | '：' | '、')
            })
            .map(|part| part.trim_matches(|c| matches!(c, '的' | '在' | '吗' | '呀' | '呢' | '了')))
            .filter(|part| part.chars().any(|c| matches!(c, '\u{3400}'..='\u{9fff}')))
            .collect::<String>()
    } else {
        cleaned
            .split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '-'))
            .filter(|word| !word.is_empty() && !word.bytes().all(|b| b.is_ascii_digit()))
            .filter(|word| {
                !matches!(
                    word.to_ascii_lowercase().as_str(),
                    "weather"
                        | "forecast"
                        | "temperature"
                        | "rain"
                        | "precipitation"
                        | "today"
                        | "tomorrow"
                        | "next"
                        | "hourly"
                        | "hours"
                        | "h"
                        | "now"
                        | "right"
                        | "current"
                        | "in"
                        | "for"
                        | "of"
                        | "at"
                        | "the"
                        | "what"
                        | "how"
                        | "will"
                        | "is"
                        | "please"
                        | "check"
                        | "verify"
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    if !(2..=48).contains(&location.chars().count())
        || matches!(
            location.as_str(),
            "当地" | "这里" | "附近" | "我家" | "我们这" | "local" | "here"
        )
    {
        return None;
    }
    if !zh {
        return Some(Location {
            requested: location.clone(),
            province: None,
            china: false,
            candidates: vec![Candidate {
                name: location,
                parent: None,
                inferred_city: false,
            }],
        });
    }

    let (province, rest) = ["省", "自治区"]
        .into_iter()
        .find_map(|suffix| {
            let (name, rest) = location.split_once(suffix)?;
            (!rest.is_empty()).then(|| (Some(name.to_owned()), rest))
        })
        .unwrap_or((None, &location));
    // Remove a street or compound before ever building an outbound URL. An
    // explicit city or county earlier in the input can still be used below.
    let poi = [
        "街道", "街", "路", "小区", "家园", "花园", "社区", "号", "村",
    ]
    .iter()
    .filter_map(|marker| rest.find(marker))
    .min();
    let district_end = rest.char_indices().find_map(|(i, ch)| {
        if !matches!(ch, '区' | '县' | '旗') || poi.is_some_and(|start| start <= i) {
            return None;
        }
        Some(i + ch.len_utf8())
    });
    let city = rest.split_once('市').filter(|(name, _)| {
        name.chars().count() >= 2 && district_end.is_none_or(|end| name.len() < end)
    });
    let mut candidates = Vec::new();
    let mut add = |name: &str, parent: Option<&str>, inferred_city| {
        let name = administrative_name(name);
        if name.chars().count() >= 2 {
            let candidate = Candidate {
                name: name.to_owned(),
                parent: parent.map(str::to_owned),
                inferred_city,
            };
            if !candidates.contains(&candidate) {
                candidates.push(candidate)
            }
        }
    };
    let (requested, china) = match (city, district_end) {
        (Some((city, after)), Some(end)) if end > city.len() + '市'.len_utf8() => {
            add(
                &after[..end - city.len() - '市'.len_utf8()],
                Some(city),
                false,
            );
            add(city, None, false);
            (&rest[..end], true)
        }
        (Some((city, _)), _) => {
            add(city, None, false);
            (&rest[..city.len() + '市'.len_utf8()], province.is_some())
        }
        (None, Some(end)) => {
            let complete = &rest[..end];
            let core = administrative_name(complete);
            add(core, None, false);
            let last_split = core.chars().count().saturating_sub(2).min(4);
            for split in 2..=last_split {
                let offset = core.char_indices().nth(split)?.0;
                let (city, district) = core.split_at(offset);
                add(district, Some(city), false);
                add(city, None, true);
            }
            (complete, true)
        }
        (None, None) if poi.is_none() => {
            add(rest, None, false);
            (rest, province.is_some())
        }
        (None, None) => {
            // With no administrative marker, only city-sized prefixes are
            // eligible and the geocoder must identify an administrative seat.
            let prefix = &rest[..poi?];
            for (offset, _) in prefix
                .char_indices()
                .chain(std::iter::once((prefix.len(), '\0')))
                .skip(2)
                .take(3)
            {
                add(&prefix[..offset], None, true);
            }
            ("", true)
        }
    };
    (!candidates.is_empty()).then(|| Location {
        requested: requested.to_owned(),
        province,
        china,
        candidates,
    })
}

fn administrative_name(text: &str) -> &str {
    if text.chars().count() <= 2 {
        return text;
    }
    text.strip_suffix(['市', '区', '县', '旗']).unwrap_or(text)
}

#[derive(Debug)]
struct Place {
    label: String,
    latitude: f64,
    longitude: f64,
    timezone: String,
}

fn select_geocode(body: &str, candidate: &Candidate, location: &Location) -> Option<Place> {
    let root: Value = serde_json::from_str(body).ok()?;
    let results = root["results"].as_array()?;
    results.iter().find_map(|entry| {
        let name = entry["name"].as_str()?;
        let admin2 = entry["admin2"].as_str().unwrap_or_default();
        let admin1 = entry["admin1"].as_str().unwrap_or_default();
        let country = entry["country_code"].as_str()?;
        let feature = entry["feature_code"].as_str().unwrap_or_default();
        let name_is_requested = administrative_name(name).eq_ignore_ascii_case(&candidate.name);
        if !name_is_requested
            || (location.china && country != "CN")
            || location
                .province
                .as_deref()
                .is_some_and(|province| !admin1.starts_with(province))
            || candidate.parent.as_deref().is_some_and(|city| {
                administrative_name(admin2) != city && administrative_name(admin1) != city
            })
            || (candidate.inferred_city && !feature.starts_with("PPLA") && feature != "PPLC")
        {
            return None;
        }
        let label = if let Some(city) = &candidate.parent {
            let parent = if admin2.starts_with(city) {
                admin2
            } else {
                admin1
            };
            format!(
                "{parent}{}",
                if location.requested.ends_with('县') {
                    format!("{name}县")
                } else {
                    format!("{name}区")
                }
            )
        } else if country == "CN" && administrative_name(admin2).eq_ignore_ascii_case(name) {
            admin2.to_owned()
        } else if country == "CN" && !admin2.is_empty() {
            format!("{admin2}{name}")
        } else {
            name.to_owned()
        };
        let latitude = entry["latitude"].as_f64()?;
        let longitude = entry["longitude"].as_f64()?;
        let timezone = entry["timezone"].as_str()?.to_owned();
        ((-90.0..=90.0).contains(&latitude) && (-180.0..=180.0).contains(&longitude)).then_some(
            Place {
                label,
                latitude,
                longitude,
                timezone,
            },
        )
    })
}

async fn resolve(location: &Location, deadline: Instant) -> Result<Option<Place>, FailureKind> {
    let mut pending = JoinSet::new();
    for (index, candidate) in location.candidates.iter().enumerate() {
        let mut url = Url::parse(GEO).expect("static geocoding URL");
        url.query_pairs_mut()
            .append_pair("name", &candidate.name)
            .append_pair("count", "8")
            .append_pair(
                "language",
                if candidate.name.is_ascii() {
                    "en"
                } else {
                    "zh"
                },
            );
        if location.china {
            url.query_pairs_mut().append_pair("countryCode", "CN");
        }
        pending.spawn(async move {
            (
                index,
                fetch_bounded_text(url.as_str(), APP_UA, deadline).await,
            )
        });
    }
    let mut best = None;
    let mut had_response = false;
    let mut failure = FailureKind::SoftError;
    while let Ok(Some(result)) = tokio::time::timeout_at(deadline.into(), pending.join_next()).await
    {
        match result {
            Ok((index, Ok(body))) => {
                had_response = true;
                if let Some(place) = select_geocode(&body, &location.candidates[index], location) {
                    if index == 0 {
                        return Ok(Some(place));
                    }
                    if best.as_ref().is_none_or(|(rank, _)| index < *rank) {
                        best = Some((index, place));
                    }
                }
            }
            Ok((_, Err(FailureKind::HardWall))) => failure = FailureKind::HardWall,
            _ => (),
        }
    }
    if had_response {
        Ok(best.map(|(_, place)| place))
    } else {
        Err(failure)
    }
}

pub(super) async fn search(query: &str, search_deadline: Instant) -> Option<WebSearchHit> {
    let location = normalized_location(query)?;
    let mut place = None;
    let now = Instant::now();
    if is_engine_ready(SearchEngine::OpenMeteo, now) {
        let geocode_deadline = (now + OPEN_METEO_STAGE_BUDGET).min(search_deadline);
        match resolve(&location, geocode_deadline).await {
            Ok(Some(resolved)) => {
                let url = format!("{FORECAST}?latitude={:.5}&longitude={:.5}&hourly=temperature_2m,precipitation,precipitation_probability&forecast_hours={HOURLY_COUNT}&timezone=auto", resolved.latitude, resolved.longitude);
                let deadline =
                    (Instant::now() + OPEN_METEO_STAGE_BUDGET).min(search_deadline);
                let forecast = match fetch_bounded_text(&url, APP_UA, deadline).await {
                    Ok(body) => {
                        parse_open_meteo(&body, &resolved, &url).ok_or(FailureKind::SoftError)
                    }
                    Err(error) => Err(error),
                };
                mark_engine_outcome(
                    SearchEngine::OpenMeteo,
                    forecast.as_ref().map(|_| ()).map_err(|error| *error),
                    Instant::now(),
                );
                if let Ok(weather) = forecast {
                    return Some(weather);
                }
                place = Some(resolved);
            }
            Ok(None) => (), // Not every locality is present in the names database.
            Err(error) => mark_engine_outcome(SearchEngine::OpenMeteo, Err(error), Instant::now()),
        }
    }
    let now = Instant::now();
    if !is_engine_ready(SearchEngine::Wttr, now) {
        return None;
    }
    let deadline = wttr_deadline(now, search_deadline)?;
    let target = place
        .as_ref()
        .map(|place| format!("{:.5},{:.5}", place.latitude, place.longitude))
        .unwrap_or_else(|| {
            location
                .candidates
                .iter()
                .find(|candidate| candidate.parent.is_none() && candidate.inferred_city)
                .unwrap_or(&location.candidates[0])
                .name
                .clone()
        });
    let result = fetch_wttr(&target, place.as_ref(), deadline).await;
    mark_engine_outcome(
        SearchEngine::Wttr,
        result.as_ref().map(|_| ()).map_err(|error| *error),
        Instant::now(),
    );
    result.ok()
}

fn wttr_deadline(now: Instant, search_deadline: Instant) -> Option<Instant> {
    // Avoid opening a connection when most of the shared budget is spent.
    (search_deadline.saturating_duration_since(now) >= MIN_WTTR_HEADROOM)
        .then(|| (now + WTTR_REQUEST_BUDGET).min(search_deadline))
}

async fn fetch_wttr(
    target: &str,
    place: Option<&Place>,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    let mut url = Url::parse("https://wttr.in/").expect("static weather URL");
    url.path_segments_mut()
        .expect("weather URL has a path")
        .pop_if_empty()
        .push(target);
    url.query_pairs_mut().append_pair("format", "j1");
    let body = fetch_bounded_text(url.as_str(), APP_UA, deadline).await?;
    parse_wttr(&body, place, target, url.as_str()).ok_or(FailureKind::SoftError)
}

fn parse_open_meteo(body: &str, place: &Place, url: &str) -> Option<WebSearchHit> {
    let root: Value = serde_json::from_str(body).ok()?;
    let hourly = &root["hourly"];
    let times = hourly["time"].as_array()?;
    if times.len() != HOURLY_COUNT {
        return None;
    }
    let first = parse_local_hour(times[0].as_str()?)?;
    let zone = root["timezone"].as_str()?;
    let mut snippet = format!("{zone} 当地时间，温度 ℃ / 降水量 mm / 降水概率\n");
    for (index, time) in times.iter().enumerate() {
        let time = parse_local_hour(time.as_str()?)?;
        // Global locations with a daylight saving transition can repeat or skip
        // a local hour; the upstream still returns 24 distinct forecast steps.
        use std::fmt::Write as _;
        let temp = hourly["temperature_2m"][index].as_f64()?;
        let rain = hourly["precipitation"][index].as_f64()?;
        let probability = hourly["precipitation_probability"][index]
            .as_u64()
            .map_or_else(|| "—".to_owned(), |probability| format!("{probability}%"));
        writeln!(
            snippet,
            "{} {temp:.1}℃ 降水 {rain:.1}mm {probability}",
            time.format("%m-%d %H:%M")
        )
        .ok()?;
    }
    Some(WebSearchHit {
        title: format!("{}未来24小时逐时天气", place.label),
        snippet,
        url: url.to_owned(),
        pub_date: Some(first.date().to_string()),
        source: "open_meteo",
    })
}

fn parse_local_hour(time: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(time, "%Y-%m-%dT%H:%M").ok()
}

fn parse_wttr(
    body: &str,
    resolved: Option<&Place>,
    target: &str,
    url: &str,
) -> Option<WebSearchHit> {
    let root: Value = serde_json::from_str(body).ok()?;
    let area = &root["nearest_area"][0];
    let name = area["areaName"][0]["value"].as_str()?;
    let country = area["country"][0]["value"].as_str()?;
    let (label, timezone) = if let Some(place) = resolved {
        let latitude = area["latitude"].as_str()?.parse::<f64>().ok()?;
        let longitude = area["longitude"].as_str()?.parse::<f64>().ok()?;
        if (latitude - place.latitude).abs() > 0.4 || (longitude - place.longitude).abs() > 0.4 {
            return None;
        }
        (place.label.as_str(), place.timezone.as_str())
    } else {
        if !name.eq_ignore_ascii_case(target) {
            return None;
        }
        (
            name,
            if country == "China" {
                "Asia/Shanghai"
            } else {
                ""
            },
        )
    };
    let local_now = root["current_condition"][0]["localObsDateTime"]
        .as_str()
        .and_then(|time| NaiveDateTime::parse_from_str(time, "%Y-%m-%d %I:%M %p").ok())
        .or_else(|| {
            let offset = match timezone {
                "Asia/Shanghai" | "Asia/Hong_Kong" | "Asia/Taipei" | "Asia/Singapore" => 8,
                "Asia/Tokyo" | "Asia/Seoul" => 9,
                "UTC" | "Etc/UTC" => 0,
                _ => return None,
            };
            chrono::DateTime::from_timestamp(unix_now() as i64 + offset * 3600, 0)
                .map(|now| now.naive_utc())
        })?;
    let through = local_now + CalendarDuration::hours(24);
    let mut snippet = String::from("当地时间，wttr.in 每3小时提供一个预报值\n");
    let mut count = 0;
    for day in root["weather"].as_array()? {
        let date = chrono::NaiveDate::parse_from_str(day["date"].as_str()?, "%Y-%m-%d").ok()?;
        for hour in day["hourly"].as_array()? {
            let hour_number = hour["time"].as_str()?.parse::<u32>().ok()? / 100;
            let time = date.and_hms_opt(hour_number, 0, 0)?;
            if time <= local_now || time > through {
                continue;
            }
            let temp = hour["tempC"].as_str()?.parse::<f64>().ok()?;
            let rain = hour["precipMM"].as_str()?.parse::<f64>().ok()?;
            let probability = hour["chanceofrain"]
                .as_str()
                .and_then(|value| value.parse::<u8>().ok());
            use std::fmt::Write as _;
            let chance = probability.map_or_else(|| "—".to_owned(), |value| format!("{value}%"));
            writeln!(
                snippet,
                "{} {temp:.1}℃ 降水 {rain:.1}mm {chance}",
                time.format("%m-%d %H:%M")
            )
            .ok()?;
            count += 1;
        }
    }
    (count == 8).then(|| WebSearchHit {
        title: format!("{label}未来24小时天气（每3小时）"),
        snippet,
        url: url.to_owned(),
        pub_date: Some(local_now.date().to_string()),
        source: "wttr_in",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_buildings_stop_at_district_or_city_and_keep_parent() {
        let wuxi = normalized_location("无锡惠山区新街家园未来24小时天气").unwrap();
        assert_eq!(wuxi.requested, "无锡惠山区");
        assert!(wuxi.candidates.iter().any(
            |candidate| candidate.name == "惠山" && candidate.parent.as_deref() == Some("无锡")
        ));
        assert!(wuxi
            .candidates
            .iter()
            .any(|candidate| candidate.name == "无锡"));
        assert!(wuxi
            .candidates
            .iter()
            .all(|candidate| !candidate.name.contains("新街")));
        let chengdu = normalized_location("四川省成都市新都区桂湖街道未来 24 小时天气").unwrap();
        assert_eq!(chengdu.requested, "成都市新都区");
        assert_eq!(chengdu.province.as_deref(), Some("四川"));
        assert_eq!(chengdu.candidates[0].name, "新都");
        assert_eq!(chengdu.candidates[0].parent.as_deref(), Some("成都"));
        assert_eq!(
            normalized_location("New York weather today")
                .unwrap()
                .candidates[0]
                .name,
            "New York"
        );
        assert!(normalized_location("今天这里的天气").is_none());
    }

    #[test]
    fn wttr_shares_the_search_deadline_and_requires_enough_time() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(8);
        assert_eq!(
            wttr_deadline(start + Duration::from_secs(3), deadline),
            Some(start + Duration::from_millis(6500))
        );
        assert_eq!(wttr_deadline(start + Duration::from_secs(6), deadline), Some(deadline));
        assert_eq!(wttr_deadline(start + Duration::from_millis(6001), deadline), None);
        assert_eq!(wttr_deadline(deadline, deadline), None);
    }

    #[test]
    fn wttr_rejects_a_successful_body_without_a_forecast() {
        for body in [r#"{"weather":[]}"#, r#"{"error":"location unavailable"}"#, "<html></html>"] {
            assert!(parse_wttr(body, None, "Wuxi", "https://wttr.in/Wuxi").is_none());
        }
    }

    #[tokio::test]
    #[ignore = "Real wttr.in request with a geocoded Chinese locality"]
    async fn live_free_search_wttr_fallback() {
        let location = normalized_location("无锡市未来24小时天气").unwrap();
        let place = resolve(&location, Instant::now() + Duration::from_secs(4))
            .await
            .unwrap()
            .unwrap();
        let target = format!("{:.5},{:.5}", place.latitude, place.longitude);
        let start = Instant::now();
        let hit = fetch_wttr(&target, Some(&place), start + WTTR_REQUEST_BUDGET)
            .await
            .unwrap();
        println!(
            "wttr.in: {} rows in {} ms | {} | {}",
            hit.snippet.lines().count() - 1,
            start.elapsed().as_millis(),
            hit.title,
            hit.url
        );
        assert_eq!(hit.snippet.lines().count(), 9);
        assert!(
            hit.title.contains("无锡")
                && hit.snippet.contains("每3小时")
                && hit.snippet.contains("降水")
        );
    }

    #[test]
    fn selects_the_same_district_name_only_within_the_requested_city() {
        let location = normalized_location("成都市新都区未来24小时天气").unwrap();
        let body = r#"{"results":[
            {"name":"新都","admin2":"甘孜藏族自治州","country_code":"CN","latitude":31.39,"longitude":100.67,"timezone":"Asia/Shanghai"},
            {"name":"新都","admin2":"成都市","country_code":"CN","latitude":30.82,"longitude":104.15,"timezone":"Asia/Shanghai"}
        ]}"#;
        let place = select_geocode(body, &location.candidates[0], &location).unwrap();
        assert_eq!(place.label, "成都市新都区");
        assert_eq!(place.longitude, 104.15);
    }
}
