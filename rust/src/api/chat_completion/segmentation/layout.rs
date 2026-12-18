use std::ops::Range;

#[derive(Default)]
pub(crate) struct Fence(Option<(char, usize)>);

impl Fence {
    pub(crate) fn inside(&self) -> bool {
        self.0.is_some()
    }

    /// True for every line of a fenced block, including both delimiters.
    pub(crate) fn consume(&mut self, line: &str) -> bool {
        let line = line.trim();
        if let Some((marker, width)) = self.0 {
            let tail = line.trim_start_matches(marker);
            if line.len() - tail.len() >= width && tail.is_empty() {
                self.0 = None;
            }
            return true;
        }
        if let Some(marker @ ('~' | '`')) = line.chars().next() {
            let tail = line.trim_start_matches(marker);
            let width = line.len() - tail.len();
            if width >= 3 && (marker == '~' || !tail.contains('`')) {
                self.0 = Some((marker, width));
                return true;
            }
        }
        false
    }
}

fn block_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    let heading = trimmed.trim_start_matches('#');
    trimmed.starts_with('>')
        || ["- ", "* ", "+ "].iter().any(|p| trimmed.starts_with(p))
        || (heading.len() != trimmed.len() && heading.starts_with(' '))
        || trimmed.matches('|').count() >= 2
        || (line.starts_with("    ") || line.starts_with('\t')) && !trimmed.is_empty()
        || trimmed.split_once(['.', ')']).is_some_and(|(n, tail)| {
            !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && tail.starts_with(' ')
        })
        || trimmed.len() >= 3
            && ['-', '=', '*', '_']
                .iter()
                .any(|&mark| trimmed.chars().all(|c| c == mark))
}

fn whole_block(text: &str) -> bool {
    let mut fence = Fence::default();
    text.lines().any(|line| {
        !fence.consume(line)
            && (block_line(line) || ["$$", "\\[", "\\]"].iter().any(|part| line.contains(part)))
    })
}

pub(in super::super) fn preserves_layout(text: &str) -> bool {
    whole_block(text) || text.lines().any(|line| Fence::default().consume(line))
}

pub(super) fn protected(text: &str) -> bool {
    preserves_layout(text)
        || text.contains(['$', '\\', '`'])
        || text.contains("://")
        || text.contains("www.")
}

pub(super) fn authored_ranges(text: &str) -> Vec<Range<usize>> {
    if text.is_empty() {
        return Vec::new();
    }
    if whole_block(text) {
        return std::iter::once(0..text.len()).collect();
    }
    let mut ranges = Vec::new();
    let mut fence = Fence::default();
    let mut start = 0;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let was_inside = fence.inside();
        if fence.consume(body) {
            if !was_inside {
                start = offset;
            }
            if !fence.inside() {
                ranges.push(start..offset + body.len());
            }
        } else if !body.trim().is_empty() {
            let leading = body.len() - body.trim_start().len();
            ranges.push(offset + leading..offset + body.trim_end().len());
        }
        offset += line.len();
    }
    if fence.inside() {
        ranges.push(start..text.len());
    }
    ranges
}

pub(super) fn clean_end(mut text: String) -> String {
    if protected(&text) {
        return text;
    }
    let trimmed = text.trim_end();
    let len = trimmed
        .strip_suffix(['，', ',', '。', '.'])
        .map(str::trim_end)
        .filter(|s| !s.is_empty() && !s.ends_with(['，', ',', '。', '.']))
        .map_or(trimmed.len(), str::len);
    text.truncate(len);
    text
}

fn closing(ch: char) -> Option<char> {
    Some(match ch {
        '(' => ')',
        '（' => '）',
        '[' => ']',
        '［' => '］',
        '{' => '}',
        '｛' => '｝',
        '【' => '】',
        '「' => '」',
        '『' => '』',
        '《' => '》',
        '〈' => '〉',
        '〔' => '〕',
        '〖' => '〗',
        '﹙' => '﹚',
        'ʕ' => 'ʔ',
        '༼' => '༽',
        '“' => '”',
        '‘' => '’',
        '"' | '\'' => ch,
        '<' => '>',
        _ => return None,
    })
}

fn digit(c: char) -> bool {
    c.is_ascii_digit() || ('０'..='９').contains(&c)
}

fn count_word(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| digit(c) || "零一二三四五六七八九十百两".contains(c))
}

fn pause_offsets(text: &str, sentence_pauses: bool) -> Option<Vec<usize>> {
    fn sentence_mark(ch: char) -> bool {
        matches!(ch, '。' | '！' | '？' | '；' | '!' | '?' | ';')
    }
    let mut closers = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut cuts = Vec::new();
    let mut prev = ' ';
    while let Some((at, ch)) = chars.next() {
        let left = prev;
        prev = ch;
        let next = chars.peek().map(|&(_, c)| c);
        if ch == '\''
            && left.is_ascii_alphanumeric()
            && next.is_some_and(|c| c.is_ascii_alphanumeric())
        {
            continue;
        }
        if closers.last() == Some(&ch) {
            closers.pop();
            continue;
        }
        if let Some(close) = closing(ch) {
            closers.push(close);
            continue;
        }
        if !closers.is_empty() {
            continue;
        }
        if matches!(ch, ',' | '，') {
            // Keep grouped numbers and common bare faces such as T,T together.
            if digit(left)
                && next.is_some_and(digit)
                && (ch == ','
                    || text[at + ch.len_utf8()..]
                        .chars()
                        .take_while(|&c| digit(c))
                        .count()
                        == 3)
                || (left.is_ascii_alphabetic() || matches!(left, 'ಠ' | 'ಥ')) && next == Some(left)
            {
                continue;
            }
        } else if !(ch == '…'
            || ch == '.' && text[at..].starts_with("...")
            || sentence_pauses
                && (sentence_mark(ch) || ch == '.' && next.is_some_and(char::is_whitespace)))
        {
            continue;
        }
        while chars
            .next_if(|&(_, c)| {
                matches!(c, ',' | '，' | '…' | '.') || sentence_pauses && sentence_mark(c)
            })
            .is_some()
        {}
        if let Some(&(end, _)) = chars.peek() {
            cuts.push(end);
        }
    }
    closers.is_empty().then_some(cuts)
}

/// A narrow fast path: complete, independently punctuated sentences only.
/// Commas, fragments, abbreviations, quotes and complex layouts stay with the model.
pub(super) fn complete_sentences(text: &str) -> Option<Vec<String>> {
    if protected(text)
        || !text.ends_with(['。', '？', '！'])
        || text.contains([
            '，', ',', '；', '…', '：', '.', '“', '”', '「', '」', '‘', '’', '\"', '\n',
        ])
    {
        return None;
    }
    let cuts = pause_offsets(text, true)?;
    if !(1..=2).contains(&cuts.len()) {
        return None;
    }
    let mut start = 0;
    let mut result = Vec::new();
    for end in cuts.into_iter().chain(std::iter::once(text.len())) {
        let part = text[start..end].trim();
        if !part.ends_with(['。', '？', '！']) || !(6..=26).contains(&part.chars().count()) {
            return None;
        }
        result.push(part.to_owned());
        start = end;
    }
    Some(result)
}

/// Only short, unbroken conversational speech with several distinct breaths qualifies.
pub(super) fn clause_split(text: &str) -> Option<Vec<String>> {
    let size = text.chars().filter(|c| !c.is_whitespace()).count();
    if size >= 32 || protected(text) {
        return None;
    }
    let cuts = pause_offsets(text, false)?;
    if cuts.len() < 2 {
        return None;
    }
    let mut start = 0;
    let mut parts = Vec::new();
    for end in cuts.into_iter().chain(std::iter::once(text.len())) {
        let part = &text[start..end];
        let body = part.trim().trim_end_matches(['，', ',', '…', '.']).trim();
        if body.is_empty() || size < 16 && !count_word(body.trim_end_matches(['。', '！', '!'])) {
            return None;
        }
        parts.push(part.trim().to_owned());
        start = end;
    }
    Some(parts)
}

fn group_pauses(text: &str) -> Option<Vec<usize>> {
    if protected(text) {
        return None;
    }
    pause_offsets(text, true)
}

fn sentence_pause(text: &str, cut: usize) -> bool {
    text[..cut]
        .trim_end_matches(['，', ','])
        .ends_with(['。', '！', '？', '…', '；', '.', '!', '?', ';'])
}

fn inside_mention(cut: usize, mentions: &[Range<usize>]) -> bool {
    mentions.iter().any(|range| range.start < cut && cut < range.end)
}

fn natural_cut(text: &str, min_size: usize, mentions: &[Range<usize>]) -> Option<usize> {
    let size = text.chars().filter(|c| !c.is_whitespace()).count();
    if size < min_size {
        return None;
    }
    let cuts = group_pauses(text)?;
    cuts.into_iter()
        .filter(|&cut| !inside_mention(cut, mentions))
        .filter_map(|cut| {
            let sentence = sentence_pause(text, cut);
            let left = text[..cut].chars().filter(|c| !c.is_whitespace()).count();
            let minimum = if sentence { 2 } else { 6 };
            (left.min(size - left) >= minimum).then_some((cut, !sentence, left.abs_diff(size - left)))
        })
        .min_by_key(|&(_, comma, imbalance)| (comma, imbalance))
        .map(|(cut, _, _)| cut)
}

/// Prefer sentence ends, then balanced comma pauses, in overlong prose.
pub(in super::super) fn group_clause_cut(
    text: &str,
    mention_ranges: impl FnOnce(&str) -> Vec<Range<usize>>,
) -> Option<usize> {
    natural_cut(text, 51, &mention_ranges(text))
}

pub(super) const LONG_BUBBLE: usize = 42;

// Half-width Latin text fits roughly twice as many characters per line.
pub(super) fn bubble_width(text: &str) -> usize {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c.is_ascii() { 1usize } else { 2 })
        .sum::<usize>()
        .div_ceil(2)
}

pub(super) fn is_overlong(text: &str) -> bool {
    bubble_width(text) >= LONG_BUBBLE
}

/// Local fallback split for overlong single-line non-protected bubbles.
pub(super) fn overlong_split(text: &str) -> Option<Vec<String>> {
    if protected(text) || !is_overlong(text) {
        return None;
    }
    const MAX_PARTS: usize = 8;
    let mut parts = vec![text.trim().to_owned()];
    while parts.len() < MAX_PARTS {
        let Some(index) = parts
            .iter()
            .position(|part| is_overlong(part) && natural_cut(part, LONG_BUBBLE, &[]).is_some())
        else {
            break;
        };
        let cut = natural_cut(&parts[index], LONG_BUBBLE, &[])?;
        let left = parts[index][..cut].trim().to_owned();
        let right = parts[index][cut..].trim().to_owned();
        if left.is_empty() || right.is_empty() {
            break;
        }
        parts.splice(index..=index, [left, right]);
    }
    (parts.len() > 1).then_some(parts)
}

pub(in super::super) fn group_brief_end(
    text: &str,
    limit: usize,
    mention_ranges: impl FnOnce(&str) -> Vec<Range<usize>>,
) -> Option<usize> {
    let cuts = group_pauses(text)?;
    let mentions = mention_ranges(text);
    cuts.into_iter()
        .filter_map(|cut| {
            let end = text[..cut].trim_end_matches(['，', ',']).len();
            (end > 0 && !inside_mention(end, &mentions)).then_some((cut, end))
        })
        .min_by_key(|&(cut, _)| {
            if cut <= limit {
                (false, !sentence_pause(text, cut), limit - cut)
            } else {
                (true, false, cut - limit)
            }
        })
        .map(|(_, end)| end)
}

#[cfg(test)]
mod tests {
    use super::super::local_bubbles;

    #[test]
    fn several_distinct_pauses_or_counting_can_split_but_authored_lines_win() {
        assert_eq!(
            local_bubbles("等我一下……我刚拿上钥匙，马上就到啦！"),
            ["等我一下……", "我刚拿上钥匙", "马上就到啦！"]
        );
        assert_eq!(
            local_bubbles("一，二，三，四，五，六！"),
            ["一", "二", "三", "四", "五", "六！"]
        );
        assert_eq!(
            local_bubbles("等我一下，我刚拿上钥匙，马上就到啦！\n别急～"),
            ["等我一下，我刚拿上钥匙，马上就到啦！", "别急～"]
        );
        for ordinary in [
            "知道啦，我马上来！",
            "今天他喊我去那边看看，我听说还挺好玩的！",
            "等一下……我来了",
            "嗯，呃，好",
        ] {
            assert_eq!(local_bubbles(ordinary), [ordinary]);
        }
    }

    #[test]
    fn only_external_pauses_count_and_structured_text_is_verbatim() {
        for source in [
            "听我说（小声点，别急，别走），马上就好！",
            "刚才他说「等等，听听，外面呢」，我就停了！",
            "你看这张脸 (づ｡◕‿‿◕｡)づ，还有那个（；ω；，啊，呀）",
            "单价是1,250，今天合计12,500元！",
            "单价是１，２５０，今天合计１２，５００元！",
            "快看小熊ʕ呀，呀，呀ʔ，好像在唱歌！",
            "地址在 https://example.org/a,b,c?q=1,000",
            "$f(x,y,z)$，这个我记得，刚刚看过！",
            "~~~python\nvalues = [1, 2, 3]\n\nprint(values)\n~~~",
            "#### 一份安排\n第一件，第二件，第三件。",
        ] {
            assert_eq!(local_bubbles(source), [source], "{source}");
        }
        assert_eq!(
            local_bubbles("你听我说，“别走，别急”，我就回来了！"),
            ["你听我说", "“别走，别急”", "我就回来了！"]
        );
        assert_eq!(
            local_bubbles(
                "看这里\n\x60\x60\x60\x60txt\n\x60\x60\x60\n    x, y\n\x60\x60\x60\x60\n完了！"
            ),
            [
                "看这里",
                "\x60\x60\x60\x60txt\n\x60\x60\x60\n    x, y\n\x60\x60\x60\x60",
                "完了！"
            ]
        );
    }
}
