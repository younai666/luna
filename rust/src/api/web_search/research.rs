//! Public research indexes. Accept publication identifiers, not arbitrary links.
use super::{
    clean_snippet, fetch_bounded_text, FailureKind, Instant, SearchEngine, WebSearchHit, APP_UA,
};
use url::Url;

pub(super) fn life_science_terms(query: &str) -> Option<String> {
    if !["蛋白", "基因", "神经元", "生物学"]
        .iter()
        .any(|w| query.contains(w))
    {
        return None;
    }
    // Do not drop additional Chinese constraints when an English index would
    // only receive the gene symbol and return unrelated studies.
    if query
        .split_whitespace()
        .filter(|word| {
            super::contains_cjk(word) && !matches!(*word, "蛋白" | "基因" | "论文" | "基因编辑")
        })
        .count()
        > 1
    {
        return None;
    }
    let names = query
        .split_whitespace()
        .filter(|w| {
            w.len() >= 3
                && w.is_ascii()
                && w.bytes().any(|b| b.is_ascii_uppercase())
                && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        .collect::<Vec<_>>()
        .join(" ");
    (!names.is_empty()).then_some(names)
}

pub(super) async fn fetch(
    engine: SearchEngine,
    terms: &str,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let url = match engine {
        SearchEngine::EuropePmc => Url::parse_with_params(
            "https://www.ebi.ac.uk/europepmc/webservices/rest/search",
            &[
                ("query", terms),
                ("format", "json"),
                ("pageSize", "6"),
                ("resultType", "core"),
            ],
        ),
        SearchEngine::HuggingFacePapers => Url::parse_with_params(
            "https://huggingface.co/api/papers/search",
            &[("q", terms), ("limit", "6")],
        ),
        _ => unreachable!(),
    }
    .map_err(|_| FailureKind::SoftError)?;
    let body = fetch_bounded_text(url.as_str(), APP_UA, deadline).await?;
    let data: serde_json::Value =
        serde_json::from_str(&body).map_err(|_| FailureKind::SilentEmpty)?;
    parse(engine, &data, super::current_search_date())
}

fn parse(
    engine: SearchEngine,
    data: &serde_json::Value,
    today: chrono::NaiveDate,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let pmc = engine == SearchEngine::EuropePmc;
    let rows = if pmc {
        &data["resultList"]["result"]
    } else {
        data
    };
    Ok(rows
        .as_array()
        .ok_or(FailureKind::SilentEmpty)?
        .iter()
        .take(6)
        .filter_map(|row| {
            let (paper, link, summary, date, source) = if pmc {
                let id = row["pmid"].as_str()?;
                if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                (
                    row,
                    format!("https://europepmc.org/article/MED/{id}"),
                    "abstractText",
                    "firstPublicationDate",
                    "europe_pmc",
                )
            } else {
                let paper = &row["paper"];
                let id = paper["id"].as_str()?;
                let (month, index) = id.split_once('.')?;
                if month.len() != 4
                    || !(4..=5).contains(&index.len())
                    || !month
                        .bytes()
                        .chain(index.bytes())
                        .all(|b| b.is_ascii_digit())
                {
                    return None;
                }
                (
                    paper,
                    format!("https://arxiv.org/abs/{id}"),
                    "summary",
                    "publishedAt",
                    "hf_papers",
                )
            };
            let title = clean_snippet(paper["title"].as_str()?, 180);
            let snippet = clean_snippet(paper[summary].as_str()?, 700);
            let pub_date = paper[date].as_str()?.get(..10)?.to_owned();
            if chrono::NaiveDate::parse_from_str(&pub_date, "%Y-%m-%d").ok()? > today {
                return None;
            }
            (!title.is_empty() && !snippet.is_empty()).then_some(WebSearchHit {
                title,
                snippet,
                url: link,
                pub_date: Some(pub_date),
                source,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn indexes_only_emit_dated_papers_with_valid_identifiers() {
        let today = chrono::NaiveDate::from_ymd_opt(2025, 1, 30).unwrap();
        let paper = |id, date| {
            json!({"paper": {
                "id": id, "title": "Named model", "summary": "A research abstract", "publishedAt": date
            }})
        };
        let papers = json!([
            paper("2501.12345", "2025-01-03T00:00:00Z"),
            paper("2501.1234/../../x", "2025-01-03"),
            paper("2501.0011", "2025-02-01")
        ]);
        let hits = parse(SearchEngine::HuggingFacePapers, &papers, today).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].url, "https://arxiv.org/abs/2501.12345");
        let pmc = json!({"resultList":{"result":[{
            "pmid":"12345", "title":"Dsup", "abstractText":"DNA protection", "firstPublicationDate":"2020-02-01"
        }]}});
        let hits = parse(SearchEngine::EuropePmc, &pmc, today).unwrap();
        assert_eq!(hits[0].url, "https://europepmc.org/article/MED/12345");
        assert_eq!(
            life_science_terms("水熊虫 Dsup 蛋白").as_deref(),
            Some("Dsup")
        );
        assert_eq!(life_science_terms("所罗门群岛 金发 基因 TYRP1"), None);
    }
}
