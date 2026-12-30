use std::time::{Duration, Instant};

use crate::chat_time::{parse_date_fmt, parse_datetime_fmt, SignedDuration};
use jiff::civil::DateTime;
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

const MAINLAND_CITIES: &[&str] = &[
    "北京",
    "上海",
    "天津",
    "重庆",
    "广州",
    "深圳",
    "杭州",
    "成都",
    "无锡",
    "南京",
    "苏州",
    "武汉",
    "西安",
    "长沙",
    "郑州",
    "青岛",
    "厦门",
    "福州",
    "昆明",
    "哈尔滨",
    "沈阳",
    "大连",
    "济南",
    "合肥",
    "南宁",
    "南昌",
    "宁波",
    "珠海",
    "Beijing",
    "Shanghai",
];
const CHINA: (&str, &str) = ("CN", "China");
// Each row ties public names in different languages to one administrative place.
const OTHER_CITIES: &[(&[&str], (&str, &str))] = &[
    (&["香港", "Hong Kong"], ("HK", "Hong Kong")),
    (&["澳门", "Macao", "Macau"], ("MO", "Macao")),
    (&["台北", "臺北", "Taipei"], ("TW", "Taiwan")),
    (&["高雄", "Kaohsiung"], ("TW", "Taiwan")),
    (&["东京", "東京", "Tokyo", "Tōkyō"], ("JP", "Japan")),
    (&["大阪", "Osaka", "Ōsaka"], ("JP", "Japan")),
    (&["京都", "Kyoto", "Kyōto"], ("JP", "Japan")),
    (&["札幌", "Sapporo"], ("JP", "Japan")),
    (&["横滨", "横浜", "Yokohama"], ("JP", "Japan")),
    (&["名古屋", "Nagoya"], ("JP", "Japan")),
    (&["福冈", "福岡", "Fukuoka"], ("JP", "Japan")),
    (&["首尔", "首爾", "Seoul"], ("KR", "South Korea")),
    (&["新加坡", "Singapore"], ("SG", "Singapore")),
    (&["曼谷", "Bangkok"], ("TH", "Thailand")),
    (&["伦敦", "倫敦", "London"], ("GB", "United Kingdom")),
    (&["巴黎", "Paris"], ("FR", "France")),
    (
        &["纽约", "紐約", "New York", "New York City"],
        ("US", "United States of America"),
    ),
    (
        &["洛杉矶", "洛杉磯", "Los Angeles"],
        ("US", "United States of America"),
    ),
    (
        &["旧金山", "舊金山", "San Francisco"],
        ("US", "United States of America"),
    ),
    (&["悉尼", "Sydney"], ("AU", "Australia")),
    (&["多伦多", "多倫多", "Toronto"], ("CA", "Canada")),
    (&["柏林", "Berlin"], ("DE", "Germany")),
    (&["罗马", "羅馬", "Rome", "Roma"], ("IT", "Italy")),
];
const ZH_TIME: &[&str] = &[
    "未来24小时",
    "未来二十四小时",
    "接下来24小时",
    "未来一天",
    "未来一周",
    "未来",
    "24小时",
    "下一小时",
    "逐小时",
    "明天",
    "后天",
    "星期一",
    "星期二",
    "星期三",
    "星期四",
    "星期五",
    "星期六",
    "星期日",
    "星期天",
    "周一",
    "周二",
    "周三",
    "周四",
    "周五",
    "周六",
    "周日",
    "周天",
    "今天",
    "今日",
    "今晚",
    "明早",
    "今早",
    "现在",
    "当前",
    "实时",
    "当地",
];

#[derive(Debug, Eq, PartialEq)]
struct Candidate {
    name: String,
    parent: Option<String>,
}

#[derive(Debug)]
pub(super) struct Location {
    requested: String,
    public_name: String,
    province: Option<String>,
    region: Option<(&'static str, &'static str)>,
    candidates: Vec<Candidate>,
}

pub(crate) fn public_weather_place(query: &str) -> Option<String> {
    normalized_location(query).map(|location| location.public_name)
}

pub(crate) fn has_known_weather_place(query: &str) -> bool {
    normalized_location(query).is_some_and(|location| {
        location
            .candidates
            .iter()
            .any(|candidate| city_region(&candidate.name).is_some())
    })
}

pub(crate) fn extract_known_city(text: &str) -> Option<&'static str> {
    known_city_names().find(|city| text.contains(city))
}

fn known_city_names() -> impl Iterator<Item = &'static str> {
    MAINLAND_CITIES.iter().copied().chain(
        OTHER_CITIES.iter().flat_map(|(aliases, _)| aliases.iter().copied()),
    )
}

pub(crate) fn contains_other_weather_city(text: &str, place: &str) -> bool {
    let lower_text = text.to_ascii_lowercase();
    let lower_place = place.to_ascii_lowercase();
    let contains = |source: &str, city: &str| {
        source.match_indices(&city.to_ascii_lowercase()).any(|(start, found)| {
            !city.is_ascii() || source[..start].chars().next_back().is_none_or(|ch| !ch.is_ascii_alphabetic())
                && source[start + found.len()..].chars().next().is_none_or(|ch| !ch.is_ascii_alphabetic())
        })
    };
    if known_city_names()
        .filter(|city| contains(&lower_text, city))
        .any(|other| {
            !known_city_names().any(|city| same_city(city, other) && contains(&lower_place, city))
        })
    {
        return true;
    }

    let Some(requested) = normalize_place(place, true) else {
        return false;
    };
    let requested_city = &requested.candidates.last().expect("normalized place has a candidate").name;
    let is_other = |other: Location| {
        let city = &other.candidates.last().expect("normalized place has a candidate").name;
        !same_city(requested_city, city)
            || matches!((&requested.province, &other.province), (Some(a), Some(b)) if a != b)
            || requested.candidates.len() > 1 && other.candidates.len() > 1
                && requested.candidates[0].name != other.candidates[0].name
    };
    text.split(['在', '到', '去', '往', '是', '或', '、']).any(|phrase| {
        let mut phrase = phrase.trim_start();
        while let Some((first, rest)) = phrase.match_indices('和').find_map(|(offset, conjunction)| {
            let name = phrase[..offset].trim_end();
            let rest = phrase[offset + conjunction.len()..].trim_start();
            let first = normalize_place(name, false)?;
            (first.public_name == name && leading_administrative_place(rest).is_some())
                .then_some((first, rest))
        }) {
            if is_other(first) {
                return true;
            }
            phrase = rest;
        }
        leading_administrative_place(phrase).is_some_and(is_other)
    })
}

fn leading_administrative_place(phrase: &str) -> Option<Location> {
    phrase.match_indices(['市', '区', '县', '旗']).rev().find_map(|(offset, suffix)| {
        normalize_place(&phrase[..offset + suffix.len()], false)
    })
}

fn city_region(name: &str) -> Option<(&'static str, &'static str)> {
    if MAINLAND_CITIES
        .iter()
        .any(|city| city.eq_ignore_ascii_case(name))
    {
        return Some(CHINA);
    }
    OTHER_CITIES.iter().find_map(|(aliases, region)| {
        aliases
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(name))
            .then_some(*region)
    })
}

const CN_CITY_EN_ALIASES: &[(&str, &str)] = &[
    ("北京", "Beijing"), ("上海", "Shanghai"), ("广州", "Guangzhou"), ("深圳", "Shenzhen"),
    ("杭州", "Hangzhou"), ("苏州", "Suzhou"), ("南京", "Nanjing"), ("成都", "Chengdu"),
    ("武汉", "Wuhan"), ("西安", "Xian"), ("西安", "Xi'an"), ("重庆", "Chongqing"),
    ("天津", "Tianjin"), ("长沙", "Changsha"), ("青岛", "Qingdao"), ("厦门", "Xiamen"),
    ("郑州", "Zhengzhou"), ("大连", "Dalian"), ("哈尔滨", "Harbin"), ("沈阳", "Shenyang"),
    ("昆明", "Kunming"), ("福州", "Fuzhou"), ("合肥", "Hefei"), ("济南", "Jinan"),
    ("宁波", "Ningbo"), ("无锡", "Wuxi"), ("佛山", "Foshan"), ("东莞", "Dongguan"),
    ("珠海", "Zhuhai"), ("三亚", "Sanya"),
];

pub(crate) fn city_aliases(place: &str) -> Vec<&'static str> {
    let trimmed = place.trim();
    let core = trimmed.strip_suffix('市').filter(|b| b.chars().count() >= 2).unwrap_or(trimmed);
    let mut out = Vec::new();
    for (aliases, _) in OTHER_CITIES {
        if aliases.iter().any(|a| a.eq_ignore_ascii_case(core)) {
            out.extend(aliases.iter().copied());
        }
    }
    for &(zh, en) in CN_CITY_EN_ALIASES {
        if core == zh || core.eq_ignore_ascii_case(en) {
            if !out.contains(&zh) {
                out.push(zh);
            }
            if !out.contains(&en) {
                out.push(en);
            }
        }
    }
    out
}

fn same_city(expected: &str, actual: &str) -> bool {
    expected.eq_ignore_ascii_case(actual)
        || OTHER_CITIES.iter().any(|(aliases, _)| {
            aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(expected))
                && aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(actual))
        })
        || CN_CITY_EN_ALIASES.iter().any(|&(zh, en)| {
            (expected == zh && actual.eq_ignore_ascii_case(en))
                || (expected.eq_ignore_ascii_case(en) && actual == zh)
        })
}

fn provider_city_name(name: &str) -> &str {
    OTHER_CITIES
        .iter()
        .find(|(aliases, _)| aliases.iter().any(|alias| alias.eq_ignore_ascii_case(name)))
        .and_then(|(aliases, _)| aliases.iter().find(|alias| alias.is_ascii()))
        .copied()
        .unwrap_or(name)
}

pub(crate) fn asks_for_weather(query: &str) -> bool {
    let question = query
        .trim()
        .trim_end_matches(['?', '？'])
        .to_ascii_lowercase();
    let question = ZH_TIME
        .iter()
        .find_map(|prefix| question.strip_prefix(prefix))
        .unwrap_or(&question);
    let question = question.strip_prefix("出门").unwrap_or(question);
    requested_place(query).is_some()
        || matches!(
            question,
            "要带伞吗" | "要不要带伞" | "需要带伞吗" | "should i bring an umbrella"
        )
}

fn requested_place(query: &str) -> Option<(String, bool)> {
    let question_mark = query.trim_end().ends_with(['?', '？']);
    let query = query.trim().trim_end_matches(['?', '？', '。']).trim_end();
    if query.chars().count() > 100 || query.chars().any(char::is_control) {
        return None;
    }
    let lower = query.to_ascii_lowercase();
    let trim_english_time = |text: &str| {
        [
            " today",
            " tomorrow",
            " right now",
            " now",
            " tonight",
            " this week",
            " hourly",
        ]
        .into_iter()
        .find(|suffix| text.to_ascii_lowercase().ends_with(suffix))
        .map_or(text.len(), |suffix| text.len() - suffix.len())
    };
    for prefix in [
        "what's the weather in ",
        "what is the weather in ",
        "how's the weather in ",
        "will it rain in ",
        "weather forecast for ",
        "weather in ",
        "weather for ",
        "forecast for ",
        "temperature in ",
    ] {
        if lower.starts_with(prefix) {
            let place = &query[prefix.len()..];
            return Some((place[..trim_english_time(place)].trim().to_owned(), true));
        }
    }
    let base = &lower[..trim_english_time(&lower)];
    for suffix in ["weather forecast", "weather", "temperature", "forecast"] {
        if base == suffix {
            return Some((String::new(), false));
        }
        if let Some(place) = base
            .strip_suffix(suffix)
            .and_then(|text| text.strip_suffix(' '))
        {
            return Some((query[..place.len()].trim().to_owned(), false));
        }
    }
    if matches!(
        base,
        "will it rain" | "what's the weather like" | "how's the weather"
    ) {
        return Some((String::new(), false));
    }

    let compact: String = query.chars().filter(|ch| !ch.is_whitespace()).collect();
    let text = ["请问", "帮我看看", "帮我查一下", "帮我查", "看看", "查一下"]
        .iter()
        .find_map(|prefix| compact.strip_prefix(prefix))
        .unwrap_or(&compact);
    let asks_rain = text.ends_with(['吗', '呢']) || question_mark;
    let text = text.trim_end_matches(['吗', '呢', '呀', '啊']);
    const WEATHER_TAILS: &[&str] = &[
        "天气怎么样",
        "天气如何",
        "天气多少度",
        "天气预报",
        "天气温度",
        "天气气温",
        "天气",
        "气温多少度",
        "温度多少度",
        "有多少度",
        "几度",
        "多少度",
        "气温",
        "温度",
        "降水概率",
        "降水量",
        "会不会下雨",
        "会下雨",
        "有没有雨",
        "是否下雨",
    ];
    let has_tail = |s: &str| {
        WEATHER_TAILS.iter().any(|tail| s.ends_with(tail)) || (asks_rain && s.ends_with("下雨"))
    };
    let text = if has_tail(text) {
        text
    } else {
        ZH_TIME
            .iter()
            .find_map(|word| text.strip_suffix(word))
            .map(|s| s.trim_end_matches('的'))
            .unwrap_or(text)
    };
    let place = WEATHER_TAILS
        .iter()
        .find_map(|tail| text.strip_suffix(tail))
        .or_else(|| asks_rain.then(|| text.strip_suffix("下雨")).flatten())?
        .trim_end_matches('的');
    let place = ZH_TIME
        .iter()
        .find_map(|word| place.strip_prefix(word))
        .unwrap_or(place);
    let place = ZH_TIME
        .iter()
        .find_map(|word| place.strip_suffix(word))
        .unwrap_or(place);
    Some((
        place
            .trim_end_matches('的')
            .trim_start_matches('在')
            .to_owned(),
        false,
    ))
}

const POI_MARKERS: &[&str] = &[
    "街道", "大道", "大街", "胡同", "弄堂", "小区", "家园", "社区", "公寓", "大厦", "楼栋", "单元",
    "门牌", "栋", "街", "路", "巷", "号", "村",
];

pub(crate) fn contains_detailed_location(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let words: Vec<_> = lower
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let address_words = [
        "street",
        "st",
        "road",
        "rd",
        "avenue",
        "ave",
        "boulevard",
        "blvd",
        "lane",
        "ln",
        "drive",
        "dr",
        "court",
        "ct",
        "apartment",
        "apt",
        "suite",
        "unit",
        "rue",
    ];
    let number = |ch: char| ch.is_ascii_digit() || matches!(ch, '０'..='９');
    let coordinate_tokens: Vec<_> = text
        .split(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '，' | '(' | ')' | '（' | '）'))
        .map(|token| {
            token
                .trim_matches(|ch: char| !ch.is_ascii_digit() && !matches!(ch, '.' | '+' | '-'))
                .trim_end_matches('.')
        })
        .filter(|token| !token.is_empty())
        .collect();
    let coordinates = coordinate_tokens.windows(2).any(|pair| {
        pair[0].contains('.')
            && pair[1].contains('.')
            && pair[0].parse::<f64>().is_ok_and(|lat| lat.abs() <= 90.0)
            && pair[1].parse::<f64>().is_ok_and(|lon| lon.abs() <= 180.0)
    });
    let has_number = words.iter().any(|word| word.starts_with(number));
    let english_address = words.iter().enumerate().any(|(index, word)| {
        (address_words.contains(word) && (has_number || index + 1 == words.len()))
            || matches!(
                *word,
                "apartment" | "apt" | "suite" | "postcode" | "zipcode"
            )
    });
    let chinese_address = [
        "街道", "大道", "大街", "胡同", "小区", "家园", "楼栋", "门牌", "街区", "邮编",
    ]
    .iter()
    .any(|word| text.contains(word))
        || text.split(|ch: char| !ch.is_alphanumeric()).any(|word| {
            word.ends_with(['街', '路', '巷', '弄', '栋'])
                || ["路附近", "路口", "路上", "街附近", "街口", "巷附近"]
                    .iter()
                    .any(|part| word.contains(part))
                || word.char_indices().any(|(index, ch)| {
                    let prefix = &word[..index];
                    let digit = |c| number(c) || "一二三四五六七八九十".contains(c);
                    if !matches!(ch, '号' | '栋' | '楼' | '室' | '弄') || !prefix.ends_with(digit)
                    {
                        return false;
                    }
                    // Only public mission names can disambiguate a numbered spacecraft.
                    let name = prefix.trim_end_matches(digit);
                    ch != '号'
                        || prefix[name.len()..].chars().count() > 3
                        || ![
                            "旅行者",
                            "阿尔忒弥斯",
                            "嫦娥",
                            "天问",
                            "神舟",
                            "长征",
                            "阿波罗",
                        ]
                        .iter()
                        .any(|mission| name.ends_with(mission))
                })
        });
    coordinates || english_address || chinese_address
}

fn is_han_name(text: &str) -> bool {
    (2..=8).contains(&text.chars().count())
        && text
            .chars()
            .all(|ch| matches!(ch, '\u{3400}'..='\u{9fff}' | '\u{3040}'..='\u{30ff}'))
        && !text.contains([
            '我', '你', '它', '这', '那', '吗', '呀', '呢', '啊', '想', '说',
        ])
}

pub(super) fn normalized_location(query: &str) -> Option<Location> {
    let (location, explicit_english) = requested_place(query)?;
    normalize_place(&location, explicit_english)
}

fn normalize_place(location: &str, explicit_english: bool) -> Option<Location> {
    if location.is_ascii() {
        let region = city_region(location);
        let named = location.split_whitespace().count() <= 3
            && location.split_whitespace().all(|word| {
                word.starts_with(|ch: char| ch.is_ascii_uppercase())
                    && word
                        .bytes()
                        .all(|b| b.is_ascii_alphabetic() || matches!(b, b'\'' | b'-'))
            })
            && !location.split_whitespace().any(|word| {
                [
                    "My", "Our", "Your", "This", "That", "Here", "Home", "Nearby",
                ]
                .contains(&word)
            });
        if location.is_empty()
            || location.len() > 48
            || !(region.is_some() || explicit_english && named)
            || contains_detailed_location(location)
        {
            return None;
        }
        return Some(Location {
            requested: location.to_owned(),
            public_name: location.to_owned(),
            province: None,
            region,
            candidates: vec![Candidate {
                name: location.to_owned(),
                parent: None,
            }],
        });
    }
    if location.contains(['我', '你', '它', '这', '那', '吗', '呀', '呢', '啊']) {
        return None;
    }
    let (province, rest) = ["省", "自治区"]
        .into_iter()
        .find_map(|suffix| {
            let (name, rest) = location.split_once(suffix)?;
            (is_han_name(name) && !rest.is_empty()).then_some((Some(name.to_owned()), rest))
        })
        .unwrap_or((None, location));
    let poi = POI_MARKERS
        .iter()
        .filter_map(|marker| rest.find(marker))
        .min();
    let public = &rest[..poi.unwrap_or(rest.len())];
    let city = public
        .split_once('市')
        .filter(|(name, _)| is_han_name(name) && !name.ends_with(['城', '股', '超', '上']));
    let known = known_city_names().find(|name| public.starts_with(name));
    let mut candidates = Vec::new();
    let mut add = |name: &str, parent: Option<&str>| {
        candidates.push(Candidate {
            name: administrative_name(name).to_owned(),
            parent: parent.map(str::to_owned),
        });
    };
    let (requested, region) = if let Some((city, tail)) = city {
        if let Some(area) = district(tail) {
            add(area, Some(city));
            add(city, None);
            (
                &rest[..city.len() + '市'.len_utf8() + area.len()],
                Some(city_region(city).unwrap_or(CHINA)),
            )
        } else if tail.is_empty() || poi.is_some() {
            add(city, None);
            (
                &rest[..city.len() + '市'.len_utf8()],
                city_region(city).or_else(|| province.as_ref().map(|_| CHINA)),
            )
        } else {
            return None;
        }
    } else if let Some(city) = known {
        if let Some(area) = public.strip_prefix(city).and_then(district) {
            add(area, Some(city));
            add(city, None);
            (&rest[..city.len() + area.len()], city_region(city))
        } else if public == city && poi.is_none() {
            add(city, None);
            (city, city_region(city))
        } else {
            return None;
        }
    } else if province.is_some() {
        let area = district(public)?;
        add(area, None);
        (area, Some(CHINA))
    } else {
        return None;
    };
    let public_name = format!("{}{requested}", &location[..location.len() - rest.len()]);
    Some(Location {
        requested: requested.to_owned(),
        public_name,
        province,
        region,
        candidates,
    })
}

fn administrative_name(text: &str) -> &str {
    if text.chars().count() <= 2 {
        return text;
    }
    text.strip_suffix(['市', '区', '县', '旗']).unwrap_or(text)
}

fn district(text: &str) -> Option<&str> {
    let end = text.find(['区', '县', '旗'])?;
    is_han_name(&text[..end]).then_some(&text[..end + '区'.len_utf8()])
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
        let feature = entry["feature_code"].as_str()?;
        if !same_city(&candidate.name, administrative_name(name))
            || (feature != "PPLC" && !feature.starts_with("PPLA") && !feature.starts_with("ADM"))
            || location.region.is_some_and(|(code, _)| country != code)
            || location
                .province
                .as_deref()
                .is_some_and(|province| !admin1.starts_with(province))
            || candidate.parent.as_deref().is_some_and(|city| {
                administrative_name(admin2) != city && administrative_name(admin1) != city
            })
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
            candidate.name.clone()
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
        let name = provider_city_name(&candidate.name);
        let mut url = Url::parse(GEO).expect("static geocoding URL");
        url.query_pairs_mut()
            .append_pair("name", name)
            .append_pair("count", "8")
            .append_pair("language", if name.is_ascii() { "en" } else { "zh" });
        if let Some((code, _)) = location.region {
            url.query_pairs_mut().append_pair("countryCode", code);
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

pub(super) async fn search(location: &Location, search_deadline: Instant) -> Option<WebSearchHit> {
    let mut place = None;
    let now = Instant::now();
    if is_engine_ready(SearchEngine::OpenMeteo, now) {
        let geocode_deadline = (now + OPEN_METEO_STAGE_BUDGET).min(search_deadline);
        match resolve(location, geocode_deadline).await {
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
    let result = fetch_wttr(location, place.as_ref(), deadline).await;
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
    location: &Location,
    place: Option<&Place>,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    let city = provider_city_name(&location.candidates[0].name);
    let target = if let Some(place) = place {
        format!("{:.5},{:.5}", place.latitude, place.longitude)
    } else if let Some((_, region)) = location.region {
        format!("{city}, {region}")
    } else {
        city.to_owned()
    };
    let mut url = Url::parse("https://wttr.in/").expect("static weather URL");
    url.path_segments_mut()
        .expect("weather URL has a path")
        .pop_if_empty()
        .push(&target);
    url.query_pairs_mut().append_pair("format", "j1");
    let body = fetch_bounded_text(url.as_str(), APP_UA, deadline).await?;
    parse_wttr(&body, place, location, url.as_str()).ok_or(FailureKind::SoftError)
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
            "{:02}-{:02} {:02}:{:02} {temp:.1}℃ 降水 {rain:.1}mm {probability}",
            time.month(),
            time.day(),
            time.hour(),
            time.minute(),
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

fn parse_local_hour(time: &str) -> Option<DateTime> {
    parse_datetime_fmt("%Y-%m-%dT%H:%M", time)
}

fn parse_wttr(
    body: &str,
    resolved: Option<&Place>,
    location: &Location,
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
        let city = &location.candidates[0].name;
        if !same_city(city, name)
            || location
                .region
                .is_some_and(|(_, region)| !country.eq_ignore_ascii_case(region))
        {
            return None;
        }
        (
            city.as_str(),
            if country == "China" {
                "Asia/Shanghai"
            } else {
                ""
            },
        )
    };
    let local_now = root["current_condition"][0]["localObsDateTime"]
        .as_str()
        .and_then(|time| parse_datetime_fmt("%Y-%m-%d %I:%M %p", time))
        .or_else(|| {
            let offset = match timezone {
                "Asia/Shanghai" | "Asia/Hong_Kong" | "Asia/Taipei" | "Asia/Singapore" => 8,
                "Asia/Tokyo" | "Asia/Seoul" => 9,
                "UTC" | "Etc/UTC" => 0,
                _ => return None,
            };
            jiff::Timestamp::from_second(unix_now() as i64 + offset * 3600)
                .ok()
                .map(|now| jiff::tz::Offset::UTC.to_datetime(now))
        })?;
    let through = local_now.checked_add(SignedDuration::from_hours(24)).ok()?;
    let mut snippet = String::from("当地时间，wttr.in 每3小时提供一个预报值\n");
    let mut count = 0;
    for day in root["weather"].as_array()? {
        let date = parse_date_fmt("%Y-%m-%d", day["date"].as_str()?)?;
        for hour in day["hourly"].as_array()? {
            let hour_number = hour["time"].as_str()?.parse::<i8>().ok()? / 100;
            let time = date.to_datetime(jiff::civil::Time::new(hour_number, 0, 0, 0).ok()?);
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
                "{:02}-{:02} {:02}:{:02} {temp:.1}℃ 降水 {rain:.1}mm {chance}",
                time.month(),
                time.day(),
                time.hour(),
                time.minute(),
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
    fn weather_service_only_receives_complete_administrative_locations() {
        for text in [
            "你还会主动关心我天气呀 宝宝",
            "今天下雨好烦",
            "今天北京下雨",
            "现在几点下雨",
            "今天这里的天气",
            "附近会下雨吗",
            "多少度",
            "主板现在温度多少度",
            "My Heart weather",
            "weather in My Heart",
            "weather in 10 Downing Street",
            "天气 10 Downing Street",
            "51.5033 -0.1276 气温",
            "中山路18号天气",
        ] {
            assert!(normalized_location(text).is_none(), "{text}");
        }
        for (text, place) in [
            ("今天北京天气怎么样", "北京"),
            ("杭州天气 今天", "杭州"),
            ("北京天气 明天", "北京"),
            ("杭州市 今日天气", "杭州市"),
            ("上海明天会不会下雨？", "上海"),
            ("东京 今天天气 温度", "东京"),
            ("will it rain in New York tomorrow?", "New York"),
            ("weather in Bordeaux", "Bordeaux"),
            ("成都市新都区桂湖街道18号未来24小时天气", "成都市新都区"),
        ] {
            assert_eq!(public_weather_place(text).as_deref(), Some(place), "{text}");
        }
        assert!(!has_known_weather_place("weather in Bordeaux"));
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
        let location = normalized_location("weather in Wuxi").unwrap();
        for body in [r#"{"weather":[]}"#, r#"{"error":"location unavailable"}"#, "<html></html>"] {
            assert!(parse_wttr(body, None, &location, "https://wttr.in/Wuxi").is_none());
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
        let start = Instant::now();
        let hit = fetch_wttr(&location, Some(&place), start + WTTR_REQUEST_BUDGET)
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
            {"name":"新都","admin2":"甘孜藏族自治州","country_code":"CN","feature_code":"PPLA3","latitude":31.39,"longitude":100.67,"timezone":"Asia/Shanghai"},
            {"name":"新都","admin2":"成都市","country_code":"CN","feature_code":"PPLA3","latitude":30.82,"longitude":104.15,"timezone":"Asia/Shanghai"}
        ]}"#;
        let place = select_geocode(body, &location.candidates[0], &location).unwrap();
        assert_eq!(place.label, "成都市新都区");
        assert_eq!(place.longitude, 104.15);
    }

    #[test]
    fn city_aliases_require_the_expected_region_and_administrative_feature() {
        let body = r#"{"results":[
            {"name":"东京","admin2":"镇江市","country_code":"CN","feature_code":"PPLA3","latitude":32.20,"longitude":119.28,"timezone":"Asia/Shanghai"},
            {"name":"東京","admin1":"东京都","country_code":"JP","feature_code":"PRK","latitude":35.63,"longitude":139.88,"timezone":"Asia/Tokyo"},
            {"name":"東京","admin1":"东京都","country_code":"JP","feature_code":"PPLC","latitude":35.69,"longitude":139.69,"timezone":"Asia/Tokyo"}
        ]}"#;
        for query in ["东京天气", "東京天气", "Tokyo weather"] {
            let location = normalized_location(query).unwrap();
            assert_eq!(location.region, Some(("JP", "Japan")));
            assert_eq!(provider_city_name(&location.candidates[0].name), "Tokyo");
            let place = select_geocode(body, &location.candidates[0], &location).unwrap();
            assert_eq!(place.timezone, "Asia/Tokyo");
            assert_eq!(place.longitude, 139.69);
        }
    }
}
