use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{px, rgb, rgba, App};

pub const CHROME_BG: u32 = 0xf8f9fb;
pub const BG: u32 = 0xffffff;
pub const BG_SUBTLE: u32 = 0xf4f5f8;
pub const BG_HOVER: u32 = 0xebedf2;
pub const BORDER: u32 = 0xe3e5eb;
pub const BORDER_STRONG: u32 = 0xd0d3dc;
pub const TEXT: u32 = 0x20222a;
pub const TEXT_SECONDARY: u32 = 0x535765;
pub const TEXT_FAINT: u32 = 0x646978;
pub const PRIMARY: u32 = 0x5e6ad2;
pub const ON_PRIMARY: u32 = 0xffffff;
pub const ACCENT: u32 = 0x4854b8;
pub const ACCENT_SOFT: u32 = 0xeceefe;
pub const ACCENT_BORDER: u32 = 0xcbd0f6;
pub const DANGER: u32 = 0xbc3447;
pub const ERROR_BG: u32 = 0xfff1f2;
pub const ERROR_BORDER: u32 = 0xf6cbd1;
pub const PIXIV_BLUE: u32 = 0x207bcc;
pub const OK_GREEN: u32 = 0x147452;
pub const WARN_AMBER: u32 = 0x915609;
pub const SUCCESS_BG: u32 = 0xeaf8f1;
pub const SUCCESS_BORDER: u32 = 0xbce7d2;
pub const WARNING_BG: u32 = 0xfff7e7;
pub const WARNING_BORDER: u32 = 0xf1d9ac;

pub const TITLEBAR_H: f32 = 42.0;
pub const STATUSBAR_H: f32 = 28.0;
pub const BODY_PAD: f32 = 8.0;
pub const SIDEBAR_W: f32 = 208.0;
pub const SIDEBAR_W_COLLAPSED: f32 = 60.0;

pub fn install(cx: &mut App) {
    Theme::change(ThemeMode::Light, None, cx);
    // 同步组件实际绘制的背景、文字和基础控件的主题。
    Theme::update(cx, |theme| {
        theme.radius = px(6.0);
        theme.radius_lg = px(10.0);
        theme.background = rgb(BG).into();
        theme.foreground = rgb(TEXT).into();
        theme.border = rgb(BORDER).into();
        theme.input = rgb(BORDER_STRONG).into();
        theme.muted = rgb(BG_SUBTLE).into();
        theme.muted_foreground = rgb(TEXT_FAINT).into();
        theme.accent = rgb(ACCENT_SOFT).into();
        theme.accent_foreground = rgb(ACCENT).into();
        theme.primary = rgb(PRIMARY).into();
        theme.primary_hover = rgb(0x535fc7).into();
        theme.primary_active = rgb(ACCENT).into();
        theme.primary_foreground = rgb(ON_PRIMARY).into();
        theme.button_primary = theme.primary;
        theme.button_primary_hover = theme.primary_hover;
        theme.button_primary_active = theme.primary_active;
        theme.button_primary_foreground = theme.primary_foreground;
        theme.secondary = rgb(BG_SUBTLE).into();
        theme.secondary_hover = rgb(BG_HOVER).into();
        theme.secondary_active = rgb(BORDER).into();
        theme.secondary_foreground = rgb(TEXT).into();
        theme.button_secondary = theme.secondary;
        theme.button_secondary_hover = theme.secondary_hover;
        theme.button_secondary_active = theme.secondary_active;
        theme.button_secondary_foreground = theme.secondary_foreground;
        theme.ring = theme.primary;
        theme.caret = theme.primary;
        theme.selection = rgba(0x5e6ad233).into();
        theme.slider_bar = theme.primary;
    });
}
