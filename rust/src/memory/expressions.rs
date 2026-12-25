use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use super::input::safe_field;
use super::store::DbResult;
use super::terms::{normalize, terms};

const MAX_PER_OBSERVATION: usize = 2;
const MAX_PER_SCOPE: i64 = 40;
const COOLDOWN_TURNS: u64 = 10;

const BLOCKED_WORDS: &[&str] = &[
    "操", "草", "妈的", "他妈", "卧槽", "我操", "傻逼", "sb", "cnm", "nmsl", "tmd", "牛逼",
    "装逼", "滚蛋", "去死", "脑残", "智障", "废物", "fuck", "shit", "bitch", "asshole", "damn",
    "wtf", "烦死", "气死", "哭死", "崩溃", "发疯", "破防", "受不了", "讨厌死", "去你的",
    "闭嘴", "骂人", "宣泄", "发泄", "发脾气",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ExpressionScope {
    Dm,
    Group,
}

impl ExpressionScope {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Dm => "dm",
            Self::Group => "group",
        }
    }
}

#[derive(Debug, Deserialize)]
pub(in crate::memory) struct ProposedExpression {
    pub situation: String,
    pub style: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct ExpressionHabit {
    pub situation: String,
    pub style: String,
}

#[derive(Default, Debug)]
struct ScopeCooldown {
    turn: u64,
    cooled_until: HashMap<String, u64>,
    term_cache: HashMap<String, (i64, BTreeSet<String>)>,
}

#[derive(Default, Debug)]
pub(in crate::memory) struct ExpressionCooldowns {
    scopes: HashMap<(ExpressionScope, String), ScopeCooldown>,
}

impl ExpressionCooldowns {
    fn next_turn(&mut self, scope: ExpressionScope, scope_id: &str) -> u64 {
        let entry = self
            .scopes
            .entry((scope, scope_id.to_owned()))
            .or_default();
        entry.turn += 1;
        let current = entry.turn;
        entry.cooled_until.retain(|_, until| *until > current);
        current
    }

    fn mark_used(&mut self, scope: ExpressionScope, scope_id: &str, keys: &[String], turn: u64) {
        let entry = self
            .scopes
            .entry((scope, scope_id.to_owned()))
            .or_default();
        let until = turn + COOLDOWN_TURNS + 1;
        for key in keys {
            entry.cooled_until.insert(key.clone(), until);
        }
    }

    pub(in crate::memory) fn clear_scope(&mut self, scope: ExpressionScope, scope_id: &str) {
        self.scopes.remove(&(scope, scope_id.to_owned()));
    }
}

/// Clears all `dm`-scoped learned expressions for a character card (e.g. after persona edits).
pub(crate) fn clear_card_expressions(conn: &Connection, card_id: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM learned_expressions WHERE scope_type=?1 AND scope_id=?2",
        params![ExpressionScope::Dm.as_str(), card_id],
    )
}

fn clean_text(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_blocked(text: &str) -> bool {
    let lower = text.to_lowercase();
    BLOCKED_WORDS.iter().any(|word| lower.contains(word))
}

pub(in crate::memory) fn validate(proposed: Vec<ProposedExpression>) -> Vec<ExpressionHabit> {
    let mut seen = BTreeSet::new();
    let mut accepted = Vec::new();
    for item in proposed.into_iter().take(6) {
        let situation = clean_text(&item.situation);
        let style = clean_text(&item.style);
        if !safe_field(&situation, 2..=32)
            || !safe_field(&style, 2..=48)
            || is_blocked(&situation)
            || is_blocked(&style)
        {
            continue;
        }
        let key = normalize(&style);
        if key.chars().count() < 2 || !seen.insert(key) {
            continue;
        }
        accepted.push(ExpressionHabit { situation, style });
        if accepted.len() == MAX_PER_OBSERVATION {
            break;
        }
    }
    accepted
}

pub(in crate::memory) fn persist(
    conn: &Connection,
    scope: ExpressionScope,
    scope_id: &str,
    batch_key: &str,
    items: &[ExpressionHabit],
    at: i64,
) -> DbResult<()> {
    if items.is_empty() {
        return Ok(());
    }
    let scope_name = scope.as_str();
    let mut upsert = conn.prepare_cached(
        "INSERT INTO learned_expressions(
            scope_type, scope_id, normalized, situation, style, seen_count, last_batch_key, updated_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7)
         ON CONFLICT(scope_type, scope_id, normalized) DO UPDATE SET
            situation = excluded.situation,
            style = excluded.style,
            seen_count = CASE
                WHEN learned_expressions.last_batch_key <> excluded.last_batch_key
                THEN learned_expressions.seen_count + 1
                ELSE learned_expressions.seen_count
            END,
            last_batch_key = excluded.last_batch_key,
            updated_at_ms = excluded.updated_at_ms",
    )?;
    for item in items {
        let key = normalize(&item.style);
        upsert.execute(params![
            scope_name,
            scope_id,
            key,
            item.situation,
            item.style,
            batch_key,
            at
        ])?;
    }
    conn.execute(
        "DELETE FROM learned_expressions
         WHERE scope_type=?1 AND scope_id=?2 AND normalized NOT IN (
             SELECT normalized FROM learned_expressions
             WHERE scope_type=?1 AND scope_id=?2
             ORDER BY seen_count DESC, updated_at_ms DESC LIMIT ?3
         )",
        params![scope_name, scope_id, MAX_PER_SCOPE],
    )?;
    Ok(())
}

pub(in crate::memory) fn select(
    conn: &Connection,
    cooldowns: &Mutex<ExpressionCooldowns>,
    scope: ExpressionScope,
    scope_id: &str,
    query_text: &str,
) -> DbResult<Vec<ExpressionHabit>> {
    let mut stmt = conn.prepare_cached(
        "SELECT normalized, situation, style, seen_count, updated_at_ms
         FROM learned_expressions
         WHERE scope_type=?1 AND scope_id=?2 AND seen_count>=2
         ORDER BY updated_at_ms DESC LIMIT 24",
    )?;
    let rows = stmt
        .query_map(params![scope.as_str(), scope_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut guard = cooldowns.lock().expect("expression cooldowns");
    let turn = guard.next_turn(scope, scope_id);
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let query_terms = terms(query_text);
    let scope_entry = guard.scopes.entry((scope, scope_id.to_owned())).or_default();
    let active_keys: BTreeSet<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    scope_entry
        .term_cache
        .retain(|key, _| active_keys.contains(key.as_str()));
    let mut candidates = Vec::with_capacity(rows.len());
    for (key, situation, style, seen_count, updated_at_ms) in rows {
        if scope_entry
            .cooled_until
            .get(&key)
            .is_some_and(|until| turn < *until)
        {
            continue;
        }
        let expr_terms = match scope_entry.term_cache.get(&key) {
            Some((cached_at, cached)) if *cached_at == updated_at_ms => cached,
            _ => {
                let mut built = terms(&situation);
                built.extend(terms(&style));
                &scope_entry
                    .term_cache
                    .entry(key.clone())
                    .insert_entry((updated_at_ms, built))
                    .into_mut()
                    .1
            }
        };
        let overlap = expr_terms.intersection(&query_terms).count();
        candidates.push((overlap, seen_count, updated_at_ms, key, situation, style));
    }
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    candidates.sort_by(|a, b| (b.0, b.1, b.2).cmp(&(a.0, a.1, a.2)));
    // Do not seed an unrelated mannerism just because it has cooled down.
    let take = candidates
        .iter()
        .take(2)
        .take_while(|item| item.0 > 0)
        .count();
    let picked: Vec<_> = candidates.into_iter().take(take).collect();
    let used_keys: Vec<String> = picked.iter().map(|item| item.3.clone()).collect();
    guard.mark_used(scope, scope_id, &used_keys, turn);
    Ok(picked
        .into_iter()
        .map(|(_, _, _, _, situation, style)| ExpressionHabit { situation, style })
        .collect())
}
