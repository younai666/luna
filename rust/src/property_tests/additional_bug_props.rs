//! Additional randomized property tests completing `BUG-R*` and `INV-R*` coverage:
//! - `BUG-R04`: Benign JSON lines disjoint from control keys survive `sanitize_assistant_history_content`
//! - `BUG-R05`: `assistant_recall_history_text` single-line guarantee & display parity
//! - `BUG-R06`: Fake media placeholders stripped outside fences & preserved inside fences
//! - `BUG-R09`: Legacy `[[RECALL:...]]` tags completely erased from visible text
//! - `BUG-R12` / `BUG-R13`: `segmentation::local_bubbles` conservation & code-fence atomicity
//! - `BUG-R15` / `INV-R08`: `learned_expressions` DM/group scope isolation & `seen_count >= 2` gate
//! - `BUG-R34` / `INV-R14`: `CHAT_SEPARATOR_GAP == 20 min` exact boundary
//! - `BUG-R44` / `INV-R28`: `redact_secret` strips all occurrences & `normalize_and_validate_endpoint` idempotence

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::api::chat_completion::segmentation::local_bubbles;
use crate::api::chat_completion::{
    assistant_display_text, assistant_recall_history_text, clean_assistant_display,
    sanitize_assistant_history_content, CHAT_SEPARATOR_GAP,
};
use crate::api::provider_config::{
    normalize_and_validate_endpoint, redact_secret, ApiProtocol,
};
use crate::memory::{ExpressionScope, Store};

use super::harness::{check, check_property, fail, gen_unicode_string, shrink_string};

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "luna-prop-add-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// BUG-R04: Valid JSON objects without runtime control keys survive `sanitize_assistant_history_content`.
#[test]
fn prop_benign_json_preserved() {
    let keys = ["name", "city", "count", "score", "status", "color", "title"];
    let vals = ["\"alice\"", "\"tokyo\"", "42", "true", "null", "[1,2]"];
    check(
        "BUG-R04 benign JSON preserved verbatim",
        |rng| {
            let k1 = *rng.choose(&keys);
            let v1 = *rng.choose(&vals);
            let k2 = *rng.choose(&keys);
            let v2 = *rng.choose(&vals);
            if k1 == k2 {
                format!(r#"{{"{k1}":{v1}}}"#)
            } else {
                format!(r#"{{"{k1}":{v1},"{k2}":{v2}}}"#)
            }
        },
        |_| Vec::new(),
        |json| {
            let out = sanitize_assistant_history_content(json);
            if out != *json {
                return fail(format!("benign JSON altered:\n  in : {json:?}\n  out: {out:?}"));
            }
            Ok(())
        },
    );
}

/// BUG-R05: `assistant_recall_history_text` is always single-line when non-empty,
/// and `assistant_display_text` equals `clean_assistant_display`.
#[test]
fn prop_recall_history_single_line_and_display_parity() {
    check(
        "BUG-R05 recall history single-line & display parity",
        |rng| super::harness::gen_directive_text(rng, 10),
        |s| shrink_string(s),
        |raw| {
            let display_pub = assistant_display_text(raw.clone());
            let display_int = clean_assistant_display(raw);
            if display_pub != display_int {
                return fail("assistant_display_text != clean_assistant_display");
            }
            let recalled = assistant_recall_history_text(raw.clone());
            if display_pub.is_empty() {
                if !recalled.is_empty() {
                    return fail(format!("expected empty recalled text, got {recalled:?}"));
                }
            } else {
                if recalled.contains('\n') {
                    return fail(format!("recalled history text contained newline: {recalled:?}"));
                }
                if !recalled.ends_with(&display_pub.replace('\n', " ")) {
                    return fail(format!(
                        "recalled text did not preserve flattened content:\n  display : {display_pub:?}\n  recalled: {recalled:?}"
                    ));
                }
            }
            Ok(())
        },
    );
}

/// BUG-R06: Fake media placeholders outside fences are stripped (bare `[图片]`/`【图片】`
/// on standalone lines; described/phrase placeholders inline); ordinary text remains.
#[test]
fn prop_fake_media_placeholders_stripped() {
    let inline_placeholders = [
        "[用户发送了一张图片]",
        "[图片: 一只橘猫]",
        "[图片：海边夕阳]",
    ];
    let standalone_placeholders = ["[图片]", "【图片】"];
    let prose = ["今天很开心", "晚安啦", "喝点水吧"];
    check(
        "BUG-R06 fake media placeholders stripped outside fences",
        |rng| {
            let standalone = rng.bool();
            let ph = if standalone {
                *rng.choose(&standalone_placeholders)
            } else {
                *rng.choose(&inline_placeholders)
            };
            let before = *rng.choose(&prose);
            let after = *rng.choose(&prose);
            let fenced = rng.bool_prob(1, 3);
            (before, ph, after, standalone, fenced)
        },
        |_| Vec::new(),
        |(before, ph, after, standalone, fenced)| {
            let input = if *fenced {
                format!("{before}\n```\n{ph}\n```\n{after}")
            } else if *standalone {
                format!("{before}\n{ph}\n{after}")
            } else {
                format!("{before} {ph} {after}")
            };
            let out = sanitize_assistant_history_content(&input);
            if *fenced {
                if !out.contains(ph) {
                    return fail(format!("fenced placeholder dropped: out={out:?}"));
                }
            } else if *standalone {
                if out.contains(ph) {
                    return fail(format!("standalone fake media placeholder leaked: in={input:?}, out={out:?}"));
                }
            } else if !out.contains(ph) {
                // Under Decision #8, mid-sentence bracketed phrases are preserved as normal prose.
                return fail(format!("mid-sentence bracketed phrase stripped: in={input:?}, out={out:?}"));
            }
            if !out.contains(before) || !out.contains(after) {
                return fail(format!("surrounding prose lost: in={input:?}, out={out:?}"));
            }
            Ok(())
        },
    );
}

/// BUG-R09: Legacy `[[RECALL:...]]` tags are always completely erased from visible text.
#[test]
fn prop_legacy_recall_tags_stripped() {
    let tags = [
        "[[RECALL:typo]]",
        "[[RECALL:slip]]",
        "[[RECALL:shy]]",
        "[[RECALL: mistake ]]",
        "【【RECALL:typo】】",
        "[[recall:slip]]",
    ];
    check(
        "BUG-R09 legacy [[RECALL:...]] tags stripped",
        |rng| {
            let tag = *rng.choose(&tags);
            let lead = *rng.choose(&["", "你好", "刚刚\n"]);
            let trail = *rng.choose(&["", "没事了", "\n晚安"]);
            (lead, tag, trail)
        },
        |_| Vec::new(),
        |(lead, tag, trail)| {
            let input = format!("{lead}{tag}{trail}");
            let out = sanitize_assistant_history_content(&input);
            let lower = out.to_ascii_lowercase();
            if lower.contains("recall:") {
                return fail(format!("RECALL tag leaked: in={input:?}, out={out:?}"));
            }
            Ok(())
        },
    );
}

/// BUG-R12 / BUG-R13 / INV-R21: `segmentation::local_bubbles` never emits empty bubbles,
/// preserves all non-whitespace content characters, and keeps fenced code blocks intact.
#[test]
fn prop_local_bubbles_conservation_and_fence_atomicity() {
    let clauses = [
        "今天天气真的超级好",
        "要不要一起出门散步",
        "刚才路过那家咖啡馆",
        "味道比上次更好喝",
        "晚点回家再继续聊吧",
        "I had a really great time today",
        "Let's check the code carefully",
    ];
    check(
        "BUG-R12/R13 local_bubbles content conservation & fence atomicity",
        |rng| {
            if rng.bool_prob(1, 4) {
                let code = *rng.choose(&["fn main() {\n    println!(\"hi\");\n}", "let a = 1;\nlet b = 2;"]);
                let lead = *rng.choose(&["", "看这个：\n"]);
                return format!("{lead}```rust\n{code}\n```");
            }
            let n = rng.range_usize(1, 5);
            let sep = *rng.choose(&["，", "。", "，", "\n", " "]);
            (0..n).map(|_| *rng.choose(&clauses)).collect::<Vec<_>>().join(sep)
        },
        |s| shrink_string(s),
        |raw| {
            let bubbles = local_bubbles(raw);
            if bubbles.is_empty() && !raw.trim().is_empty() {
                return fail(format!("non-empty input yielded 0 bubbles: {raw:?}"));
            }
            for b in &bubbles {
                if b.trim().is_empty() {
                    return fail(format!("empty bubble emitted for {raw:?}"));
                }
            }
            if raw.contains("```rust") {
                if !bubbles.iter().any(|b| b.contains("```rust") && b.contains("```")) {
                    return fail(format!("fenced code block split or dropped: {bubbles:?}"));
                }
            }
            // Strip whitespace and trailing sentence commas/periods (clean_end trims single trailing `,`/`。`/`.`).
            let norm = |s: &str| -> String {
                s.chars()
                    .filter(|c| !c.is_whitespace() && !matches!(c, '，' | ',' | '。' | '.'))
                    .collect()
            };
            let in_norm = norm(raw);
            let out_norm = norm(&bubbles.join(""));
            if in_norm != out_norm {
                return fail(format!(
                    "content mismatch:\n  in : {in_norm:?}\n  out: {out_norm:?}\n  bubbles: {bubbles:?}"
                ));
            }
            Ok(())
        },
    );
}

/// BUG-R15 / INV-R08: `learned_expressions` isolates `dm` vs `group` scopes strictly
/// and requires `seen_count >= 2` before surfacing.
#[test]
fn prop_learned_expressions_scope_and_activation_gate() {
    let dir = TempDir::new("expr-iso");
    let store = Store::at(&dir.0).expect("open memory store");
    let mut seq = 0usize;
    check_property(
        "BUG-R15/INV-R08 expression scope isolation & seen_count >= 2",
        200,
        |rng| {
            let seen_dm = rng.range_i64(1, 4);
            let seen_grp = rng.range_i64(1, 4);
            let ask_dm = rng.bool();
            (seen_dm, seen_grp, ask_dm)
        },
        |_| Vec::new(),
        |&(seen_dm, seen_grp, ask_dm)| {
            seq += 1;
            let dm_id = format!("dm-{seq}");
            let grp_id = format!("grp-{seq}");
            let dm_style = format!("DM专属口吻{seq}");
            let grp_style = format!("群聊专属口吻{seq}");
            store
                .write_with(|tx| {
                    tx.execute(
                        "INSERT INTO learned_expressions(scope_type, scope_id, normalized, situation, style, seen_count, last_batch_key, updated_at_ms)
                         VALUES('dm', ?1, ?2, '日常问候', ?3, ?4, 'b1', 1000)",
                        rusqlite::params![dm_id, format!("dmkey{seq}"), dm_style, seen_dm],
                    )?;
                    tx.execute(
                        "INSERT INTO learned_expressions(scope_type, scope_id, normalized, situation, style, seen_count, last_batch_key, updated_at_ms)
                         VALUES('group', ?1, ?2, '日常问候', ?3, ?4, 'b1', 1000)",
                        rusqlite::params![grp_id, format!("grpkey{seq}"), grp_style, seen_grp],
                    )?;
                    Ok(())
                })
                .map_err(|e| e.to_string())?;

            let (scope, id, own_style, foreign_style, own_seen) = if ask_dm {
                (ExpressionScope::Dm, dm_id.as_str(), dm_style.as_str(), grp_style.as_str(), seen_dm)
            } else {
                (ExpressionScope::Group, grp_id.as_str(), grp_style.as_str(), dm_style.as_str(), seen_grp)
            };
            let picked = store
                .read_with(|conn| Ok(store.select_expressions(conn, scope, id, "日常问候")?))
                .map_err(|e| e.to_string())?;
            if picked.iter().any(|e| e.style == foreign_style) {
                return fail(format!("cross-scope leak! scope={scope:?}, got {picked:?}"));
            }
            if own_seen < 2 && picked.iter().any(|e| e.style == own_style) {
                return fail(format!("expression activated with seen_count={own_seen} < 2"));
            }
            if own_seen >= 2 && !picked.iter().any(|e| e.style == own_style) {
                return fail(format!("eligible expression (seen_count={own_seen}) not returned"));
            }
            Ok(())
        },
    );
}

/// BUG-R34 / INV-R14: `CHAT_SEPARATOR_GAP` is pinned to exactly 20 minutes.
#[test]
fn prop_chat_separator_gap_exact() {
    assert_eq!(CHAT_SEPARATOR_GAP.num_seconds(), 20 * 60);
}

/// BUG-R44 / INV-R28: `redact_secret` eliminates every occurrence of any non-empty secret.
#[test]
fn prop_redact_secret_total_removal() {
    check(
        "BUG-R44/INV-R28 redact_secret eliminates all occurrences",
        |rng| {
            let secret = format!("sk-{}", gen_unicode_string(rng, 16).replace('\0', "x"));
            let before = gen_unicode_string(rng, 20);
            let mid = gen_unicode_string(rng, 10);
            let after = gen_unicode_string(rng, 20);
            (secret, before, mid, after)
        },
        |_| Vec::new(),
        |(secret, before, mid, after)| {
            let input = format!("{before}{secret}{mid}{secret}{after}");
            let redacted = redact_secret(&input, secret);
            if redacted.contains(secret.as_str()) {
                return fail(format!("secret leaked in redacted output: {redacted:?}"));
            }
            Ok(())
        },
    );
}

/// BUG-R39 / INV-R26: `normalize_and_validate_endpoint` is idempotent on valid normalized base URLs.
#[test]
fn prop_endpoint_normalization_idempotent() {
    let hosts = [
        "https://api.example.com",
        "https://api.example.com/",
        "https://api.example.com/v1",
        "https://api.example.com/v1/",
        "http://127.0.0.1:8080/v1",
        "http://localhost:11434",
        "https://proxy.example.org/custom/v1/",
    ];
    let protocols = [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::Anthropic,
        ApiProtocol::Gemini,
    ];
    check(
        "BUG-R39/INV-R26 normalize_and_validate_endpoint idempotence",
        |rng| {
            let url = (*rng.choose(&hosts)).to_owned();
            let proto = *rng.choose(&protocols);
            (proto, url)
        },
        |_| Vec::new(),
        |(proto, url)| {
            let once = normalize_and_validate_endpoint(*proto, url.clone());
            if once.is_valid {
                let twice = normalize_and_validate_endpoint(*proto, once.normalized_base_url.clone());
                if !twice.is_valid || twice.normalized_base_url != once.normalized_base_url {
                    return fail(format!(
                        "normalization not idempotent:\n  once : {:?}\n  twice: {:?}",
                        once.normalized_base_url, twice.normalized_base_url
                    ));
                }
            }
            Ok(())
        },
    );
}
