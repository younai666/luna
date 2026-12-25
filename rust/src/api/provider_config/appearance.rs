use super::http::truncate_chars;
use super::storage::{lock_state, update_state};
use super::{
    default_color_style, default_preset_id, default_surface_style, default_theme_mode,
    AppearanceConfigDto, RoleChatBackgroundDto, RoleChatBackgroundEntryDto,
    APPEARANCE_COLOR_CONFIG_ID,
};
#[cfg(test)]
use super::AppSettingsDto;

const VALID_CUSTOM_COLOR_MASK: u32 = 0x1F;

fn normalize_surface_style(value: &str) -> String {
    match value.trim() {
        "liquid_glass" => "liquid_glass".to_string(),
        _ => default_surface_style(),
    }
}

fn normalize_theme_mode(value: &str) -> String {
    match value.trim() {
        "light" => "light".to_string(),
        "dark" => "dark".to_string(),
        _ => default_theme_mode(),
    }
}

fn normalize_color_style(value: &str) -> String {
    match value.trim() {
        "tinted" => "tinted".to_string(),
        "soft" => "soft".to_string(),
        "monochrome" => "monochrome".to_string(),
        _ => default_color_style(),
    }
}

fn normalize_seed(seed: u32) -> u32 {
    if seed == 0 {
        0
    } else {
        seed | 0xFF000000
    }
}

#[cfg(test)]
pub(super) fn load_app_settings() -> AppSettingsDto {
    lock_state().settings.clone()
}

#[cfg(test)]
pub(super) fn save_app_settings(settings: AppSettingsDto) -> Result<AppSettingsDto, String> {
    update_state(|guard| {
        guard.settings = settings.clone();
        Ok(settings)
    })
}

fn normalize_message_font_size(size: u8) -> u8 {
    size.clamp(12, 22)
}

pub(super) fn load_appearance_config() -> AppearanceConfigDto {
    lock_state().appearance.clone()
}

pub(super) fn save_appearance_config(
    config: AppearanceConfigDto,
) -> Result<AppearanceConfigDto, String> {
    let chat_bg_image_path = truncate_chars(config.chat_bg_image_path.trim(), 512);
    let settings_bg_image_path = truncate_chars(config.settings_bg_image_path.trim(), 512);
    let sanitized = AppearanceConfigDto {
        preset_id: default_preset_id(),
        accent_color: config.accent_color | 0xFF000000,
        chat_bg_color: config.chat_bg_color | 0xFF000000,
        chat_bg_image_path: chat_bg_image_path.clone(),
        settings_bg_color: config.settings_bg_color | 0xFF000000,
        settings_bg_image_path: settings_bg_image_path.clone(),
        user_bubble_color: config.user_bubble_color | 0xFF000000,
        ai_bubble_color: config.ai_bubble_color | 0xFF000000,
        surface_style: normalize_surface_style(&config.surface_style),
        theme_mode: normalize_theme_mode(&config.theme_mode),
        pure_black: config.pure_black,
        color_style: normalize_color_style(&config.color_style),
        monet_enabled: config.monet_enabled,
        home_wallpaper_seed: if settings_bg_image_path.is_empty() {
            0
        } else {
            normalize_seed(config.home_wallpaper_seed)
        },
        chat_wallpaper_seed: if chat_bg_image_path.is_empty() {
            0
        } else {
            normalize_seed(config.chat_wallpaper_seed)
        },
        custom_color_mask: config.custom_color_mask & VALID_CUSTOM_COLOR_MASK,
        message_font_size: normalize_message_font_size(config.message_font_size),
    };
    update_state(|guard| {
        guard.appearance = sanitized.clone();
        Ok(sanitized)
    })
}

pub(super) fn sanitize_role_chat_background(
    background: RoleChatBackgroundDto,
) -> Option<RoleChatBackgroundDto> {
    let chat_bg_image_path = truncate_chars(background.chat_bg_image_path.trim(), 512);
    if !chat_bg_image_path.is_empty() {
        return Some(RoleChatBackgroundDto {
            chat_bg_color: 0,
            chat_bg_image_path,
            chat_wallpaper_seed: normalize_seed(background.chat_wallpaper_seed),
        });
    }
    if background.chat_bg_color != 0 {
        return Some(RoleChatBackgroundDto {
            chat_bg_color: background.chat_bg_color | 0xFF000000,
            chat_bg_image_path: String::new(),
            chat_wallpaper_seed: 0,
        });
    }
    None
}

pub(super) fn sanitize_role_chat_backgrounds(
    map: &mut std::collections::BTreeMap<String, RoleChatBackgroundDto>,
) {
    let mut next = std::collections::BTreeMap::new();
    for (card_id, bg) in std::mem::take(map) {
        let trimmed = card_id.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(clean) = sanitize_role_chat_background(bg) {
            next.insert(trimmed.to_string(), clean);
        }
    }
    *map = next;
}

fn role_chat_background_entries(
    map: &std::collections::BTreeMap<String, RoleChatBackgroundDto>,
) -> Vec<RoleChatBackgroundEntryDto> {
    map.iter()
        .map(|(card_id, background)| RoleChatBackgroundEntryDto {
            card_id: card_id.clone(),
            background: background.clone(),
        })
        .collect()
}

pub(super) fn load_role_chat_backgrounds() -> Vec<RoleChatBackgroundEntryDto> {
    let guard = lock_state();
    role_chat_background_entries(&guard.chat_backgrounds_by_card)
}

pub(super) fn save_role_chat_background(
    card_id: String,
    background: Option<RoleChatBackgroundDto>,
) -> Result<Vec<RoleChatBackgroundEntryDto>, String> {
    let trimmed = card_id.trim().to_string();
    if trimmed.is_empty() {
        return Err("未找到对应的角色卡".into());
    }
    let clean = background.and_then(sanitize_role_chat_background);
    update_state(|guard| {
        if !guard.character_cards.iter().any(|card| card.id == trimmed) {
            return Err("未找到对应的角色卡".into());
        }
        match clean {
            Some(bg) => {
                guard.chat_backgrounds_by_card.insert(trimmed, bg);
            }
            None => {
                guard.chat_backgrounds_by_card.remove(&trimmed);
            }
        }
        Ok(role_chat_background_entries(&guard.chat_backgrounds_by_card))
    })
}

pub(super) fn migrate_appearance_swatches(appearance: &mut AppearanceConfigDto) {
    appearance.surface_style = normalize_surface_style(&appearance.surface_style);
    appearance.theme_mode = normalize_theme_mode(&appearance.theme_mode);
    appearance.color_style = normalize_color_style(&appearance.color_style);
    appearance.home_wallpaper_seed = if appearance.settings_bg_image_path.trim().is_empty() {
        0
    } else {
        normalize_seed(appearance.home_wallpaper_seed)
    };
    appearance.chat_wallpaper_seed = if appearance.chat_bg_image_path.trim().is_empty() {
        0
    } else {
        normalize_seed(appearance.chat_wallpaper_seed)
    };
    appearance.custom_color_mask &= VALID_CUSTOM_COLOR_MASK;
    appearance.message_font_size = normalize_message_font_size(appearance.message_font_size);

    // Only legacy configurations used aliases for particular swatches. New
    // custom colors may exactly equal one of the retired ARGB values.
    if appearance.preset_id == APPEARANCE_COLOR_CONFIG_ID {
        return;
    }

    fn background(color: u32) -> u32 {
        match color {
            0xFF12141A | 0xFF0C1018 => 0xFFF4EBDD,
            0xFF0C182B => 0xFF070F1E,
            0xFF16102B => 0xFF110C20,
            0xFF1E0F18 => 0xFF170D18,
            0xFF0D1F1D => 0xFF071714,
            _ => color,
        }
    }

    // Individual swatch selections also use the `custom` preset id.
    appearance.chat_bg_color = background(appearance.chat_bg_color);
    appearance.settings_bg_color = background(appearance.settings_bg_color);
    appearance.user_bubble_color = match appearance.user_bubble_color {
        0xFF470125 => 0xFF652553,
        0xFF8E2058 => 0xFF793043,
        0xFF1D5696 => 0xFF22518D,
        0xFF553294 => 0xFF57388B,
        0xFF14665B => 0xFF185C54,
        0xFF2F333C => 0xFF3B506E,
        color => color,
    };
    appearance.ai_bubble_color = match appearance.ai_bubble_color {
        // Beta 1 used Cocoa both for OLED Sakura and for the first swatch.
        0xFF381D1A if appearance.preset_id == "oled_sakura" => 0xFF353F54,
        0xFF381D1A => 0xFF254452,
        0xFF23262E => 0xFF353F54,
        0xFF1A2B42 => 0xFF263B5A,
        0xFF28203B => 0xFF3A3058,
        0xFF1A2F2C => 0xFF264239,
        0xFF332724 => 0xFF49324D,
        color => color,
    };
    appearance.preset_id = default_preset_id();
}
