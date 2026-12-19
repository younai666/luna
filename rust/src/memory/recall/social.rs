use super::{clean, Connection, DbResult, RecallQuery};
use rusqlite::params;

// A comment is evidence that the author was invited to see the post text,
// not permission to read the photo, other replies or another role's posts.
pub(super) fn moments(
    db: &Connection,
    card: &str,
    query: &RecallQuery,
    cutoff: i64,
) -> DbResult<Vec<String>> {
    if db
        .prepare_cached("SELECT 1 FROM muted_authors WHERE card_id=?1")?
        .exists([card])?
    {
        return Ok(Vec::new());
    }
    let text = &query.raw_text;
    let pointed =
        text.contains("朋友圈") || text.contains("那条动态") || text.contains("刚发的动态");
    let mut posts = db.prepare_cached(
        "SELECT body,author=?1 FROM moments m
        WHERE m.created_ms>?2 AND m.created_ms<?3 AND body<>''
        AND (author=?1 OR (author='' AND EXISTS(SELECT 1 FROM moment_comments c
            WHERE c.post=m.id AND c.author=?1 AND c.created_ms<?3)))
        ORDER BY m.created_ms DESC,m.id DESC LIMIT ?4",
    )?;
    let after = cutoff.max(query.before_ms.saturating_sub(259_200_000));
    let mut candidates = Vec::new();
    for row in posts.query_map(
        params![card, after, query.before_ms, if pointed { 24 } else { 8 }],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)),
    )? {
        let (body, own) = row?;
        let hit = query.keywords.grade(&body, false);
        if pointed || hit.precise {
            let preferred = own && (text.contains("你发") || text.contains("你刚发"))
                || !own && (text.contains("我发") || text.contains("我刚发"));
            candidates.push((
                preferred,
                hit.relevance,
                format!(
                    "{}发的朋友圈：{}",
                    if own { "你" } else { "用户" },
                    clean(&body, 140)
                ),
            ));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
    Ok(candidates
        .into_iter()
        .take(2)
        .map(|(_, _, line)| line)
        .collect())
}
