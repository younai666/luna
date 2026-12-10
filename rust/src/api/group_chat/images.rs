use super::{formatter::ImagePermission, GroupMessageDto};

pub(super) const MAX_IMAGE_SLOTS_PER_TURN: usize = 4;
const CLAUSE_END: [char; 10] = ['\n', '，', ',', '。', '；', ';', '！', '!', '?', '？'];

/// Turn-level image and library-sticker policy driven by the director plan.
/// When the director designates specific speakers, each designated speaker
/// gets its own independent `Requested` slot; otherwise at most one shared
/// `Allowed` slot is available per turn.
pub(super) struct ImagePolicy<'a> {
    designated: &'a [String],
    prefers_sticker: bool,
}

impl<'a> ImagePolicy<'a> {
    pub(super) fn from_turn(user: &GroupMessageDto, designated: Option<&'a [String]>) -> Self {
        let designated = designated.unwrap_or_default();
        Self {
            designated,
            prefers_sticker: designated.is_empty() && prefers_library_sticker(user),
        }
    }

    pub(super) fn prefers_library_sticker(&self) -> bool {
        self.prefers_sticker
    }

    pub(super) fn permission(
        &self,
        card: &str,
        provider_ready: bool,
        is_system_event: bool,
        has_request: bool,
        attempts: &[String],
    ) -> Option<ImagePermission> {
        if !provider_ready {
            return None;
        }
        if !has_request || is_system_event || self.prefers_sticker {
            return Some(ImagePermission::Blocked);
        }
        if !self.designated.is_empty() {
            if self.designated.iter().any(|id| id == card) && !attempts.iter().any(|id| id == card) {
                Some(ImagePermission::Requested)
            } else {
                Some(ImagePermission::Blocked)
            }
        } else if attempts.is_empty() {
            Some(ImagePermission::Allowed)
        } else {
            Some(ImagePermission::Blocked)
        }
    }

    pub(super) fn allowed_for(&self, card: &str, attempts: &[String]) -> bool {
        if self.prefers_sticker {
            return false;
        }
        if !self.designated.is_empty() {
            self.designated.iter().any(|id| id == card) && !attempts.iter().any(|id| id == card)
        } else {
            attempts.is_empty()
        }
    }
}

pub(super) fn prefers_library_sticker(user: &GroupMessageDto) -> bool {
    !user.is_system_event && user.content.split(CLAUSE_END).any(asks_for_library_sticker)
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
