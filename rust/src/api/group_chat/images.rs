use std::collections::BTreeSet;

use super::{social, GroupDetailsDto, GroupMessageDto};

const CLAUSE_END: [char; 10] = ['\n', '，', ',', '。', '；', ';', '！', '!', '?', '？'];

/// An unaddressed request shares a single slot. Only individually addressed
/// image requests have independent slots, one for each named role.
pub(super) struct ImageRequest {
    requested: bool,
    library_sticker: bool,
    named: Vec<String>,
    separate: BTreeSet<String>,
}

impl ImageRequest {
    pub(super) fn from_user(
        user: &GroupMessageDto,
        quote: Option<&GroupMessageDto>,
        group: &GroupDetailsDto,
    ) -> Self {
        let requested = !user.is_system_event && user.content.split(CLAUSE_END)
            .any(|clause| !asks_for_library_sticker(clause) && asks_for_image(clause));
        let library_sticker = !user.is_system_event && user.content.split(CLAUSE_END)
            .any(asks_for_library_sticker);
        let explicit = user.mentioned_card_ids.as_slice();
        let mut separate = BTreeSet::new();
        let mut named = Vec::new();
        if requested && !user.is_mention_all {
            named.extend_from_slice(explicit);
            if named.is_empty() {
                named.extend(quote.and_then(|row| row.sender_card_id.clone()));
            } else if explicit.len() > 1 {
                for clause in user.content.split(CLAUSE_END) {
                    if asks_for_library_sticker(clause) || !asks_for_image(clause) {
                        continue;
                    }
                    let addressed = social::mentions(clause, "", group)
                        .into_iter()
                        .filter_map(|tag| tag.card_id.filter(|id| explicit.contains(id)))
                        .collect::<BTreeSet<_>>();
                    let lower = clause.to_ascii_lowercase();
                    let distributed = [
                        "分别",
                        "各自",
                        "各发",
                        "各画",
                        "各来",
                        "各给",
                        "各生成",
                        "各做",
                        "各拍",
                        "每人",
                        "each",
                        "both",
                    ]
                    .iter()
                    .any(|word| lower.contains(word));
                    if addressed.len() == 1 || distributed {
                        separate.extend(addressed);
                    }
                }
            }
        }
        Self {
            requested,
            library_sticker,
            named,
            separate,
        }
    }

    pub(super) fn requested_from(&self, card: &str) -> bool {
        self.requested && (self.named.is_empty() || self.named.iter().any(|id| id == card))
    }

    pub(super) fn prefers_library_sticker(&self) -> bool {
        self.library_sticker && !self.requested
    }

    pub(super) fn allowed_for(&self, card: &str, attempts: &[String]) -> bool {
        if self.separate.len() > 1 {
            self.separate.contains(card) && !attempts.iter().any(|id| id == card)
        } else {
            attempts.is_empty() && (!self.requested || self.requested_from(card))
        }
    }
}

fn asks_for_library_sticker(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let contains = |phrases: &[&str]| phrases.iter().any(|phrase| text.contains(phrase));
    contains(&["表情包", "表情集", "sticker"])
        && contains(&["发", "来", "挑", "给", "回", "选", "send", "show", "reply", "pick", "want"])
        && !contains(&["别发", "不用发", "不要发", "don't send", "no sticker"])
        && !contains(&[
            "生成", "画一", "画张", "画个", "帮我画", "给我画", "做一", "做个", "制作", "改成",
            "generate", "draw", "create", "make", "design", "custom",
        ])
}

fn asks_for_image(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let contains = |phrases: &[&str]| phrases.iter().any(|phrase| text.contains(phrase));
    if contains(&[
        "别发图",
        "不要发图",
        "不用发图",
        "别生图",
        "不用生图",
        "不要生图",
        "don't send",
        "don't generate",
        "no image",
    ]) {
        return false;
    }
    let picture = contains(&["图", "照片", "自拍", "动图", "表情包", "gif"]);
    let english = contains(&[
        "image",
        "photo",
        "picture",
        "drawing",
        "illustration",
        "sticker",
        "gif",
    ]);
    contains(&[
        "发图",
        "发个图",
        "发张图",
        "发一张图",
        "生图",
        "生成图",
        "生成一张图",
        "改图",
        "画一",
        "画张",
        "画幅",
        "画个",
        "画只",
        "帮我画",
        "给我画",
        "请画",
        "draw me",
    ]) || picture
        && contains(&[
            "发一张",
            "来一张",
            "来张",
            "拍张",
            "拍一张",
            "做个",
            "做一张",
            "给我一张",
            "给我们一张",
            "改这张",
            "改成",
            "生成一张",
        ])
        || english
            && contains(&[
                "send ",
                "draw ",
                "make ",
                "generate ",
                "create ",
                "edit ",
                "share ",
                "post ",
            ])
}
