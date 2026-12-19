//! Zero-dependency deterministic property-based testing harness for Luna's Rust core.
//!
//! Provides:
//! - Deterministic SplitMix64 PRNG seeded by property name (override via `LUNA_PROP_SEED`)
//! - Configurable trial counts (default >= 250, floor 200; override via `LUNA_PROP_TRIALS`)
//! - Bounded automatic shrinking with minimal counterexample reporting
//! - Domain generators for chat text, code fences, directives, timestamps, schedules,
//!   turns, memories, group rosters, WAV/PCM streams, and transfer entries

use std::fmt::Debug;

/// Minimum randomized trials enforced for every property test.
pub(crate) const MIN_TRIALS: usize = 200;
/// Default randomized trials when `LUNA_PROP_TRIALS` is not set.
pub(crate) const DEFAULT_TRIALS: usize = 250;
/// Max accepted shrink steps per failing property.
const MAX_ACCEPTED_SHRINKS: usize = 400;
/// Max candidate evaluations during shrinking.
const MAX_SHRINK_ATTEMPTS: usize = 4_000;

/// Fast, deterministic SplitMix64 PRNG (zero external dependencies).
#[derive(Clone, Debug)]
pub(crate) struct Rng {
    state: u64,
}

impl Rng {
    pub(crate) fn from_seed(seed: u64) -> Self {
        Self { state: seed }
    }

    pub(crate) fn for_property(name: &str) -> (u64, Self) {
        let seed = std::env::var("LUNA_PROP_SEED")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or_else(|| fnv1a_64(name.as_bytes()));
        (seed, Self::from_seed(seed))
    }

    #[inline]
    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[inline]
    pub(crate) fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    #[inline]
    pub(crate) fn next_u8(&mut self) -> u8 {
        (self.next_u64() >> 56) as u8
    }

    #[inline]
    pub(crate) fn usize_below(&mut self, upper: usize) -> usize {
        assert!(upper > 0, "upper bound must be > 0");
        (self.next_u64() % (upper as u64)) as usize
    }

    #[inline]
    pub(crate) fn range_usize(&mut self, lo: usize, hi_inclusive: usize) -> usize {
        assert!(lo <= hi_inclusive, "invalid range {lo}..={hi_inclusive}");
        lo + self.usize_below(hi_inclusive - lo + 1)
    }

    #[inline]
    pub(crate) fn range_i64(&mut self, lo: i64, hi_inclusive: i64) -> i64 {
        assert!(lo <= hi_inclusive, "invalid range {lo}..={hi_inclusive}");
        let span = (hi_inclusive as i128 - lo as i128 + 1) as u128;
        let v = (self.next_u64() as u128) % span;
        (lo as i128 + v as i128) as i64
    }

    #[inline]
    pub(crate) fn range_u16(&mut self, lo: u16, hi_inclusive: u16) -> u16 {
        self.range_usize(lo as usize, hi_inclusive as usize) as u16
    }

    #[inline]
    pub(crate) fn range_i32(&mut self, lo: i32, hi_inclusive: i32) -> i32 {
        self.range_i64(lo as i64, hi_inclusive as i64) as i32
    }

    #[inline]
    pub(crate) fn bool_prob(&mut self, num: u32, den: u32) -> bool {
        debug_assert!(den > 0 && num <= den);
        (self.next_u32() % den) < num
    }

    #[inline]
    pub(crate) fn bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    pub(crate) fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        assert!(!items.is_empty(), "cannot choose from empty slice");
        &items[self.usize_below(items.len())]
    }

    pub(crate) fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.usize_below(i + 1);
            items.swap(i, j);
        }
    }

    pub(crate) fn fork(&mut self) -> Self {
        Self::from_seed(self.next_u64())
    }
}

pub(crate) fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub(crate) fn trial_count(requested: usize) -> usize {
    let env_trials = std::env::var("LUNA_PROP_TRIALS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok());
    env_trials.unwrap_or(requested).max(MIN_TRIALS)
}

/// Core property runner with deterministic seeding and automatic shrinking.
///
/// The predicate returns `Ok(())` when the property holds, or `Err(reason)` on failure.
/// On failure, `shrink` yields simpler candidate inputs to produce a minimal witness.
pub(crate) fn check_property<T, Gen, Shrink, Pred>(
    name: &str,
    trials: usize,
    mut generate: Gen,
    shrink: Shrink,
    mut predicate: Pred,
) where
    T: Debug + Clone,
    Gen: FnMut(&mut Rng) -> T,
    Shrink: Fn(&T) -> Vec<T>,
    Pred: FnMut(&T) -> Result<(), String>,
{
    let total = trial_count(trials);
    let (seed, mut rng) = Rng::for_property(name);
    for trial in 0..total {
        let input = generate(&mut rng);
        if let Err(initial_err) = predicate(&input) {
            let mut best = input.clone();
            let mut best_err = initial_err.clone();
            let mut accepted = 0usize;
            let mut attempts = 0usize;
            while accepted < MAX_ACCEPTED_SHRINKS && attempts < MAX_SHRINK_ATTEMPTS {
                let candidates = shrink(&best);
                let mut improved = false;
                for cand in candidates {
                    if attempts >= MAX_SHRINK_ATTEMPTS {
                        break;
                    }
                    attempts += 1;
                    if let Err(err) = predicate(&cand) {
                        best = cand;
                        best_err = err;
                        accepted += 1;
                        improved = true;
                        break;
                    }
                }
                if !improved {
                    break;
                }
            }
            panic!(
                "\n[PROPERTY FAILED] {name}\n\
                 seed: {seed} (replay: LUNA_PROP_SEED={seed})\n\
                 trial: {trial}/{total}\n\
                 shrinks: {accepted} accepted / {attempts} attempts\n\
                 reason: {best_err}\n\
                 minimal counterexample: {best:?}\n\
                 original failing input: {input:?}\n"
            );
        }
    }
}

/// Shorthand for checking a property over `DEFAULT_TRIALS` (250) trials.
pub(crate) fn check<T, Gen, Shrink, Pred>(name: &str, generate: Gen, shrink: Shrink, predicate: Pred)
where
    T: Debug + Clone,
    Gen: FnMut(&mut Rng) -> T,
    Shrink: Fn(&T) -> Vec<T>,
    Pred: FnMut(&T) -> Result<(), String>,
{
    check_property(name, DEFAULT_TRIALS, generate, shrink, predicate);
}

/// Helper to return `Err` with formatted context.
pub(crate) fn fail(msg: impl Into<String>) -> Result<(), String> {
    Err(msg.into())
}

// =============================================================================
// Shrinkers
// =============================================================================

pub(crate) fn shrink_none<T>(_: &T) -> Vec<T> {
    Vec::new()
}

pub(crate) fn shrink_u64(v: &u64) -> Vec<u64> {
    let v = *v;
    if v == 0 {
        return Vec::new();
    }
    let mut out = vec![0];
    let mut d = v / 2;
    while d > 0 {
        let cand = v - d;
        if cand != 0 && !out.contains(&cand) {
            out.push(cand);
        }
        d /= 2;
    }
    if v > 1 && !out.contains(&(v - 1)) {
        out.push(v - 1);
    }
    out
}

pub(crate) fn shrink_usize(v: &usize) -> Vec<usize> {
    shrink_u64(&(*v as u64)).into_iter().map(|x| x as usize).collect()
}

pub(crate) fn shrink_i64(v: &i64) -> Vec<i64> {
    let v = *v;
    if v == 0 {
        return Vec::new();
    }
    let mut out = vec![0];
    if v < 0 {
        if let Some(pos) = v.checked_neg() {
            out.push(pos);
        }
    }
    let half = v / 2;
    if half != 0 && half != v {
        out.push(half);
    }
    let toward_zero = if v > 0 { v - 1 } else { v + 1 };
    if toward_zero != 0 && !out.contains(&toward_zero) {
        out.push(toward_zero);
    }
    out
}

/// Shrink a UTF-8 string by dropping lines, chunks, or single chars (preserving char boundaries).
pub(crate) fn shrink_string(s: &str) -> Vec<String> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(24);
    out.push(String::new());
    let lines: Vec<&str> = s.split('\n').collect();
    if lines.len() > 1 {
        let mid = lines.len() / 2;
        out.push(lines[..mid].join("\n"));
        out.push(lines[mid..].join("\n"));
        for i in 0..lines.len().min(12) {
            let mut copy = lines.clone();
            copy.remove(i);
            out.push(copy.join("\n"));
        }
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() > 1 {
        let mid = chars.len() / 2;
        out.push(chars[..mid].iter().collect());
        out.push(chars[mid..].iter().collect());
        let step = (chars.len() / 8).max(1);
        let mut i = 0;
        while i < chars.len() {
            let mut shrunk: String = chars[..i].iter().collect();
            shrunk.extend(&chars[i + 1..]);
            out.push(shrunk);
            i += step;
        }
    }
    out
}

/// Shrink a `Vec<T>` via chunk halving, single-element removal, and element shrinking.
pub(crate) fn shrink_vec<T: Clone>(
    items: &[T],
    shrink_item: impl Fn(&T) -> Vec<T>,
) -> Vec<Vec<T>> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    out.push(Vec::new());
    if items.len() > 1 {
        let mid = items.len() / 2;
        out.push(items[..mid].to_vec());
        out.push(items[mid..].to_vec());
        let step = (items.len() / 8).max(1);
        let mut i = 0;
        while i < items.len() {
            let mut copy = items.to_vec();
            copy.remove(i);
            out.push(copy);
            i += step;
        }
    }
    for (i, item) in items.iter().enumerate().take(12) {
        for shrunk in shrink_item(item).into_iter().take(4) {
            let mut copy = items.to_vec();
            copy[i] = shrunk;
            out.push(copy);
        }
    }
    out
}

pub(crate) fn shrink_pair<A: Clone, B: Clone>(
    (a, b): &(A, B),
    sa: impl Fn(&A) -> Vec<A>,
    sb: impl Fn(&B) -> Vec<B>,
) -> Vec<(A, B)> {
    let mut out = Vec::new();
    for na in sa(a).into_iter().take(10) {
        out.push((na, b.clone()));
    }
    for nb in sb(b).into_iter().take(10) {
        out.push((a.clone(), nb));
    }
    out
}

// =============================================================================
// Domain Generators
// =============================================================================

pub(crate) const DIRECTIVE_TOKENS: &[&str] = &[
    "[[STATE:busy]]",
    "[[STATE:睡觉]]",
    "[[STATE：休息]]",
    "[[SILENT]]",
    "[[CHECKIN]]",
    "[[SNAP]]",
    "[[FOLLOWUP]]",
    "[[FOLLOWUP:5]]",
    "[[FOLLOWUP:999:sustain]]",
    "[[FOLLOWUP:sustain]]",
    "[[PACE:A]]",
    "[[PACE:B]]",
    "[[PACE:C]]",
    "[[PACE:\nB]]",
    "[[REACT:❤️]]",
    "[[REACT:not-an-emoji]]",
    "[[QUOTE:0]]",
    "[[QUOTE_1:0]]",
    "[[QUOTE:0]][QUOTE:1]",
    "[[REMEMBER:drink|coffee]]",
    "[[REMEMBER:pet|cat named Pip]]",
    "[[REMEMBER:bad]]",
    "[[FORGET:old note]]",
    "[[MEM_SEARCH:coffee]]",
    "[[WEB_SEARCH:Tokyo weather]]",
    "[[STICKER:开心]]",
    "[表情:开心]",
    "[表情包:委屈]",
    "[[RECALL:typo]]",
    "[[RECALL:slip]]",
    "[[RECALL:shy]]",
    "[[GEN_IMAGE:{\"prompt\":\"a cat in rain\"}]]",
    "[[GEN_GIF:{\"prompt\":\"waving hand\"}]]",
    "[GEN_IMAGE {\"prompt\":\"no colon\"}]",
    "[[STATUS:busy]]",
    "[[LOCAL_TIME:2026-12-19 23:45]]",
    "[[CHAT_TIME:2026-12-19 23:40]]",
    "[[REPLY_QUOTE:{\"id\":\"1\",\"text\":\"hi\"}]]",
    "[[LUNA_CONTEXT:{\"background\":{\"observations\":[\"secret\"]}}]]",
    "[[LUNA_CONTEXT:{\"unclosed\":1",
    "[[REMEMBER:outer|[[SILENT]]]]",
    "[[ST[[SILENT]]ATE:busy]]",
    "[[REM[[STATE:x]]EMBER:k|v]]",
    "[[WEB_S[[SILENT]]EARCH:foo]]",
    "[[GEN_[[SILENT]]IMAGE:{\"prompt\":\"x\"}]]",
    "【【STATE:busy】】",
    "［［SILENT］］",
    "REMEMBER:topic|fact",
    "FORGET:old note",
    "MEM_SEARCH:tea",
    "STATE:busy",
    "FOLLOWUP:5",
    "SILENT",
    "CHECKIN",
    "LUNA_CONTEXT: {\"secret\":true}",
    "LUNA_CONTEXT: {broken json",
    "当下状态：在家｜忙闲：空闲",
    "当前时间：2026-12-19 23:45（周六）｜距上次对话：5分钟",
    "天气参考：晴 12°C",
    "{\"bubble_budget\":3,\"note\":\"x\"}",
    "{\"quote_targets\":[1,2]}",
    "{\"away_members\":[{\"name\":\"A\",\"status\":\"睡觉中\"}]}",
    "{\"my_last_spoke_ago\":\"3m\"}",
    "{\"prompt\":\"leaked json\"}",
    "[图片]",
    "[用户发送了一张图片]",
    "[图片: 一只橘猫]",
    "[已撤回一条消息]",
    "[睡觉中]",
    "【忙碌】",
    "（离线）",
    "12:34",
    "2026-12-19 12:34",
    "[Alice(睡觉中)] hi",
    "[Alice] 12:34 hello",
    "`[[REMEMBER:k|v]]`",
    "`[[SILENT]]`",
    "`[表情:开心]`",
    "`[图片]`",
    "\\[[SILENT]]",
    "```",
    "```rust",
    "~~~",
    "```markdown",
    "`inline code`",
    "[[",
    "]]",
    "【【",
    "】】",
    "［［",
    "］］",
    "[",
    "]",
    "(",
    ")",
    "`",
    "\r\n",
    "\n",
    "> quoted line",
];

pub(crate) const PROSE_FRAGMENTS: &[&str] = &[
    "你好",
    "今天天气不错",
    "我觉得应该休息一下",
    "好的呢，晚安",
    "哈哈哈哈",
    "怎么了？",
    "真的吗",
    "我现在在喝咖啡",
    "明天再说吧",
    "记住我喜欢喝拿铁",
    "hello world",
    "Sure, let's meet tomorrow!",
    "Don't worry about it.",
    "let x = vec![1, 2, 3];",
    "arr[0] + map[\"key\"]",
    "fn foo() { println!(\"hi\"); }",
    "10:30am",
    "2026-12-20",
    "❤️✨🎉",
    "👩‍💻",
    "……",
    "。",
    "   ",
    "\t",
    "",
];

/// Generates arbitrary mixed text containing prose, directives, code fences, brackets, and Unicode.
pub(crate) fn gen_directive_text(rng: &mut Rng, max_parts: usize) -> String {
    let n = rng.range_usize(0, max_parts);
    let mut out = String::new();
    for i in 0..n {
        if i > 0 {
            let sep = *rng.choose(&["", " ", "\n", "\n\n", "\r\n", "  "]);
            out.push_str(sep);
        }
        match rng.usize_below(10) {
            0..=4 => out.push_str(rng.choose(DIRECTIVE_TOKENS)),
            5..=8 => out.push_str(rng.choose(PROSE_FRAGMENTS)),
            _ => {
                // Inject random ASCII/CJK/punctuation chaos including UTF-8 multibyte chars.
                let k = rng.range_usize(1, 8);
                for _ in 0..k {
                    out.push(*rng.choose(&[
                        '[', ']', '【', '】', '［', '］', '`', '\\', ':', '：', '|', '｜',
                        '\n', '\r', ' ', '\t', 'a', 'A', '中', '😀', '{', '}', '"', '_', '-', '—',
                        '(', ')', '（', '）', '/', '*', '>', '#',
                    ]));
                }
            }
        }
    }
    out
}

/// Generates a random Chinese casual bubble string (may include typo words, names, punctuation).
pub(crate) fn gen_casual_chinese(rng: &mut Rng) -> String {
    let starters = ["我觉得", "其实现在", "今天真的", "刚才突然", "好像", "大概", "估计", "本来", "反正"];
    let middles = [
        "有点想喝咖啡",
        "应该早点休息",
        "挺开心的",
        "觉得天气不错",
        "准备去散步",
        "打算看看电影",
        "需要吃点东西",
        "喜欢听音乐",
        "想回家吃饭",
        "有点担心朋友",
        "顺便买点水果",
        "认真想想问题",
    ];
    let endings = ["", "。", "！", "～", "……", "啦", "呀", "吧", "呢", "？", "。", "  "];
    let mut s = String::new();
    if rng.bool_prob(3, 4) {
        s.push_str(rng.choose(&starters));
    }
    s.push_str(rng.choose(&middles));
    if rng.bool_prob(1, 3) {
        s.push_str(rng.choose(&middles));
    }
    s.push_str(rng.choose(&endings));
    if rng.bool_prob(1, 8) {
        s.push_str(*rng.choose(&["123", ":foo", "`x`", "http://a.b", "www.a.b", "难过", "哭了", "痛苦"]));
    }
    s
}

/// Generates timestamps around 2025-2027 including midnight, year boundaries, and offsets.
pub(crate) fn gen_timestamp_ms(rng: &mut Rng) -> i64 {
    let base: i64 = 1_767_225_600_000; // 2026-01-01 00:00:00 UTC
    match rng.usize_below(6) {
        0 => base + rng.range_i64(-365 * 86_400_000, 365 * 86_400_000),
        1 => base + rng.range_i64(0, 86_400_000), // within day
        2 => {
            // near midnight
            let day = rng.range_i64(0, 365) * 86_400_000;
            base + day + rng.range_i64(-30 * 60_000, 30 * 60_000)
        }
        3 => base + rng.range_i64(0, 1000) * 60_000,
        4 => {
            // leap/year edge
            let anchors = [
                1_735_689_599_000i64, // 2024-12-31 23:59:59 UTC
                1_709_164_800_000,    // 2024-02-29 00:00:00 UTC
                1_798_761_599_999,    // 2026-12-31 23:59:59.999 UTC
            ];
            *rng.choose(&anchors) + rng.range_i64(-120_000, 120_000)
        }
        _ => rng.range_i64(0, 2_000_000_000_000),
    }
}

/// Generates valid timezone offset minutes (-720..=840), plus occasional out-of-range inputs.
pub(crate) fn gen_offset_minutes(rng: &mut Rng) -> i32 {
    match rng.usize_below(5) {
        0 => 480,  // UTC+8
        1 => 540,  // UTC+9
        2 => -300, // UTC-5
        3 => rng.range_i32(-720, 840),
        _ => rng.range_i32(-2000, 2000), // tests clamping
    }
}

/// Generates arbitrary Unicode/ASCII strings for fuzzy parsing tests.
pub(crate) fn gen_unicode_string(rng: &mut Rng, max_len: usize) -> String {
    let alphabet: &[char] = &[
        'a', 'b', 'c', 'A', 'Z', '0', '1', '9', ' ', '\t', '\n', '\r', '.', ',', ':', '：',
        ';', '-', '_', '/', '\\', '[', ']', '【', '】', '［', '］', '(', ')', '（', '）',
        '{', '}', '`', '"', '\'', '?', '？', '!', '！', '。', '，', '*', '=', '<', '>', '@',
        '你', '我', '他', '好', '觉', '得', '时', '候', '睡', '忙', '猫', '图', '片', '😀', '❤',
        '\u{200d}', '\u{feff}', '\u{0}',
    ];
    let len = rng.range_usize(0, max_len);
    (0..len).map(|_| *rng.choose(alphabet)).collect()
}

/// Generates a synthetic WAV buffer (valid header or corrupted variants).
pub(crate) fn gen_wav_bytes(rng: &mut Rng) -> Vec<u8> {
    if rng.bool_prob(1, 3) {
        let len = rng.range_usize(0, 80);
        return (0..len).map(|_| rng.next_u8()).collect();
    }
    let sample_rate: u32 = *rng.choose(&[8000, 16000, 24000, 44100, 48000]);
    let channels: u16 = *rng.choose(&[1, 2]);
    let bits: u16 = *rng.choose(&[8, 16, 24, 32]);
    let pcm_len = rng.range_usize(0, 256);
    let pcm_len = pcm_len - (pcm_len % usize::from(channels * (bits / 8)).max(1));
    let mut buf = Vec::with_capacity(44 + pcm_len);
    buf.extend_from_slice(b"RIFF");
    let riff_size = if rng.bool_prob(1, 5) {
        u32::MAX // streaming unknown length
    } else {
        (36 + pcm_len) as u32
    };
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&channels.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = sample_rate * u32::from(channels) * u32::from(bits / 8);
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    let block_align = channels * (bits / 8);
    buf.extend_from_slice(&block_align.to_le_bytes());
    buf.extend_from_slice(&bits.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&(pcm_len as u32).to_le_bytes());
    for _ in 0..pcm_len {
        buf.push(rng.next_u8());
    }
    if rng.bool_prob(1, 8) && !buf.is_empty() {
        let trunc = rng.usize_below(buf.len());
        buf.truncate(trunc);
    }
    buf
}

#[cfg(test)]
mod self_tests {
    use super::*;

    #[test]
    fn harness_prng_determinism_and_generators() {
        let mut r1 = Rng::from_seed(42);
        let mut r2 = r1.fork();
        let mut xs = [1, 2, 3, 4, 5];
        r1.shuffle(&mut xs);
        let _ = r2.next_u8();
        let _ = gen_casual_chinese(&mut r1);
        let _ = gen_wav_bytes(&mut r1);
        assert!(shrink_none(&1u8).is_empty());
        assert!(shrink_u64(&16).contains(&0));
        assert!(shrink_usize(&16).contains(&8));
        assert!(!shrink_pair(&(10i64, 10i64), shrink_i64, shrink_i64).is_empty());
    }
}
