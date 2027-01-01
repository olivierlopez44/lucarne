//! Charte graphique : sombre, neutre, un seul accent, bordures fines.

use iced::overlay::menu as list_menu;
use iced::widget::{button, container, image, pick_list, progress_bar, text, text_input};
use iced::{Background, Border, Color, Element, Font, Shadow, Theme, font};
use std::sync::LazyLock;

// ---------------------------------------------------------------- Polices

pub const INTER_BYTES: &[u8] = include_bytes!("../assets/fonts/InterVariable.ttf");
pub const MONO_BYTES: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf");
pub const MONO_BOLD_BYTES: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf");
pub const MONO_ITALIC_BYTES: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf");
pub const MONO_BOLD_ITALIC_BYTES: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-BoldItalic.ttf");
pub const ICONS_BYTES: &[u8] = include_bytes!("../assets/fonts/lucide.ttf");

pub const UI: Font = Font::with_name("Inter Variable");
pub const UI_MEDIUM: Font = Font { weight: font::Weight::Medium, ..UI };
pub const UI_SEMI: Font = Font { weight: font::Weight::Semibold, ..UI };
pub const MONO: Font = Font::with_name("JetBrains Mono");
pub const ICONS: Font = Font::with_name("lucide");

/// Inter, déclarée avec une autre graisse. La police variable ne s'annonce
/// qu'en 400 : sans ces copies, le moteur de texte prend une police du système
/// (Segoe UI…) pour les titres. Il dessine ensuite la vraie graisse.
pub fn inter(weight: u16) -> Vec<u8> {
    let mut font = INTER_BYTES.to_vec();
    let table = font[12..].chunks_exact(16).find(|t| &t[..4] == b"OS/2").expect("police intégrée");
    let at = u32::from_be_bytes(table[8..12].try_into().unwrap()) as usize + 4; // usWeightClass
    font[at..at + 2].copy_from_slice(&weight.to_be_bytes());
    font
}

// ---------------------------------------------------------------- Couleurs

const fn hex(v: u32) -> Color {
    Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub const fn alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

/// Palette de couleurs (sombre ou claire).
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg_sidebar: Color,
    pub bg: Color,
    pub bg_term: Color,
    pub surface: Color,
    pub border: Color,
    pub border_strong: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    pub success: Color,
    pub danger: Color,
    pub star: Color,
    /// Fond des champs de saisie.
    pub field: Color,
    /// Fond des menus, vignettes et bulles.
    pub menu: Color,
    pub chip: Color,
    pub tooltip: Color,
    /// Texte posé sur l'accent (bouton principal).
    pub on_accent: Color,
    /// Couleur des voiles de survol (blanc en sombre, noir en clair).
    pub overlay: Color,
    pub shadow: f32,
    pub light: bool,
    pub violet: Color,
    pub cyan: Color,
}

pub const DARK: Palette = Palette {
    bg_sidebar: hex(0x0E0F12),
    bg: hex(0x131418),
    bg_term: hex(0x0F1013),
    surface: hex(0x1A1B20),
    border: hex(0x25262D),
    border_strong: hex(0x33353D),
    text: hex(0xE4E5EA),
    muted: hex(0x9EA1AD),
    faint: hex(0x858894),
    accent: hex(0x8AB4FF),
    success: hex(0x6FD3A0),
    danger: hex(0xF0787A),
    star: hex(0xF2C46D),
    field: hex(0x17181D),
    menu: hex(0x1F2026),
    chip: hex(0x24262E),
    tooltip: hex(0x24252C),
    on_accent: hex(0x0E1220),
    overlay: Color::WHITE,
    shadow: 0.45,
    light: false,
    violet: hex(0xC79BFF),
    cyan: hex(0x6CCFDB),
};

pub const LIGHT: Palette = Palette {
    bg_sidebar: hex(0xF1F2F5),
    bg: hex(0xFAFAFB),
    bg_term: hex(0xFFFFFF),
    surface: hex(0xFFFFFF),
    border: hex(0xE2E4E9),
    border_strong: hex(0xCDD1D9),
    text: hex(0x1C1F25),
    muted: hex(0x525864),
    faint: hex(0x676D79),
    accent: hex(0x2866DF),
    success: hex(0x117A49),
    danger: hex(0xC63535),
    star: hex(0x8F5F00),
    field: hex(0xFFFFFF),
    menu: hex(0xFFFFFF),
    chip: hex(0xFFFFFF),
    tooltip: hex(0xFFFFFF),
    on_accent: hex(0xFFFFFF),
    overlay: Color::BLACK,
    shadow: 0.14,
    light: true,
    violet: hex(0x8E44C9),
    cyan: hex(0x007A85),
};

static LIGHT_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Bascule thème clair / sombre (lu partout via `c()`).
pub fn set_light(on: bool) {
    LIGHT_MODE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Palette courante.
pub fn c() -> &'static Palette {
    if LIGHT_MODE.load(std::sync::atomic::Ordering::Relaxed) { &LIGHT } else { &DARK }
}

pub fn theme() -> Theme {
    let p = c();
    Theme::custom(
        if p.light { "Lucarne clair" } else { "Lucarne" },
        iced::theme::Palette {
            background: p.bg,
            text: p.text,
            primary: p.accent,
            success: p.success,
            warning: p.star,
            danger: p.danger,
        },
    )
}

pub fn terminal_palette() -> iced_term::ColorPalette {
    let x = |v: &str| v.to_string();
    if c().light {
        iced_term::ColorPalette {
            background: x("#FFFFFF"),
            foreground: x("#1C1F25"),
            black: x("#1C1F25"),
            red: x("#C62828"),
            green: x("#2E7D32"),
            yellow: x("#9A6700"),
            blue: x("#1F5FD6"),
            magenta: x("#8E24AA"),
            cyan: x("#00838F"),
            white: x("#6B7280"),
            bright_black: x("#4B5563"),
            bright_red: x("#E53935"),
            bright_green: x("#43A047"),
            bright_yellow: x("#B98900"),
            bright_blue: x("#2F6FEB"),
            bright_magenta: x("#AB47BC"),
            bright_cyan: x("#0097A7"),
            bright_white: x("#111318"),
            ..Default::default()
        }
    } else {
        iced_term::ColorPalette {
            background: x("#0F1013"),
            foreground: x("#D9DBE1"),
            black: x("#1A1B20"),
            red: x("#F0787A"),
            green: x("#6FD3A0"),
            yellow: x("#F2C46D"),
            blue: x("#8AB4FF"),
            magenta: x("#C79BFF"),
            cyan: x("#6CCFDB"),
            white: x("#C9CBD3"),
            bright_black: x("#5C5F6B"),
            bright_red: x("#FF9597"),
            bright_green: x("#8EE6B8"),
            bright_yellow: x("#FFD891"),
            bright_blue: x("#A9C8FF"),
            bright_magenta: x("#D9B8FF"),
            bright_cyan: x("#8FE1EA"),
            bright_white: x("#F2F3F6"),
            ..Default::default()
        }
    }
}

fn radius(r: f32) -> Border {
    Border { radius: r.into(), ..Default::default() }
}

// ---------------------------------------------------------------- Texte & icônes

pub fn icon<'a>(code: char) -> text::Text<'a> {
    text(code.to_string()).font(ICONS).size(15).line_height(1.0)
}

pub fn logo(size: u32) -> image::Image {
    // Une seule `Handle` : chaque `from_bytes` en crée une nouvelle, à redécoder.
    static LOGO: LazyLock<image::Handle> = LazyLock::new(|| image::Handle::from_bytes(&include_bytes!("../assets/logo.png")[..]));
    image(LOGO.clone()).width(size).height(size)
}

pub mod ic {
    pub const SERVER: char = '\u{e153}';
    pub const STAR: char = '\u{e176}';
    pub const PENCIL: char = '\u{e1f9}';
    pub const CPU: char = '\u{e0a9}';
    pub const ZAP: char = '\u{e1b4}';
    pub const KEYBOARD: char = '\u{e284}';
    pub const PLAY: char = '\u{e13c}';
    pub const CHEVRON_UP: char = '\u{e070}';
    pub const MEMORY: char = '\u{e445}';
    pub const HARD_DRIVE: char = '\u{e0ed}';
    pub const NETWORK: char = '\u{e125}';
    pub const THERMO: char = '\u{e186}';
    pub const ACTIVITY: char = '\u{e038}';
    pub const TRASH: char = '\u{e18e}';
    pub const PLUS: char = '\u{e13d}';
    pub const FOLDER: char = '\u{e0d7}';
    pub const FILE: char = '\u{e0c0}';
    pub const UPLOAD: char = '\u{e19e}';
    pub const DOWNLOAD: char = '\u{e0b2}';
    pub const REFRESH: char = '\u{e145}';
    pub const UP: char = '\u{e04a}';
    pub const FOLDER_PLUS: char = '\u{e0d9}';
    pub const X: char = '\u{e1b2}';
    pub const KEY: char = '\u{e4a3}';
    pub const LOCK: char = '\u{e10b}';
    pub const LINK: char = '\u{e0a2}';
    pub const ALERT: char = '\u{e077}';
    pub const RENAME: char = '\u{e320}';
    pub const COLLAPSE: char = '\u{e21c}';
    pub const CHEVRON_RIGHT: char = '\u{e06f}';
    pub const CHEVRON_DOWN: char = '\u{e06d}';
    pub const SEARCH: char = '\u{e151}';
    pub const COPY: char = '\u{e09e}';
    pub const PASTE: char = '\u{e3e8}';
    pub const ERASER: char = '\u{e28f}';
    pub const WIFI_OFF: char = '\u{e1af}';
    pub const SHIELD_CHECK: char = '\u{e1ff}';
    pub const SHIELD_ALERT: char = '\u{e1fe}';
    pub const RETRY: char = '\u{e149}';
    pub const LAPTOP: char = '\u{e1cd}';
    pub const SETTINGS: char = '\u{e154}';
    pub const EDIT: char = '\u{e31f}';
    pub const STOP: char = '\u{e084}';
    pub const FILE_CODE: char = '\u{e0c3}';
    pub const FILE_COG: char = '\u{e316}';
    pub const FILE_ARCHIVE: char = '\u{e30d}';
    pub const BINARY: char = '\u{e1f2}';
    pub const FILE_TEXT: char = '\u{e0cc}';
    pub const SCROLL: char = '\u{e45f}';
    pub const FILE_IMAGE: char = '\u{e31c}';
    pub const FILE_TERMINAL: char = '\u{e328}';
    pub const SUN: char = '\u{e178}';
    pub const MOON: char = '\u{e11e}';
    pub const INFO: char = '\u{e0f9}';
    pub const HISTORY: char = '\u{e1f5}';
    pub const ARROW_UP: char = '\u{e04a}';
    pub const ARROW_DOWN: char = '\u{e042}';
    pub const CLIP_COPY: char = '\u{e225}';
    pub const LOCK_KEY: char = '\u{e531}';
    pub const EXTERNAL: char = '\u{e0b9}';
    pub const FOLDER_SEARCH: char = '\u{e339}';
    pub const MEGAPHONE: char = '\u{e235}';
    pub const LAYERS: char = '\u{e529}';
    pub const REC: char = '\u{e345}';
    pub const SEND: char = '\u{e152}';
    pub const SPARKLES: char = '\u{e412}';
    pub const CHECK: char = '\u{e06c}';
    pub const FOLDER_OPEN: char = '\u{e247}';
    pub const PANEL_BOTTOM: char = '\u{e42c}';
    pub const EXPAND: char = '\u{e21d}';
    pub const FOLDER_SYNC: char = '\u{e4c9}';
    pub const MONITOR: char = '\u{e11d}';
    pub const TUNNEL: char = '\u{e417}';
    pub const BOOK: char = '\u{e05f}';
}

/// Icône et couleur d'un fichier selon son type.
pub fn file_icon(e: &lucarne::remote::Entry) -> (char, Color) {
    let p = c();
    if e.is_dir {
        return (ic::FOLDER, p.accent);
    }
    let ext = e.name.rsplit_once('.').map(|(_, x)| x.to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "sh" | "bash" | "py" | "pl" | "lua" | "rb" | "js" => (ic::FILE_TERMINAL, p.success),
        "c" | "h" | "cpp" | "hpp" | "cc" | "rs" | "go" | "java" | "qml" | "ts" => (ic::FILE_CODE, p.success),
        "conf" | "cfg" | "ini" | "json" | "yaml" | "yml" | "toml" | "xml" | "service" | "rules" | "env" | "properties" | "cnf" => {
            (ic::FILE_COG, p.accent)
        }
        "tar" | "gz" | "tgz" | "xz" | "bz2" | "zip" | "7z" | "zst" | "ipk" | "deb" | "rpm" | "swu" | "cpio" => (ic::FILE_ARCHIVE, p.violet),
        "bin" | "img" | "hex" | "elf" | "so" | "ko" | "fw" | "ubi" | "ubifs" | "squashfs" | "ext4" | "wic" | "dtb" | "itb" | "uimage" | "srec" | "s19" => {
            (ic::BINARY, p.star)
        }
        "log" | "out" => (ic::SCROLL, p.muted),
        "txt" | "md" | "csv" | "rst" => (ic::FILE_TEXT, p.muted),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "svg" | "ico" | "webp" => (ic::FILE_IMAGE, p.cyan),
        _ if e.is_exec() => (ic::FILE_TERMINAL, p.success),
        _ => (ic::FILE, p.faint),
    }
}

/// Petit titre de section en capitales.
pub fn caption<'a, M: 'a>(s: &str) -> Element<'a, M> {
    text(s.to_uppercase()).size(10.5).font(UI_SEMI).color(c().faint).into()
}

// ---------------------------------------------------------------- Boutons

/// Bouton discret : transparent, fond léger au survol.
pub fn ghost(_: &Theme, status: button::Status) -> button::Style {
    let (bg, fg) = match status {
        button::Status::Hovered => (Some(alpha(c().overlay, 0.06)), c().text),
        button::Status::Pressed => (Some(alpha(c().overlay, 0.10)), c().text),
        button::Status::Disabled => (None, alpha(c().muted, 0.35)),
        button::Status::Active => (None, c().muted),
    };
    button::Style {
        background: bg.map(Background::Color),
        text_color: fg,
        border: radius(6.0),
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn ghost_danger(t: &Theme, status: button::Status) -> button::Style {
    let mut s = ghost(t, status);
    if matches!(status, button::Status::Hovered | button::Status::Pressed) {
        s.text_color = c().danger;
        s.background = Some(alpha(c().danger, 0.10).into());
    }
    s
}

/// Bouton principal : accent en aplat doux.
pub fn primary(_: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered => alpha(c().accent, 0.92),
        button::Status::Pressed => alpha(c().accent, 0.80),
        button::Status::Disabled => alpha(c().accent, 0.25),
        button::Status::Active => c().accent,
    };
    button::Style {
        background: Some(bg.into()),
        text_color: c().on_accent,
        border: radius(7.0),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Bouton secondaire : contour fin.
pub fn outline(_: &Theme, status: button::Status) -> button::Style {
    let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: hover.then(|| alpha(c().overlay, 0.04).into()),
        text_color: if hover { c().text } else { c().muted },
        border: Border { color: c().border_strong, width: 1.0, radius: 7.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn danger_soft(_: &Theme, status: button::Status) -> button::Style {
    let a = if matches!(status, button::Status::Hovered) { 0.22 } else { 0.14 };
    button::Style {
        background: Some(alpha(c().danger, a).into()),
        text_color: c().danger,
        border: radius(7.0),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Carte de session de l'écran d'accueil.
pub fn session_card(_: &Theme, status: button::Status) -> button::Style {
    let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(c().surface.into()),
        text_color: c().text,
        border: Border { color: if hover { alpha(c().accent, 0.6) } else { c().border }, width: 1.0, radius: 10.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Ligne de la liste des sessions (bouton pleine largeur).
pub fn list_row(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = match status {
            _ if active => Some(alpha(c().accent, 0.10)),
            button::Status::Hovered => Some(alpha(c().overlay, 0.045)),
            button::Status::Pressed => Some(alpha(c().overlay, 0.08)),
            _ => None,
        };
        button::Style {
            background: bg.map(Background::Color),
            text_color: c().text,
            border: radius(8.0),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// Onglet de la barre du haut.
pub fn tab(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if active {
                Some(c().surface.into())
            } else if hover {
                Some(alpha(c().overlay, 0.035).into())
            } else {
                None
            },
            text_color: if active || hover { c().text } else { c().muted },
            border: Border {
                color: if active { c().border } else { Color::TRANSPARENT },
                width: 1.0,
                radius: 8.0.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// Choix segmenté (ex. clé / mot de passe).
pub fn segment(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hover = matches!(status, button::Status::Hovered);
        button::Style {
            background: if active {
                Some(c().border_strong.into())
            } else if hover {
                Some(alpha(c().overlay, 0.04).into())
            } else {
                None
            },
            text_color: if active { c().text } else { c().muted },
            border: radius(6.0),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

// ---------------------------------------------------------------- Conteneurs

pub fn sidebar(_: &Theme) -> container::Style {
    container::Style {
        background: Some(c().bg_sidebar.into()),
        border: Border { color: c().border, width: 0.0, radius: 0.0.into() },
        ..Default::default()
    }
}

pub fn bg(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style { background: Some(c.into()), ..Default::default() }
}

/// Aplat aux coins arrondis : cases à cocher, vignettes, jauges.
pub fn bg_round(c: Color, r: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style { background: Some(c.into()), border: radius(r), ..Default::default() }
}

/// Poignée de redimensionnement (1 px, accent au survol / pendant le glissé).
pub fn splitter(active: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(if active { alpha(c().accent, 0.8) } else { c().border }.into()),
        ..Default::default()
    }
}

/// Pastille d'initiales (mode compact).
pub fn avatar(open: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(if open { alpha(c().accent, 0.14) } else { c().surface }.into()),
        border: Border {
            color: if open { alpha(c().accent, 0.45) } else { c().border },
            width: 1.0,
            radius: 9.0.into(),
        },
        text_color: Some(if open { c().accent } else { c().text }),
        ..Default::default()
    }
}

/// Menu contextuel flottant.
pub fn menu(_: &Theme) -> container::Style {
    container::Style {
        background: Some(c().menu.into()),
        border: Border { color: c().border_strong, width: 1.0, radius: 9.0.into() },
        shadow: Shadow {
            color: alpha(Color::BLACK, c().shadow),
            offset: iced::Vector::new(0.0, 6.0),
            blur_radius: 18.0,
        },
        text_color: Some(c().text),
        ..Default::default()
    }
}

/// Entrée de menu : pleine largeur, surbrillance au survol.
pub fn menu_item(_: &Theme, status: button::Status) -> button::Style {
    let (bg, fg) = match status {
        button::Status::Hovered | button::Status::Pressed => (Some(alpha(c().accent, 0.16)), c().text),
        button::Status::Disabled => (None, alpha(c().muted, 0.4)),
        button::Status::Active => (None, c().text),
    };
    button::Style {
        background: bg.map(Background::Color),
        text_color: fg,
        border: radius(6.0),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Bandeau d'état au-dessus du terminal.
pub fn banner(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(alpha(c, 0.10).into()),
        border: Border { color: alpha(c, 0.30), width: 1.0, radius: 8.0.into() },
        text_color: Some(c),
        ..Default::default()
    }
}

/// Vignette du fichier qui suit le curseur pendant un glisser.
pub fn drag_chip(_: &Theme) -> container::Style {
    container::Style {
        background: Some(c().chip.into()),
        border: Border { color: alpha(c().accent, 0.6), width: 1.0, radius: 7.0.into() },
        shadow: Shadow { color: alpha(Color::BLACK, c().shadow + 0.05), offset: iced::Vector::new(0.0, 4.0), blur_radius: 14.0 },
        text_color: Some(c().text),
        ..Default::default()
    }
}

/// Liste qui accepte le dépôt en cours (glisser interne).
pub fn drop_target(on: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: on.then(|| alpha(c().accent, 0.06).into()),
        border: Border {
            color: if on { alpha(c().accent, 0.55) } else { Color::TRANSPARENT },
            width: 1.0,
            radius: 8.0.into(),
        },
        ..Default::default()
    }
}

/// Notification (bas droite).
pub fn toast(error: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let p = c();
        let edge = if error { p.danger } else { p.success };
        container::Style {
            background: Some(p.menu.into()),
            border: Border { color: alpha(edge, 0.55), width: 1.0, radius: 10.0.into() },
            shadow: Shadow { color: alpha(Color::BLACK, p.shadow), offset: iced::Vector::new(0.0, 6.0), blur_radius: 18.0 },
            text_color: Some(p.text),
            ..Default::default()
        }
    }
}

/// Séparateur d'un pixel.
pub fn hairline(_: &Theme) -> container::Style {
    container::Style { background: Some(c().border.into()), ..Default::default() }
}

pub fn card(_: &Theme) -> container::Style {
    container::Style {
        background: Some(c().surface.into()),
        border: Border { color: c().border, width: 1.0, radius: 12.0.into() },
        ..Default::default()
    }
}

pub fn field_box(_: &Theme) -> container::Style {
    container::Style {
        background: Some(c().field.into()),
        border: Border { color: c().border, width: 1.0, radius: 8.0.into() },
        ..Default::default()
    }
}

pub fn segment_box(_: &Theme) -> container::Style {
    container::Style {
        background: Some(c().field.into()),
        border: Border { color: c().border, width: 1.0, radius: 8.0.into() },
        ..Default::default()
    }
}

pub fn file_row(selected: bool, hovered: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: if selected {
            Some(alpha(c().accent, 0.13).into())
        } else if hovered {
            Some(alpha(c().overlay, 0.04).into())
        } else {
            None
        },
        border: radius(6.0),
        ..Default::default()
    }
}

pub fn drop_zone(_: &Theme) -> container::Style {
    container::Style {
        background: Some(alpha(c().accent, 0.08).into()),
        border: Border { color: alpha(c().accent, 0.6), width: 1.0, radius: 10.0.into() },
        text_color: Some(c().accent),
        ..Default::default()
    }
}

pub fn notice(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(alpha(c, 0.08).into()),
        border: Border { color: alpha(c, 0.25), width: 1.0, radius: 8.0.into() },
        text_color: Some(c),
        ..Default::default()
    }
}

pub fn tooltip_box(_: &Theme) -> container::Style {
    container::Style {
        background: Some(c().tooltip.into()),
        border: Border { color: c().border_strong, width: 1.0, radius: 6.0.into() },
        text_color: Some(c().text),
        ..Default::default()
    }
}

pub fn dot(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(c.into()),
        border: radius(4.0),
        ..Default::default()
    }
}

// ---------------------------------------------------------------- Champs

/// Champ de saisie avec bordure fine qui s'allume au focus.
pub fn input(_: &Theme, status: text_input::Status) -> text_input::Style {
    let border = match status {
        text_input::Status::Focused { .. } => alpha(c().accent, 0.7),
        text_input::Status::Hovered => c().border_strong,
        _ => c().border,
    };
    text_input::Style {
        background: c().field.into(),
        border: Border { color: border, width: 1.0, radius: 8.0.into() },
        icon: c().muted,
        placeholder: c().faint,
        value: c().text,
        selection: alpha(c().accent, 0.3),
    }
}

/// Liste déroulante, habillée comme un champ de saisie.
pub fn select<'a, T, L, V, M>(options: L, selected: Option<V>, on_select: impl Fn(T) -> M + 'a) -> pick_list::PickList<'a, T, L, V, M>
where
    T: ToString + PartialEq + Clone + 'a,
    L: std::borrow::Borrow<[T]> + 'a,
    V: std::borrow::Borrow<T> + 'a,
    M: Clone,
{
    pick_list(options, selected, on_select)
        .style(|_, status| pick_list::Style {
            text_color: c().text,
            placeholder_color: c().faint,
            handle_color: c().muted,
            background: c().field.into(),
            border: Border {
                color: match status {
                    pick_list::Status::Active => c().border,
                    pick_list::Status::Hovered => c().border_strong,
                    pick_list::Status::Opened { .. } => alpha(c().accent, 0.7),
                },
                width: 1.0,
                radius: 8.0.into(),
            },
        })
        .menu_style(|_| list_menu::Style {
            background: c().menu.into(),
            border: Border { color: c().border_strong, width: 1.0, radius: 8.0.into() },
            text_color: c().text,
            selected_text_color: c().text,
            selected_background: alpha(c().accent, 0.16).into(),
            shadow: Shadow { color: alpha(Color::BLACK, c().shadow), offset: iced::Vector::new(0.0, 6.0), blur_radius: 18.0 },
        })
}

/// Champ sans bordure (à l'intérieur d'un `field_box`).
pub fn input_bare(_: &Theme, _: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Color::TRANSPARENT.into(),
        border: Border::default(),
        icon: c().muted,
        placeholder: c().faint,
        value: c().text,
        selection: alpha(c().accent, 0.3),
    }
}

pub fn progress(_: &Theme) -> progress_bar::Style {
    progress_bar::Style {
        background: c().border.into(),
        bar: c().accent.into(),
        border: radius(2.0),
    }
}

/// Barre de défilement du terminal (curseur vertical déguisé en ascenseur).
pub fn scrollbar_slider(_t: &Theme, status: iced::widget::slider::Status) -> iced::widget::slider::Style {
    use iced::widget::slider::{Handle, HandleShape, Rail, Status, Style};
    let p = c();
    let thumb = match status {
        Status::Hovered | Status::Dragged => p.muted,
        _ => p.border_strong,
    };
    Style {
        rail: Rail {
            backgrounds: (Color::TRANSPARENT.into(), Color::TRANSPARENT.into()),
            width: 6.0,
            border: iced::Border { radius: 3.0.into(), ..Default::default() },
        },
        handle: Handle {
            shape: HandleShape::Rectangle { width: 40, border_radius: 3.0.into() },
            background: thumb.into(),
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
        },
    }
}

/// Petite pastille pour un raccourci clavier (F9, Alt+R…).
pub fn key_badge(_: &Theme) -> container::Style {
    let p = c();
    container::Style {
        background: Some(p.surface.into()),
        border: iced::Border { color: p.border_strong, width: 1.0, radius: 3.0.into() },
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Règle WCAG AA : 4,5 pour 1 au moins entre un petit texte et son fond.
    #[test]
    fn inter_annonce_ses_graisses() {
        for w in [500, 600] {
            let font = inter(w);
            assert_eq!(ttf_parser::Face::parse(&font, 0).unwrap().weight().to_number(), w);
        }
    }

    #[test]
    fn textes_lisibles_dans_les_deux_themes() {
        for p in [DARK, LIGHT] {
            for (i, text) in [p.text, p.muted, p.faint, p.accent, p.success, p.danger, p.star, p.violet, p.cyan].into_iter().enumerate() {
                for (j, bg) in [p.bg_sidebar, p.bg, p.bg_term, p.surface, p.field, p.menu].into_iter().enumerate() {
                    let c = text.relative_contrast(bg);
                    assert!(c >= 4.5, "thème clair : {}, texte n° {i} sur fond n° {j} : {c:.2}", p.light);
                }
            }
            assert!(p.on_accent.relative_contrast(p.accent) >= 4.5);
        }
    }
}
