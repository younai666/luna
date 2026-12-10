//! Model-authored boundaries, optional refinements, and final delivery coordinates.
mod layout;
mod llm;
use super::{ai_reply_quote, RecallDirectiveDto, ReplySegmentQuoteDto, ReplyTargets};
pub(super) use layout::{group_brief_end, group_clause_cut, preserves_layout};
pub(crate) use layout::Fence;
pub(super) use llm::{MAX_OUTPUT_TOKENS, SYSTEM};

#[flutter_rust_bridge::frb(ignore)]
#[derive(Default)]
pub(super) struct ReplyBody {
    pub(super) text: String,
    pub(super) quotes: Vec<(usize, usize)>,
}

pub(super) struct RecallBoundary {
    pub(super) correction_at: usize,
    pub(super) draft: String,
}

impl ReplyBody {
    /// The legacy transcript retains the original punctuation and authored line breaks.
    pub(super) fn transcript(self, after_image: Self) -> String {
        match (self.text.is_empty(), after_image.text.is_empty()) {
            (_, true) => self.text,
            (true, false) => after_image.text,
            _ => format!("{}\n{}", self.text, after_image.text),
        }
    }

    /// Replace the final authored draft before segmentation. Anchors into that draft expire.
    pub(super) fn replace_draft(&mut self, correction: Self) -> Option<RecallBoundary> {
        let end = self.text.rfind('\n');
        let draft = self.text.split_off(end.map_or(0, |i| i + 1));
        self.text.truncate(end.unwrap_or(0));
        self.quotes.retain(|&(at, _)| at < self.text.len());
        if correction.text.is_empty() {
            return None;
        }
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        let correction_at = self.text.len();
        self.quotes.extend(
            correction
                .quotes
                .into_iter()
                .map(|(at, slot)| (correction_at + at, slot)),
        );
        let animate = !draft.is_empty()
            && draft.chars().count() <= 60
            && correction.text.lines().next() != Some(draft.as_str());
        self.text.push_str(&correction.text);
        animate.then_some(RecallBoundary {
            correction_at,
            draft,
        })
    }
}

#[derive(Default)]
struct Segment {
    text: String,
    quote_slot: Option<usize>,
    // Display this transient draft immediately before the segment.
    recall_draft: Option<String>,
}

impl Segment {
    fn children(&mut self, parts: Vec<String>) -> Vec<Self> {
        parts
            .into_iter()
            .map(|text| Self {
                text,
                quote_slot: self.quote_slot.take(),
                recall_draft: self.recall_draft.take(),
            })
            .collect()
    }
}

pub(super) struct ReplyPlan {
    before: Vec<Segment>,
    after: Vec<Segment>,
    has_image: bool,
    image_slot: Option<usize>,
    reply_text: String,
}

pub(super) struct Delivery {
    pub(super) segments: Vec<String>,
    pub(super) post_image_segments: Vec<String>,
    pub(super) reply_text: String,
    pub(super) segment_quotes: Vec<ReplySegmentQuoteDto>,
    pub(super) reply_to_message_id: Option<String>,
    pub(super) recall_directive: Option<RecallDirectiveDto>,
}

fn authored(text: &str, base: usize, quotes: &[(usize, usize)]) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    for span in layout::authored_ranges(text) {
        let line = &text[span.clone()];
        let punctuation = line.chars().all(|ch| "。！？~～.!?…,，".contains(ch));
        if punctuation {
            if let Some(last) = segments.last_mut().filter(|s| !preserves_layout(&s.text)) {
                last.text.push_str(line);
                continue;
            }
        }
        // Directive parsing anchors the start of the authored line, before its indentation.
        let at = base + text[..span.start].rfind('\n').map_or(0, |i| i + 1);
        let quote_slot = if punctuation {
            None
        } else {
            quotes
                .binary_search_by_key(&at, |q| q.0)
                .ok()
                .map(|i| quotes[i].1)
        };
        segments.push(Segment {
            text: line.to_owned(),
            quote_slot,
            recall_draft: None,
        });
    }
    segments
}

fn refine_clause(segments: &mut Vec<Segment>) {
    if let [one] = segments.as_mut_slice() {
        if let Some(parts) = layout::clause_split(&one.text) {
            *segments = one.children(parts);
        }
    }
}

fn fallback_overlong(segments: &mut Vec<Segment>) {
    let mut index = 0;
    while index < segments.len() {
        if let Some(parts) = layout::overlong_split(&segments[index].text) {
            let count = parts.len();
            let children = segments[index].children(parts);
            segments.splice(index..=index, children);
            index += count;
        } else {
            index += 1;
        }
    }
}

impl ReplyPlan {
    pub(super) fn new(
        visible: ReplyBody,
        post: ReplyBody,
        image_slot: Option<usize>,
        has_image: bool,
        recall: Option<RecallBoundary>,
    ) -> Self {
        let mut plan = Self::authored(visible, post, image_slot, has_image, recall);
        if !plan.reply_text.contains('\n') {
            refine_clause(&mut plan.before);
            refine_clause(&mut plan.after);
        }
        plan
    }

    pub(super) fn authored(
        visible: ReplyBody,
        post: ReplyBody,
        image_slot: Option<usize>,
        has_image: bool,
        recall: Option<RecallBoundary>,
    ) -> Self {
        let mut before = if let Some(plan) = recall {
            let (before, correction) = visible.text.split_at(plan.correction_at);
            let mut pre = authored(before.trim_end_matches('\n'), 0, &visible.quotes);
            let mut correction = authored(correction, plan.correction_at, &visible.quotes);
            if let Some(first) = correction.first_mut() {
                first.recall_draft = Some(plan.draft);
            }
            pre.extend(correction);
            pre
        } else {
            authored(&visible.text, 0, &visible.quotes)
        };
        let mut after = authored(&post.text, 0, &post.quotes);
        let reply_text = visible.transcript(post);
        if !has_image {
            before.append(&mut after);
        }
        Self {
            before,
            after,
            has_image,
            image_slot,
            reply_text,
        }
    }

    pub(super) fn apply_local_fallback(&mut self) {
        if self
            .before
            .iter()
            .chain(&self.after)
            .any(|s| layout::preserves_layout(&s.text) || s.text.contains(['$', '\\']))
        {
            return;
        }
        fallback_overlong(&mut self.before);
        fallback_overlong(&mut self.after);
    }

    pub(super) fn finish(self, targets: &ReplyTargets<'_>) -> Delivery {
        self.finish_with(|slot| targets.resolve(slot), layout::clean_end)
    }

    pub(super) fn finish_with<'a>(
        self,
        resolve: impl Fn(usize) -> Option<&'a str>,
        finish_text: impl Fn(String) -> String,
    ) -> Delivery {
        let mut segment_quotes = Vec::<ReplySegmentQuoteDto>::new();
        let mut record_quote = |index, slot: Option<usize>| {
            if let Some(id) = slot.and_then(&resolve) {
                if segment_quotes.len() < ai_reply_quote::MAX_QUOTES_PER_REPLY
                    && !segment_quotes.iter().any(|q| q.message_id == id)
                {
                    segment_quotes.push(ReplySegmentQuoteDto {
                        segment_index: index,
                        message_id: id.to_owned(),
                    });
                }
            }
        };
        let first = if self.before.is_empty() && self.has_image {
            None
        } else {
            Some(0)
        };
        let mut segments = Vec::new();
        let mut post_image_segments = Vec::new();
        let mut recall_directive = None;
        let mut index = 0;
        for (post, group) in [(false, self.before), (true, self.after)] {
            if post && self.has_image {
                record_quote(None, self.image_slot);
            }
            let output = if post {
                &mut post_image_segments
            } else {
                &mut segments
            };
            for segment in group {
                record_quote(Some(index), segment.quote_slot);
                if let Some(draft) = segment.recall_draft {
                    recall_directive = Some(RecallDirectiveDto {
                        draft: finish_text(draft),
                        preceding_segments: index,
                    });
                }
                output.push(finish_text(segment.text));
                index += 1;
            }
        }
        let reply_to_message_id = segment_quotes
            .iter()
            .find(|q| q.segment_index == first)
            .map(|q| q.message_id.clone());
        Delivery {
            segments,
            post_image_segments,
            reply_text: self.reply_text,
            segment_quotes,
            reply_to_message_id,
            recall_directive,
        }
    }
}

/// Offline proactive messages use the same local stages without a formatting request.
pub(crate) fn local_bubbles(text: &str) -> Vec<String> {
    let plan = ReplyPlan::new(
        ReplyBody {
            text: text.to_owned(),
            quotes: vec![],
        },
        ReplyBody::default(),
        None,
        false,
        None,
    );
    plan.finish(&ReplyTargets::new(&[], None)).segments
}

#[cfg(test)]
mod tests;
