//! 小纸条的视觉主题：暖纸色系的界面配色、八种纸张配色，以及 GPUI Kit 组件主题同步。

use std::sync::{OnceLock, RwLock};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, FontWeight, Hsla, SharedString, px, rgb};

use crate::model::NoteColor;

/// 把一个 0xRRGGBB 颜色转换为 GPUI 的 Hsla。
pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// 界面级配色。所有界面元素都从这里取色，保证明暗主题一致。
#[derive(Clone, Copy)]
pub struct Palette {
    pub is_dark: bool,

    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_active: Hsla,
    pub accent_soft: Hsla,
    pub on_accent: Hsla,

    pub bg: Hsla,
    pub titlebar: Hsla,
    pub sidebar: Hsla,
    pub sidebar_hover: Hsla,
    pub sidebar_border: Hsla,
    pub list_bg: Hsla,
    pub surface: Hsla,
    pub surface_hover: Hsla,

    pub border: Hsla,
    pub border_strong: Hsla,

    pub text: Hsla,
    pub text_soft: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,

    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub success: Hsla,
    pub shadow: Hsla,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            is_dark: true,
            accent: c(0xE07C58),
            accent_hover: c(0xEA8E6C),
            accent_active: c(0xF2A285),
            accent_soft: c(0x3B2A22),
            on_accent: c(0x1F1712),
            bg: c(0x171513),
            titlebar: c(0x1A1715),
            sidebar: c(0x1C1917),
            sidebar_hover: c(0x28231F),
            sidebar_border: c(0x2B2622),
            list_bg: c(0x201D1A),
            surface: c(0x25211E),
            surface_hover: c(0x2D2723),
            border: c(0x342E29),
            border_strong: c(0x473F38),
            text: c(0xF1EAE1),
            text_soft: c(0xD4CABE),
            muted: c(0x9E9487),
            faint: c(0x766D62),
            danger: c(0xE07063),
            danger_soft: c(0x3D2522),
            success: c(0x6FBF95),
            shadow: c(0x000000),
        }
    } else {
        Palette {
            is_dark: false,
            accent: c(0xC15F3C),
            accent_hover: c(0xB05231),
            accent_active: c(0x9C472A),
            accent_soft: c(0xF2DED5),
            on_accent: c(0xFFF9F3),
            bg: c(0xF4EFE7),
            titlebar: c(0xF1EBE2),
            sidebar: c(0xEEE7DC),
            sidebar_hover: c(0xE7DED1),
            sidebar_border: c(0xE3D9CB),
            list_bg: c(0xF8F5EF),
            surface: c(0xFFFCF7),
            surface_hover: c(0xF3ECE2),
            border: c(0xE4DACD),
            border_strong: c(0xD3C6B5),
            text: c(0x2E2822),
            text_soft: c(0x4B433A),
            muted: c(0x877C6F),
            faint: c(0xB0A698),
            danger: c(0xC24B3F),
            danger_soft: c(0xF6DFDB),
            success: c(0x4F8F6B),
            shadow: c(0x3B2F25),
        }
    }
}

/// 单张便签的纸张配色。
#[derive(Clone, Copy)]
pub struct Paper {
    pub bg: Hsla,
    pub line: Hsla,
    pub ink: Hsla,
    pub muted: Hsla,
    /// 纸色自身的强调色，用于色点、标签与选中描边。
    pub accent: Hsla,
}

pub fn paper(color: NoteColor, dark: bool) -> Paper {
    let (bg, line, ink, muted, accent) = match (color, dark) {
        (NoteColor::Cream, false) => (0xFFF6DC, 0xEEDFBB, 0x4A3B20, 0x9C875E, 0xD6A23B),
        (NoteColor::Peach, false) => (0xFFE4D5, 0xF4CBB5, 0x5A3424, 0xA77862, 0xE07A52),
        (NoteColor::Rose, false) => (0xFBE0E7, 0xF2C2CD, 0x5B2D3B, 0xA87584, 0xD96C8B),
        (NoteColor::Lavender, false) => (0xECE5FC, 0xD8CCF3, 0x3D325C, 0x8679A8, 0x8B72D9),
        (NoteColor::Sky, false) => (0xE0EFFA, 0xC2DDF0, 0x233D51, 0x6D8EA5, 0x4C9AD1),
        (NoteColor::Mint, false) => (0xDFF3E7, 0xBFE4D1, 0x244739, 0x6D9683, 0x3FA57A),
        (NoteColor::Lemon, false) => (0xFBF0C5, 0xEEDFA4, 0x50441A, 0x9C8D54, 0xCEA31D),
        (NoteColor::Stone, false) => (0xEEEBE5, 0xDCD6CC, 0x3A3732, 0x888279, 0x8A8175),

        (NoteColor::Cream, true) => (0x2D281F, 0x433A2B, 0xF4E8D0, 0xB6A78B, 0xE2B65C),
        (NoteColor::Peach, true) => (0x32231D, 0x4A3328, 0xF8E3D7, 0xC9A18E, 0xF08D65),
        (NoteColor::Rose, true) => (0x322027, 0x4B3039, 0xF8E0E7, 0xCC9AA8, 0xEE86A2),
        (NoteColor::Lavender, true) => (0x282438, 0x3C3554, 0xEAE3FA, 0xABA1C9, 0xA690EA),
        (NoteColor::Sky, true) => (0x1E2B35, 0x2D3F4F, 0xDFEEF9, 0x93AFC2, 0x6DB5E6),
        (NoteColor::Mint, true) => (0x1D2D26, 0x2C4339, 0xDDF3E8, 0x91B5A3, 0x5BC194),
        (NoteColor::Lemon, true) => (0x2D291B, 0x443E2A, 0xF5ECCB, 0xBFB17B, 0xE3BC3D),
        (NoteColor::Stone, true) => (0x272523, 0x3A3733, 0xECE8E2, 0xA39D94, 0xB0A79B),
    };
    Paper {
        bg: c(bg),
        line: c(line),
        ink: c(ink),
        muted: c(muted),
        accent: c(accent),
    }
}

/// 纸色选择器上的色点：在浅色主题里略深，在深色主题里更亮。
pub fn swatch_color(color: NoteColor, dark: bool) -> Hsla {
    paper(color, dark).accent
}

/// 分类标签的识别色：预设分类使用固定颜色，自定义分类按名称散列取色。
pub fn category_color(name: &str, dark: bool) -> Hsla {
    let (light, dark_hex) = match name {
        "工作" => (0xD96C8B, 0xEE8AA5),
        "生活" => (0x3FA57A, 0x62C497),
        "灵感" => (0x8B72D9, 0xA791EE),
        "学习" => (0x4C9AD1, 0x6FB6E8),
        "随记" => (0xCE9B2C, 0xE4BB4E),
        _ => {
            const PALETTE: [(u32, u32); 8] = [
                (0xD96C8B, 0xEE8AA5),
                (0x3FA57A, 0x62C497),
                (0x8B72D9, 0xA791EE),
                (0x4C9AD1, 0x6FB6E8),
                (0xCE9B2C, 0xE4BB4E),
                (0xD9772B, 0xEE9A5C),
                (0x2E9B9B, 0x59C1C1),
                (0xC2557A, 0xE27E9D),
            ];
            let hash = name
                .chars()
                .fold(5381u32, |acc, ch| acc.wrapping_mul(33).wrapping_add(ch as u32));
            PALETTE[(hash as usize) % PALETTE.len()]
        }
    };
    c(if dark { dark_hex } else { light })
}

fn default_ui_font() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "Microsoft YaHei UI"
    }
    #[cfg(target_os = "macos")]
    {
        "PingFang SC"
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "Noto Sans CJK SC"
    }
}

static UI_FONT_FAMILY: OnceLock<RwLock<String>> = OnceLock::new();

fn ui_font_cell() -> &'static RwLock<String> {
    UI_FONT_FAMILY.get_or_init(|| RwLock::new(default_ui_font().to_string()))
}

/// 当前界面字体。设置页切换字体后，所有窗口在下次渲染时都会使用新字体。
pub fn ui_font_family() -> SharedString {
    ui_font_cell()
        .read()
        .map(|family| family.clone())
        .unwrap_or_else(|_| default_ui_font().to_string())
        .into()
}

/// 设置界面字体；传入 `None` 恢复系统默认字体。
pub fn set_ui_font_family(family: Option<&str>) {
    let next = match family.map(str::trim) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => default_ui_font().to_string(),
    };
    if let Ok(mut guard) = ui_font_cell().write() {
        *guard = next;
    }
}

pub fn default_ui_font_family() -> &'static str {
    default_ui_font()
}

pub fn mono_font_family() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "Cascadia Mono"
    }
    #[cfg(target_os = "macos")]
    {
        "SF Mono"
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "DejaVu Sans Mono"
    }
}

/// 把小纸条配色同步进 GPUI Kit 的组件主题，让 Button、Input、Dialog、Notification
/// 等组件与自绘界面保持同一套视觉语言。
pub fn apply_theme(dark: bool, cx: &mut App) {
    let p = palette(dark);

    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );

    Theme::update(cx, |theme| {
        theme.font_family = ui_font_family();
        theme.mono_font_family = mono_font_family().into();
        theme.font_size = px(14.);
        theme.radius = px(10.);
        theme.radius_lg = px(16.);
        theme.shadow = true;

        let colors = &mut theme.colors;

        colors.background = p.bg;
        colors.foreground = p.text;
        colors.border = p.border;
        colors.input = p.border_strong;
        colors.ring = p.accent;
        colors.caret = p.accent;
        colors.selection = p.accent.opacity(0.24);
        colors.overlay = Hsla {
            a: if dark { 0.55 } else { 0.32 },
            ..p.shadow
        };

        colors.primary = p.accent;
        colors.primary_hover = p.accent_hover;
        colors.primary_active = p.accent_active;
        colors.primary_foreground = p.on_accent;

        colors.secondary = p.surface_hover;
        colors.secondary_hover = p.border;
        colors.secondary_active = p.border_strong;
        colors.secondary_foreground = p.text_soft;

        colors.accent = p.surface_hover;
        colors.accent_foreground = p.text;

        colors.muted = p.surface_hover;
        colors.muted_foreground = p.muted;

        colors.popover = p.surface;
        colors.popover_foreground = p.text;

        colors.sidebar = p.sidebar;
        colors.sidebar_foreground = p.text_soft;
        colors.sidebar_border = p.sidebar_border;
        colors.sidebar_accent = p.surface_hover;
        colors.sidebar_accent_foreground = p.text;
        colors.sidebar_primary = p.accent;
        colors.sidebar_primary_foreground = p.on_accent;

        colors.title_bar = p.titlebar;
        colors.title_bar_border = p.border;
        colors.status_bar = p.titlebar;
        colors.status_bar_border = p.border;

        colors.button = p.surface;
        colors.button_hover = p.surface_hover;
        colors.button_active = p.border;
        colors.button_foreground = p.text;

        colors.button_primary = p.accent;
        colors.button_primary_hover = p.accent_hover;
        colors.button_primary_active = p.accent_active;
        colors.button_primary_foreground = p.on_accent;

        colors.button_secondary = p.surface_hover;
        colors.button_secondary_hover = p.border;
        colors.button_secondary_active = p.border_strong;
        colors.button_secondary_foreground = p.text;

        colors.button_danger = p.danger;
        colors.button_danger_hover = p.danger.opacity(0.86);
        colors.button_danger_active = p.danger.opacity(0.76);
        colors.button_danger_foreground = c(0xFFF8F4);

        colors.list = p.surface;
        colors.list_hover = p.surface_hover;
        colors.list_active = p.accent_soft;
        colors.list_active_border = p.accent;
        colors.list_highlight_foreground = p.text;

        colors.danger = p.danger;
        colors.danger_hover = p.danger.opacity(0.86);
        colors.danger_active = p.danger.opacity(0.76);
        colors.danger_foreground = c(0xFFF8F4);

        colors.success = p.success;
        colors.success_hover = p.success.opacity(0.86);
        colors.success_active = p.success.opacity(0.76);
        colors.success_foreground = c(0xFFF8F4);

        colors.warning = c(0xD9A441);
        colors.warning_hover = c(0xE3B45C);
        colors.warning_active = c(0xC99636);
        colors.warning_foreground = c(0x2B2110);

        colors.switch = p.border_strong;
        colors.switch_thumb = p.surface;

        colors.scrollbar = p.bg.opacity(0.0);
        colors.scrollbar_thumb = p.faint.opacity(0.55);
        colors.scrollbar_thumb_hover = p.muted.opacity(0.8);
    });
}

pub const SEMIBOLD: FontWeight = FontWeight::SEMIBOLD;
pub const MEDIUM: FontWeight = FontWeight::MEDIUM;
