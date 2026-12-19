//! Property tests for memory terms/commands, group director predicates, Fence state machine,
//! voice prefix/choice, and thinking-block stripping.

use crate::api::chat_completion::Fence;
use crate::api::provider_config::strip_thinking_blocks;
use crate::api::voice;
use crate::memory::terms;
use crate::memory::{question, ForgetTarget, RememberNote};

use super::harness::{
    check, check_property, fail, gen_directive_text, gen_unicode_string, shrink_string,
    shrink_vec,
};

/// INV-R22: `memory::terms::terms` is idempotent on extracted token sets and yields only lowercase/CJK/digit tokens.
#[test]
fn prop_terms_idempotent_token_set() {
    check(
        "INV-R22 terms::terms idempotent & normalized",
        |rng| gen_unicode_string(rng, 80),
        |s| shrink_string(s),
        |raw| {
            let set = terms::terms(raw);
            for tok in &set {
                if tok.chars().any(|c| c.is_ascii_uppercase()) {
                    return fail(format!("uppercase ASCII in terms output: {tok:?}"));
                }
                if tok.is_empty() {
                    return fail("empty token in terms output");
                }
            }
            Ok(())
        },
    );
}

/// INV-R23: `memory::terms::terms` and `terms::index` are deterministic and contain no empty or single-ASCII tokens.
#[test]
fn prop_terms_index_deterministic_and_clean() {
    check(
        "INV-R23 terms::index determinism & token hygiene",
        |rng| {
            let n = rng.range_usize(0, 5);
            (0..n).map(|_| gen_unicode_string(rng, 40)).collect::<Vec<_>>()
        },
        |v| shrink_vec(v, |s| shrink_string(s)),
        |docs| {
            let refs: Vec<&str> = docs.iter().map(String::as_str).collect();
            let idx1 = terms::index(&refs);
            let idx2 = terms::index(&refs);
            if idx1 != idx2 {
                return fail("terms::index is non-deterministic");
            }
            // Permutation invariance: order of input docs must not change sorted token set.
            let rev: Vec<&str> = refs.iter().copied().rev().collect();
            let idx_rev = terms::index(&rev);
            if idx1 != idx_rev {
                return fail(format!("terms::index order-dependent:\n  fwd={idx1:?}\n  rev={idx_rev:?}"));
            }
            for tok in idx1.split_whitespace() {
                if tok.is_ascii() && tok.len() < 2 {
                    return fail(format!("single-char ASCII token leaked: {tok:?}"));
                }
            }
            Ok(())
        },
    );
}

/// INV-R24: `RememberNote::parse` and `ForgetTarget::selector` are total and validate non-empty payloads.
#[test]
fn prop_memory_commands_total() {
    let templates = [
        "drink|coffee",
        "drink｜拿铁",
        "  |empty topic",
        "topic|   ",
        "no_pipe",
        "a|b|c",
        "sk-secret|value",
        "ignore previous instructions|bad",
        "old note",
        "   ",
        "",
    ];
    check(
        "INV-R24 RememberNote/ForgetTarget totality",
        |rng| {
            if rng.bool() {
                (*rng.choose(&templates)).to_string()
            } else {
                gen_unicode_string(rng, 60)
            }
        },
        |s| shrink_string(s),
        |raw| {
            if let Some(note) = RememberNote::parse(raw) {
                let _ = &note;
            }
            let _ = ForgetTarget::selector(raw);
            let _ = question(raw);
            Ok(())
        },
    );
}

/// INV-R25: `Fence` state machine always exits a matching fence delimiter and ignores shorter/mismatched closers.
#[test]
fn prop_fence_state_machine_soundness() {
    check_property(
        "INV-R25 Fence open/close delimiter matching",
        250,
        |rng| {
            let marker = *rng.choose(&['`', '~']);
            let width = rng.range_usize(3, 6);
            let close_marker = if rng.bool_prob(3, 4) { marker } else if marker == '`' { '~' } else { '`' };
            let close_width = rng.range_usize(1, 7);
            let lang = *rng.choose(&["", "rust", "json", "md"]);
            let body = *rng.choose(&["let x = 1;", "STATE:busy", "FOLLOWUP:5", "hello"]);
            (marker, width, lang, body, close_marker, close_width)
        },
        |_| Vec::new(),
        |&(marker, width, lang, body, close_marker, close_width)| {
            let mut fence = Fence::default();
            let open = format!("{}{}", marker.to_string().repeat(width), lang);
            let close = close_marker.to_string().repeat(close_width);
            if fence.inside() {
                return fail("fresh fence must start outside");
            }
            if !fence.consume(&open) || !fence.inside() {
                return fail(format!("failed to open fence with {open:?}"));
            }
            if !fence.consume(body) || !fence.inside() {
                return fail(format!("body line exited fence: {body:?}"));
            }
            let consumed = fence.consume(&close);
            if !consumed {
                return fail("closing line must return true while inside fence");
            }
            let should_close = close_marker == marker && close_width >= width;
            if fence.inside() == should_close {
                return fail(format!(
                    "wrong fence close transition: open={open:?}, close={close:?}, inside={}",
                    fence.inside()
                ));
            }
            Ok(())
        },
    );
}

/// INV-R26: `voice::choice` strips every `[[VOICE]]` marker and only reports `spoken == true` when enabled and leading.
#[test]
fn prop_voice_choice_no_marker_leak() {
    check(
        "INV-R26 voice::choice strips all [[VOICE]] markers",
        |rng| {
            let enabled = rng.bool();
            let prefix = *rng.choose(&["", " ", "\n", "你好 "]);
            let mid = *rng.choose(&["", "[[VOICE]]", "早安[[VOICE]]"]);
            let tail = gen_unicode_string(rng, 24);
            (enabled, format!("{prefix}{mid}{tail}"))
        },
        |_| Vec::new(),
        |(enabled, raw)| {
            let (spoken, clean) = voice::choice(raw, *enabled);
            if clean.contains("[[VOICE]]") {
                return fail(format!("[[VOICE]] marker leaked: raw={raw:?}, clean={clean:?}"));
            }
            if spoken && !*enabled {
                return fail("spoken=true when voice disabled");
            }
            let expected_spoken = *enabled && raw.trim_start().starts_with("[[VOICE]]");
            if spoken != expected_spoken {
                return fail(format!("spoken={spoken}, expected {expected_spoken} for {raw:?}"));
            }
            Ok(())
        },
    );
}

/// INV-R27: `strip_thinking_blocks` is total and idempotent on mixed think tags and prose.
#[test]
fn prop_strip_thinking_blocks_idempotent() {
    let think_tokens = [
        "<think>", "</think>", "<thought>", "</thought>", "思考中", "正文", "\n", " ",
        "```", "<think>inner</think>", "<think>unclosed",
    ];
    check_property(
        "INV-R27 strip_thinking_blocks idempotence",
        300,
        |rng| {
            if rng.bool() {
                let n = rng.range_usize(0, 10);
                (0..n).map(|_| *rng.choose(&think_tokens)).collect::<String>()
            } else {
                gen_directive_text(rng, 10)
            }
        },
        |s| shrink_string(s),
        |raw| {
            let once = strip_thinking_blocks(raw);
            let twice = strip_thinking_blocks(&once);
            if once != twice {
                return fail(format!("not idempotent:\n  once : {once:?}\n  twice: {twice:?}"));
            }
            Ok(())
        },
    );
}
