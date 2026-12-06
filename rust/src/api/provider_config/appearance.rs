use super::http::truncate_chars;
use super::storage::{state_mutex, update_state};
use super::{default_preset_id, AppSettingsDto, AppearanceConfigDto, APPEARANCE_COLOR_CONFIG_ID};

pub(super) fn load_app_settings() -> AppSettingsDto {
    state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .settings
        .clone()
}

pub(super) fn save_app_settings(settings: AppSettingsDto) -> Result<AppSettingsDto, String> {
    update_state(|guard| {
        guard.settings = settings.clone();
        Ok(settings)
    })
}

pub(super) fn load_appearance_config() -> AppearanceConfigDto {
    state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .appearance
        .clone()
}

pub(super) fn save_appearance_config(
    config: AppearanceConfigDto,
) -> Result<AppearanceConfigDto, String> {
    let sanitized = AppearanceConfigDto {
        preset_id: default_preset_id(),
        accent_color: config.accent_color | 0xFF000000,
        chat_bg_color: config.chat_bg_color | 0xFF000000,
        chat_bg_image_path: truncate_chars(config.chat_bg_image_path.trim(), 512),
        settings_bg_color: config.settings_bg_color | 0xFF000000,
        settings_bg_image_path: truncate_chars(config.settings_bg_image_path.trim(), 512),
        user_bubble_color: config.user_bubble_color | 0xFF000000,
        ai_bubble_color: config.ai_bubble_color | 0xFF000000,
    };
    update_state(|guard| {
        guard.appearance = sanitized.clone();
        Ok(sanitized)
    })
}

pub(super) fn migrate_appearance_swatches(appearance: &mut AppearanceConfigDto) {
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
