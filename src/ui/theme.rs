use egui::{
    Color32, Context, CornerRadius, FontId, Margin, RichText, Stroke, Style, TextStyle, Ui,
    Visuals,
};
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg_shell: Color32,
    pub bg_panel: Color32,
    pub bg_elevated: Color32,
    pub bg_hover: Color32,
    pub bg_code: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub accent_border: Color32,
    pub success: Color32,
    pub success_soft: Color32,
    pub warning: Color32,
    pub warning_soft: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
    pub link_blue: Color32,
    pub files_amber: Color32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg_shell: Color32::from_rgb(18, 21, 27),       // #12151B
            bg_panel: Color32::from_rgb(23, 27, 34),       // #171B22
            bg_elevated: Color32::from_rgb(30, 35, 45),    // #1E232D
            bg_hover: Color32::from_rgb(38, 44, 56),       // #262C38
            bg_code: Color32::from_rgb(14, 17, 22),        // #0E1116
            border_subtle: Color32::from_rgb(38, 43, 54),  // ~8% white over shell
            border_strong: Color32::from_rgb(56, 63, 77),  // ~15% white over shell
            text_primary: Color32::from_rgb(243, 240, 232),// #F3F0E8
            text_secondary: Color32::from_rgb(154, 162, 177),// #9AA2B1
            text_muted: Color32::from_rgb(104, 112, 128),  // #687080
            accent: Color32::from_rgb(224, 112, 54),       // #E07036
            accent_soft: Color32::from_rgb(53, 35, 31),    // warm orange tint on dark
            accent_border: Color32::from_rgb(128, 69, 43),
            success: Color32::from_rgb(52, 211, 153),      // emerald-400
            success_soft: Color32::from_rgb(22, 46, 41),
            warning: Color32::from_rgb(251, 191, 36),      // amber-400
            warning_soft: Color32::from_rgb(48, 40, 24),
            danger: Color32::from_rgb(248, 113, 113),      // red-400
            danger_soft: Color32::from_rgb(54, 28, 32),
            link_blue: Color32::from_rgb(56, 189, 248),    // sky-400
            files_amber: Color32::from_rgb(251, 191, 36),  // amber-400
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            bg_shell: Color32::from_rgb(246, 244, 238),    // #F6F4EE
            bg_panel: Color32::from_rgb(255, 255, 255),    // #FFFFFF
            bg_elevated: Color32::from_rgb(239, 236, 228), // #EFECE4
            bg_hover: Color32::from_rgb(231, 227, 217),    // #E7E3D9
            bg_code: Color32::from_rgb(20, 24, 31),        // dark code block for crisp syntax contrast
            border_subtle: Color32::from_rgb(222, 218, 210),
            border_strong: Color32::from_rgb(198, 193, 184),
            text_primary: Color32::from_rgb(23, 26, 33),   // #171A21
            text_secondary: Color32::from_rgb(88, 96, 110),// #58606E
            text_muted: Color32::from_rgb(133, 141, 155),  // #858D9B
            accent: Color32::from_rgb(212, 96, 38),        // #D46026
            accent_soft: Color32::from_rgb(250, 233, 223),
            accent_border: Color32::from_rgb(228, 148, 108),
            success: Color32::from_rgb(16, 150, 102),
            success_soft: Color32::from_rgb(228, 247, 239),
            warning: Color32::from_rgb(180, 110, 10),
            warning_soft: Color32::from_rgb(253, 243, 216),
            danger: Color32::from_rgb(205, 50, 50),
            danger_soft: Color32::from_rgb(253, 232, 232),
            link_blue: Color32::from_rgb(2, 132, 199),
            files_amber: Color32::from_rgb(202, 138, 4),
        }
    }

    pub fn for_theme(theme: &str) -> Self {
        if theme.eq_ignore_ascii_case("light") {
            Self::light()
        } else {
            Self::dark()
        }
    }
}

/// Memory-maps Windows system CJK & symbol fonts directly via `memmap2` (0-byte heap copy,
/// 0 ms `fontique` cold-boot blocking!) and keeps `SystemFontProvider` only as tertiary fallback.
pub fn install_native_fonts(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();

    #[cfg(windows)]
    {
        let mut loaded_cjk = false;
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
        let fonts_dir = std::path::PathBuf::from(windir).join("Fonts");

        for (file, ttc_index) in [
            ("msyh.ttc", 1u32), // Microsoft YaHei UI
            ("msyh.ttc", 0u32), // Microsoft YaHei Regular
            ("msyh.ttf", 0u32),
            ("simhei.ttf", 0u32),
        ] {
            let p = fonts_dir.join(file);
            if let Some(bytes) = mmap_static_font(&p) {
                let mut data = egui::FontData::from_static(bytes);
                data.index = ttc_index;
                fonts
                    .font_data
                    .insert("win_cjk".to_owned(), Arc::new(data));
                if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                    fam.insert(0, "win_cjk".to_owned());
                }
                if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                    fam.push("win_cjk".to_owned());
                }
                loaded_cjk = true;
                break;
            }
        }

        if let Some(bytes) = mmap_static_font(&fonts_dir.join("seguisym.ttf")) {
            fonts.font_data.insert(
                "win_sym".to_owned(),
                Arc::new(egui::FontData::from_static(bytes)),
            );
            if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                fam.push("win_sym".to_owned());
            }
            if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                fam.push("win_sym".to_owned());
            }
        }

        if loaded_cjk {
            ctx.set_fonts(fonts);
        }
    }

    // Keep OS system font provider as tertiary fallback for exotic Unicode scripts / emoji
    let provider = egui_system_font_provider::SystemFontProvider::new()
        .with_locale(Some("zh-Hans"));
    ctx.add_font_provider(Arc::new(provider));
}

#[cfg(windows)]
fn mmap_static_font(path: &std::path::Path) -> Option<&'static [u8]> {
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: Windows system font files under `%WINDIR%\Fonts` are immutable while mapped.
    let mmap = unsafe { memmap2::Mmap::map(&file).ok()? };
    if mmap.len() < 64 {
        return None;
    }
    let leaked: &'static memmap2::Mmap = Box::leak(Box::new(mmap));
    Some(&leaked[..])
}

pub fn apply_egui_theme(ctx: &Context, pal: Palette) {
    let mut visuals = if pal.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.override_text_color = Some(pal.text_primary);
    visuals.panel_fill = pal.bg_shell;
    visuals.window_fill = pal.bg_panel;
    visuals.extreme_bg_color = pal.bg_elevated;
    visuals.faint_bg_color = pal.bg_elevated;
    visuals.code_bg_color = pal.bg_elevated;
    visuals.hyperlink_color = pal.link_blue;

    visuals.selection.bg_fill = pal.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0, pal.accent);

    visuals.widgets.noninteractive.bg_fill = pal.bg_panel;
    visuals.widgets.noninteractive.weak_bg_fill = pal.bg_elevated;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.text_secondary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = pal.bg_elevated;
    visuals.widgets.inactive.weak_bg_fill = pal.bg_elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border_strong);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = pal.bg_hover;
    visuals.widgets.hovered.weak_bg_fill = pal.bg_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = pal.accent_soft;
    visuals.widgets.active.weak_bg_fill = pal.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, pal.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.widgets.open.bg_fill = pal.bg_elevated;
    visuals.widgets.open.weak_bg_fill = pal.bg_elevated;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, pal.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.open.corner_radius = CornerRadius::same(6);

    visuals.window_stroke = Stroke::new(1.0, pal.border_strong);
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);

    let mut style = Style {
        visuals,
        ..Style::default()
    };
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(11.0)),
        (TextStyle::Body, FontId::proportional(12.5)),
        (TextStyle::Button, FontId::proportional(12.0)),
        (TextStyle::Heading, FontId::proportional(15.0)),
        (TextStyle::Monospace, FontId::monospace(12.0)),
    ]
    .into();
    style.animation_time = 0.0;
    style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    style.spacing.button_padding = egui::vec2(9.0, 4.5);
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.bar_inner_margin = 2.0;

    let (theme, pref) = if pal.dark {
        (egui::Theme::Dark, egui::ThemePreference::Dark)
    } else {
        (egui::Theme::Light, egui::ThemePreference::Light)
    };
    ctx.set_theme(pref);
    ctx.set_style_of(theme, style);
}

pub fn accent_button(ui: &mut Ui, pal: Palette, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .size(12.0)
                .strong()
                .color(Color32::WHITE),
        )
        .fill(pal.accent)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(6)),
    )
}

pub fn subtle_button(ui: &mut Ui, pal: Palette, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(pal.text_primary))
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0, pal.border_subtle))
            .corner_radius(CornerRadius::same(6)),
    )
}

pub fn ghost_button(ui: &mut Ui, pal: Palette, label: &str, active: bool) -> egui::Response {
    let fill = if active {
        pal.accent_soft
    } else {
        Color32::TRANSPARENT
    };
    let text_color = if active {
        pal.accent
    } else {
        pal.text_secondary
    };
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(text_color))
            .fill(fill)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(6)),
    )
}

pub fn danger_button(ui: &mut Ui, pal: Palette, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(pal.danger))
            .fill(pal.danger_soft)
            .stroke(Stroke::new(1.0, pal.danger.gamma_multiply(0.35)))
            .corner_radius(CornerRadius::same(6)),
    )
}

pub fn keycap(ui: &mut Ui, pal: Palette, text: &str) {
    egui::Frame::NONE
        .fill(pal.bg_elevated)
        .stroke(Stroke::new(1.0, pal.border_strong))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(4, 1))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .monospace()
                    .size(10.0)
                    .color(pal.text_secondary),
            );
        });
}

pub fn badge(ui: &mut Ui, fill: Color32, stroke: Color32, text: &str, text_color: Color32) {
    egui::Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).color(text_color));
        });
}
