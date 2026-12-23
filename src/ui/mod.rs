pub mod image_cache;
pub mod inspector;
pub mod settings_view;
pub mod snippets_view;
pub mod stack_view;
pub mod theme;

use crate::formatters::format_relative_time;
use crate::models::{AppSettings, ClipItem, ClipKind, StackState};
use crate::runtime::{set_prevent_blur_auto_hide, AppRuntime, UiEvent};
use crate::ui::image_cache::ImageTextureCache;
use crate::ui::inspector::{draw_divider, ClipInspectorState, InspectorAction};
use crate::ui::settings_view::{SettingsViewAction, SettingsViewState};
use crate::ui::snippets_view::{SnippetViewAction, SnippetsViewState};
use crate::ui::stack_view::{StackViewAction, StackViewState};
use crate::ui::theme::{accent_button, apply_egui_theme, keycap, subtle_button, Palette};
use chrono::Utc;
use egui::{
    Color32, Context, CornerRadius, FontId, Key, Margin, Pos2, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, Vec2,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    History,
    Stack,
    Snippets,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryFilter {
    All,
    Pinned,
    Text,
    Code,
    Link,
    Color,
    Image,
    Files,
}

impl CategoryFilter {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Pinned => "pinned",
            Self::Text => "text",
            Self::Code => "code",
            Self::Link => "link",
            Self::Color => "color",
            Self::Image => "image",
            Self::Files => "files",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Pinned => "已固定",
            Self::Text => "文本",
            Self::Code => "代码",
            Self::Link => "链接",
            Self::Color => "颜色",
            Self::Image => "图片",
            Self::Files => "文件",
        }
    }
}

const ALL_CATEGORIES: &[CategoryFilter] = &[
    CategoryFilter::All,
    CategoryFilter::Pinned,
    CategoryFilter::Text,
    CategoryFilter::Code,
    CategoryFilter::Link,
    CategoryFilter::Color,
    CategoryFilter::Image,
    CategoryFilter::Files,
];

pub struct UiFrameSignals {
    pub start_window_drag: bool,
    pub theme_changed_dark: Option<bool>,
    pub next_repaint_in: Option<Duration>,
}

pub struct CliponUiApp {
    rt: AppRuntime,
    pub active_tab: ActiveTab,
    pub category: CategoryFilter,
    pub search: String,
    clips: Vec<Arc<ClipItem>>,
    selected_index: usize,
    scroll_to_selected: bool,
    settings: AppSettings,
    stack: StackState,

    quick_select_mode: bool,
    show_composer: bool,
    composer_text: String,
    composer_pin: bool,
    focus_search_next: bool,
    last_pointer_pos: Option<Pos2>,
    pending_hover_preview: Option<(usize, Instant)>,

    toast: Option<(String, Instant)>,
    applied_dark_theme: Option<bool>,
    last_clips_gen: u64,

    inspector: ClipInspectorState,
    stack_view: StackViewState,
    snippets_view: SnippetsViewState,
    settings_view: SettingsViewState,
    images: ImageTextureCache,
    pub last_tab_rects: [Rect; 4],
    pub last_mon_btn_rect: Rect,
    pub last_theme_btn_rect: Rect,
}

impl CliponUiApp {
    pub fn new(rt: AppRuntime) -> Self {
        let settings = rt.state.db.get_settings();
        let stack = rt.get_stack_state();
        let clips = rt
            .state
            .db
            .query_clip_refs(None, Some("all"), 300)
            .unwrap_or_default();
        let gen = rt.state.db.clips_generation();

        Self {
            rt,
            active_tab: ActiveTab::History,
            category: CategoryFilter::All,
            search: String::new(),
            clips,
            selected_index: 0,
            scroll_to_selected: false,
            settings,
            stack,
            quick_select_mode: false,
            show_composer: false,
            composer_text: String::new(),
            composer_pin: false,
            focus_search_next: true,
            last_pointer_pos: None,
            pending_hover_preview: None,
            toast: None,
            applied_dark_theme: None,
            last_clips_gen: gen,
            inspector: ClipInspectorState::default(),
            stack_view: StackViewState::default(),
            snippets_view: SnippetsViewState::default(),
            settings_view: SettingsViewState::default(),
            images: ImageTextureCache::default(),
            last_tab_rects: [Rect::NOTHING; 4],
            last_mon_btn_rect: Rect::NOTHING,
            last_theme_btn_rect: Rect::NOTHING,
        }
    }

    pub fn is_dark_theme(&self) -> bool {
        !self.settings.theme.eq_ignore_ascii_case("light")
    }

    pub fn notify(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    pub fn reload_clips(&mut self) {
        let q = if self.search.trim().is_empty() {
            None
        } else {
            Some(self.search.as_str())
        };
        let list = self
            .rt
            .state
            .db
            .query_clip_refs(q, Some(self.category.as_str()), 300)
            .unwrap_or_default();
        self.last_clips_gen = self.rt.state.db.clips_generation();
        self.clips = list;
        if !self.quick_select_mode {
            if self.clips.is_empty() {
                self.selected_index = 0;
            } else {
                self.selected_index = self.selected_index.min(self.clips.len() - 1);
            }
        }
    }

    pub fn on_overlay_hidden(&mut self) {
        self.images.shed_memory_on_hide();
        self.quick_select_mode = false;
        self.pending_hover_preview = None;
    }

    pub fn handle_decoded_image(
        &mut self,
        ctx: &Context,
        clip_id: String,
        width: usize,
        height: usize,
        rgba: Vec<u8>,
    ) {
        self.images
            .insert_decoded_full_image(ctx, clip_id, width, height, rgba);
    }

    pub fn handle_ui_event(&mut self, ev: UiEvent) {
        match ev {
            UiEvent::RequestRepaint => {}
            UiEvent::ShowOverlay { focus_search } => {
                self.quick_select_mode = false;
                self.active_tab = ActiveTab::History;
                self.last_pointer_pos = None;
                self.pending_hover_preview = None;
                self.reload_clips();
                self.selected_index = 0;
                self.scroll_to_selected = true;
                self.focus_search_next = focus_search;
            }
            UiEvent::HideOverlay => {
                self.on_overlay_hidden();
            }
            UiEvent::QuickSelectOpen {
                clips,
                selected_index,
            } => {
                self.quick_select_mode = true;
                self.active_tab = ActiveTab::History;
                self.search.clear();
                self.category = CategoryFilter::All;
                self.last_pointer_pos = None;
                self.pending_hover_preview = None;
                self.clips = clips;
                self.last_clips_gen = self.rt.state.db.clips_generation();
                self.selected_index = selected_index;
                self.scroll_to_selected = true;
                self.focus_search_next = false;
            }
            UiEvent::QuickSelectIndex(idx) => {
                self.last_pointer_pos = None;
                self.pending_hover_preview = None;
                self.selected_index = idx.min(self.clips.len().saturating_sub(1));
                self.scroll_to_selected = true;
            }
            UiEvent::QuickSelectStayOpen | UiEvent::QuickSelectCancel => {
                self.quick_select_mode = false;
            }
            UiEvent::ClipsUpdated => {
                self.reload_clips();
                self.settings_view.mark_dirty();
            }
            UiEvent::StackUpdated(st) => {
                self.stack = st;
            }
            UiEvent::SettingsUpdated(cfg) => {
                self.settings = cfg.clone();
                self.settings_view.sync_from_settings(&cfg);
                self.settings_view.mark_dirty();
            }
            UiEvent::SnippetsUpdated => {
                self.snippets_view.mark_dirty();
                self.settings_view.mark_dirty();
            }
            UiEvent::SyncFinished(res) => {
                let mut acts = Vec::new();
                self.settings_view.on_sync_finished(res, &mut acts);
                for a in acts {
                    if let SettingsViewAction::Notify(msg) = a {
                        self.notify(msg);
                    }
                }
            }
            UiEvent::ImagePreviewFailed { clip_id } => {
                self.images.mark_full_image_failed(clip_id);
            }
            UiEvent::ImagePreviewDecoded { .. } => {}
            UiEvent::Toast(msg) => {
                self.notify(msg);
            }
            UiEvent::RebindHotkeys(_)
            | UiEvent::GlobalHotkeyTriggered(_)
            | UiEvent::TrayLeftClick
            | UiEvent::TrayMenuAction(_)
            | UiEvent::Quit => {}
        }
    }

    fn exit_quick_select(&mut self) {
        if self.quick_select_mode {
            self.quick_select_mode = false;
            self.rt.cancel_quick_select_session(false);
        }
    }

    fn sync_prevent_blur_flag(&self) {
        // Pure-Rust egui renders all dropdowns/editors inside our own HWND (no external OS modal
        // pickers), and hiding preserves in-memory drafts. Always allow clicking outside to
        // auto-hide the AlwaysOnTop overlay across all 4 tabs (History/Stack/Snippets/Settings).
        set_prevent_blur_auto_hide(false);
    }

    pub fn render_ui(&mut self, ctx: &Context, ui: &mut Ui) -> UiFrameSignals {
        let mut signals = UiFrameSignals {
            start_window_drag: false,
            theme_changed_dark: None,
            next_repaint_in: None,
        };

        // Keep clip list fresh if DB mutated while UI was closed
        if self.rt.state.db.clips_generation() != self.last_clips_gen && !self.quick_select_mode {
            self.reload_clips();
        }

        let is_dark = self.is_dark_theme();
        let pal = Palette::for_theme(&self.settings.theme);
        if self.applied_dark_theme != Some(is_dark) {
            apply_egui_theme(ctx, pal);
            self.applied_dark_theme = Some(is_dark);
            signals.theme_changed_dark = Some(is_dark);
        }

        // Expire toast cleanly
        if let Some((_, since)) = &self.toast {
            let elapsed = since.elapsed();
            if elapsed >= Duration::from_millis(2400) {
                self.toast = None;
            } else {
                signals.next_repaint_in = Some(Duration::from_millis(2400) - elapsed);
            }
        }

        // Flush debounced hover-preview selection cleanly when fast pointer sweep settles (25ms)
        if let Some((target_idx, since)) = self.pending_hover_preview {
            let elapsed = since.elapsed();
            if elapsed >= Duration::from_millis(25) {
                self.pending_hover_preview = None;
                if target_idx < self.clips.len() && self.selected_index != target_idx {
                    self.selected_index = target_idx;
                    self.rt.sync_quick_select_index_from_ui(target_idx);
                }
            } else {
                let rem = Duration::from_millis(25) - elapsed;
                signals.next_repaint_in = Some(match signals.next_repaint_in {
                    Some(cur) => cur.min(rem),
                    None => rem,
                });
            }
        }

        self.sync_prevent_blur_flag();
        self.handle_keyboard_shortcuts(ctx);

        // Outer border frame (frameless desktop overlay)
        let outer_rect = ui.max_rect();

        // 1. TOP HEADER (Draggable frameless titlebar — drag zone registered FIRST at Z-index 0!)
        egui::Panel::top("clipon_header")
            .exact_size(44.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::NONE
                    .fill(pal.bg_shell)
                    .inner_margin(Margin::symmetric(14, 7)),
            )
            .show(ui, |ui| {
                // CRITICAL Z-ORDER FIX: register drag background BEFORE any header buttons,
                // using `Sense::click_and_drag()` so buttons on top receive 100% of clicks & hovers
                // while dragging empty bar space never triggers accidental drags on stationary clicks!
                let full_header_rect = ui.max_rect().expand2(egui::vec2(14.0, 7.0));
                let drag_resp = ui.interact(
                    full_header_rect,
                    ui.scope_id().with("header_drag_zone"),
                    Sense::click_and_drag(),
                );
                let mut any_header_control_active = false;

                ui.horizontal_centered(|ui| {
                    // Brand mark `clipon.` (non-selectable so dragging over brand moves window cleanly)
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add(
                            egui::Label::new(
                                RichText::new("clipon")
                                    .size(15.5)
                                    .strong()
                                    .color(pal.text_primary),
                            )
                            .selectable(false),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(".").size(17.5).strong().color(pal.accent),
                            )
                            .selectable(false),
                        );
                    });

                    ui.add_space(6.0);

                    // AES-256-GCM encryption pill (non-selectable)
                    egui::Frame::NONE
                        .fill(pal.bg_elevated)
                        .stroke(Stroke::new(1.0, pal.border_subtle))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new("● AES-256-GCM")
                                        .monospace()
                                        .size(10.0)
                                        .color(pal.text_secondary),
                                )
                                .selectable(false),
                            );
                        });

                    // Monitoring toggle pill
                    let mon_on = self.settings.monitoring_enabled;
                    let (mon_lbl, mon_fg, mon_bg, mon_bd) = if mon_on {
                        ("● 监听中", pal.success, pal.success_soft, pal.success)
                    } else {
                        ("○ 已暂停", pal.warning, pal.warning_soft, pal.warning)
                    };
                    let mon_resp = ui
                        .add(
                            egui::Button::new(RichText::new(mon_lbl).size(10.5).color(mon_fg))
                                .fill(mon_bg)
                                .stroke(Stroke::new(1.0, mon_bd.gamma_multiply(0.35)))
                                .corner_radius(CornerRadius::same(10)),
                        )
                        .on_hover_text("点击暂停或恢复剪贴板实时记录");
                    self.last_mon_btn_rect = mon_resp.rect;
                    any_header_control_active |=
                        mon_resp.hovered() || mon_resp.is_pointer_button_down_on();
                    if mon_resp.clicked() {
                        let mut next = self.settings.clone();
                        next.monitoring_enabled = !mon_on;
                        if let Ok(saved) = self.rt.update_app_settings(next) {
                            self.settings = saved;
                        }
                    }

                    ui.add_space(10.0);

                    // Primary 4 Navigation Tabs
                    egui::Frame::NONE
                        .fill(pal.bg_elevated)
                        .stroke(Stroke::new(1.0, pal.border_subtle))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let stack_lbl = if !self.stack.items.is_empty()
                                    || self.stack.collect_mode
                                {
                                    format!("粘贴栈 {}", self.stack.items.len())
                                } else {
                                    "粘贴栈".to_string()
                                };
                                for (idx, (tab, lbl)) in [
                                    (ActiveTab::History, "历史检索".to_string()),
                                    (ActiveTab::Stack, stack_lbl),
                                    (ActiveTab::Snippets, "常用片段".to_string()),
                                    (ActiveTab::Settings, "规则与安全".to_string()),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    let active = self.active_tab == tab;
                                    let mut btn = egui::Button::new(
                                        RichText::new(lbl).size(11.8).color(if active {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        }),
                                    )
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6));
                                    if active {
                                        btn = btn.fill(pal.bg_panel);
                                    } else {
                                        btn = btn.frame_when_inactive(false);
                                    }
                                    let tab_resp = ui.add(btn);
                                    self.last_tab_rects[idx] = tab_resp.rect;
                                    any_header_control_active |=
                                        tab_resp.hovered() || tab_resp.is_pointer_button_down_on();
                                    if tab_resp.clicked() {
                                        self.active_tab = tab;
                                        if tab == ActiveTab::Settings {
                                            self.settings_view.mark_dirty();
                                        } else if tab == ActiveTab::Snippets {
                                            self.snippets_view.mark_dirty();
                                        }
                                    }
                                }
                            });
                        });

                    // Right window controls
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let close_resp = ui
                            .add(
                                egui::Button::new(
                                    RichText::new("×").size(15.0).color(pal.text_secondary),
                                )
                                .frame_when_inactive(false)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .on_hover_text("隐藏至系统托盘 (Esc)");
                        any_header_control_active |=
                            close_resp.hovered() || close_resp.is_pointer_button_down_on();
                        if close_resp.clicked() {
                            self.rt.cancel_quick_select_session(true);
                        }

                        let theme_lbl = if is_dark { "浅色" } else { "深色" };
                        let theme_resp = ui
                            .add(
                                egui::Button::new(
                                    RichText::new(theme_lbl)
                                        .size(11.5)
                                        .color(pal.text_secondary),
                                )
                                .frame_when_inactive(false)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .on_hover_text("切换深色 / 纸感浅色主题");
                        self.last_theme_btn_rect = theme_resp.rect;
                        any_header_control_active |=
                            theme_resp.hovered() || theme_resp.is_pointer_button_down_on();
                        if theme_resp.clicked() {
                            let mut next = self.settings.clone();
                            next.theme = if is_dark {
                                "light".to_string()
                            } else {
                                "dark".to_string()
                            };
                            if let Ok(saved) = self.rt.update_app_settings(next) {
                                self.settings = saved;
                            }
                        }

                        let mut new_btn = egui::Button::new(
                            RichText::new("+ 新建").size(11.5).color(pal.text_secondary),
                        )
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(6));
                        if self.show_composer {
                            new_btn = new_btn.fill(pal.bg_hover);
                        } else {
                            new_btn = new_btn.frame_when_inactive(false);
                        }
                        let new_resp = ui
                            .add(new_btn)
                            .on_hover_text("手动新建一条剪贴板记录");
                        any_header_control_active |=
                            new_resp.hovered() || new_resp.is_pointer_button_down_on();
                        if new_resp.clicked() {
                            self.active_tab = ActiveTab::History;
                            self.show_composer = !self.show_composer;
                        }
                    });
                });

                // Only start modal-free Win32 drag when actually dragging empty bar space!
                if !any_header_control_active
                    && drag_resp.drag_started_by(egui::PointerButton::Primary)
                {
                    signals.start_window_drag = true;
                }
            });

        // 2. BOTTOM SHORTCUT HINT FOOTER
        egui::Panel::bottom("clipon_footer")
            .exact_size(28.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::NONE
                    .fill(pal.bg_shell)
                    .stroke(Stroke::new(1.0, pal.border_subtle))
                    .inner_margin(Margin::symmetric(14, 4)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    keycap(ui, pal, "单击");
                    ui.label(RichText::new("/").size(10.0).color(pal.text_muted));
                    keycap(ui, pal, "↵");
                    ui.label(RichText::new("粘贴并关闭").size(10.5).color(pal.text_muted));
                    ui.add_space(6.0);
                    keycap(ui, pal, "↑↓");
                    ui.label(RichText::new("预览").size(10.5).color(pal.text_muted));
                    ui.add_space(6.0);
                    keycap(ui, pal, "⇧↵");
                    ui.label(RichText::new("纯文本").size(10.5).color(pal.text_muted));
                    ui.add_space(6.0);
                    keycap(ui, pal, "Ctrl+P");
                    ui.label(RichText::new("固定").size(10.5).color(pal.text_muted));
                    ui.add_space(6.0);
                    keycap(ui, pal, "Ctrl+S");
                    ui.label(RichText::new("入栈").size(10.5).color(pal.text_muted));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        keycap(ui, pal, &self.settings.shortcut_stack_paste);
                        ui.label(RichText::new("出栈").size(10.5).color(pal.text_muted));
                        ui.add_space(6.0);
                        keycap(ui, pal, &self.settings.shortcut_toggle);
                        ui.label(RichText::new("呼出").size(10.5).color(pal.text_muted));
                        if self.settings.hold_ctrl_v_enabled {
                            ui.add_space(6.0);
                            keycap(ui, pal, "Ctrl+V");
                            ui.label(RichText::new("长按").size(10.5).color(pal.text_muted));
                        }
                    });
                });
            });

        // 3. CENTRAL MAIN BODY
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(pal.bg_panel))
            .show(ui, |ui| {
                draw_divider(ui, pal.border_subtle);

                // Optional Manual Clip Composer Drawer
                if self.show_composer {
                    self.render_composer_drawer(ui, pal);
                    draw_divider(ui, pal.border_strong);
                }

                // Optional Quick-Select Mode Banner
                if self.quick_select_mode && self.active_tab == ActiveTab::History {
                    self.render_quick_select_banner(ui, pal);
                    draw_divider(ui, pal.accent_border);
                }

                match self.active_tab {
                    ActiveTab::History => self.render_history_view(ctx, ui, pal),
                    ActiveTab::Stack => {
                        let mut acts = Vec::new();
                        self.stack_view.render(
                            ui,
                            pal,
                            &self.stack,
                            &self.settings.shortcut_stack_paste,
                            &mut acts,
                        );
                        self.apply_stack_actions(acts);
                    }
                    ActiveTab::Snippets => {
                        let mut acts = Vec::new();
                        self.snippets_view
                            .render(ui, pal, &self.rt.state.db, &mut acts);
                        for act in acts {
                            match act {
                                SnippetViewAction::PasteSnippet(id) => {
                                    if let Err(err) = self.rt.paste_snippet(&id) {
                                        self.notify(err);
                                    }
                                }
                                SnippetViewAction::Notify(msg) => self.notify(msg),
                            }
                        }
                    }
                    ActiveTab::Settings => {
                        let mut acts = Vec::new();
                        let cfg_clone = self.settings.clone();
                        self.settings_view
                            .render(ui, pal, &self.rt.state.db, &cfg_clone, &mut acts);
                        self.apply_settings_actions(acts);
                    }
                }
            });

        // 4. FLOATING TOAST NOTIFICATION PILL
        if let Some((msg, _)) = &self.toast {
            let toast_text = msg.clone();
            egui::Area::new(ui.scope_id().with("clipon_toast_pill"))
                .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -38.0))
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(Color32::from_rgb(27, 32, 41))
                        .stroke(Stroke::new(1.0, pal.accent))
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::symmetric(14, 6))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(toast_text)
                                    .size(11.5)
                                    .strong()
                                    .color(Color32::from_rgb(243, 240, 232)),
                            );
                        });
                });
        }

        // Crisp 1px outer shell frame border (critical for frameless overlays!)
        ui.painter().rect_stroke(
            outer_rect,
            CornerRadius::ZERO,
            Stroke::new(1.0, pal.border_strong),
            egui::StrokeKind::Inside,
        );

        signals
    }

    fn render_composer_drawer(&mut self, ui: &mut Ui, pal: Palette) {
        egui::Frame::NONE
            .fill(pal.bg_elevated)
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.composer_text)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text("输入文本、代码、链接或 #HEX 颜色值，直接归档入加密剪贴板库…"),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.composer_pin, "创建后立即设为固定项 (Pinned)");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if accent_button(ui, pal, "加密归档").clicked() {
                            if !self.composer_text.trim().is_empty() {
                                match self
                                    .rt
                                    .create_manual_clip(&self.composer_text, self.composer_pin)
                                {
                                    Ok(_) => {
                                        self.composer_text.clear();
                                        self.composer_pin = false;
                                        self.show_composer = false;
                                        self.reload_clips();
                                        self.selected_index = 0;
                                        self.notify("已新建并加密保存条目");
                                    }
                                    Err(err) => self.notify(err),
                                }
                            }
                        }
                        if subtle_button(ui, pal, "取消").clicked() {
                            self.show_composer = false;
                        }
                    });
                });
            });
    }

    fn render_quick_select_banner(&mut self, ui: &mut Ui, pal: Palette) {
        egui::Frame::NONE
            .fill(pal.accent_soft)
            .inner_margin(Margin::symmetric(14, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("● 极速选贴模式")
                            .size(11.5)
                            .strong()
                            .color(pal.accent),
                    );
                    let tip = if self.settings.release_ctrl_to_paste {
                        "继续点 V 切换下一条（⇧V 上一条）· 松开 Ctrl 立即粘贴 · Esc 取消"
                    } else {
                        "继续点 V 切换下一条（⇧V 上一条）· 单击条目或按 Enter 立即粘贴并关闭 · Esc 取消"
                    };
                    ui.label(RichText::new(tip).size(11.0).color(pal.text_secondary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("转为搜索模式")
                                        .size(11.0)
                                        .underline()
                                        .color(pal.text_secondary),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE),
                            )
                            .clicked()
                        {
                            self.exit_quick_select();
                            self.focus_search_next = true;
                        }
                    });
                });
            });
    }

    fn render_history_view(&mut self, ctx: &Context, ui: &mut Ui, pal: Palette) {
        // Search & Category Strip
        egui::Frame::NONE
            .fill(pal.bg_panel)
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let search_id = ui.scope_id().with("history_search_input");
                    let search_resp = ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .id(search_id)
                            .hint_text("模糊搜索文本、代码、来源软件、链接或色值…")
                            .desired_width(275.0),
                    );
                    if self.focus_search_next {
                        search_resp.request_focus();
                        self.focus_search_next = false;
                    }
                    if search_resp.clicked() || search_resp.changed() {
                        self.exit_quick_select();
                    }
                    if search_resp.changed() {
                        self.reload_clips();
                        self.selected_index = 0;
                        self.scroll_to_selected = true;
                    }
                    if !self.search.is_empty() {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("×").size(12.0).color(pal.text_muted),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE),
                            )
                            .clicked()
                        {
                            self.search.clear();
                            self.reload_clips();
                            self.selected_index = 0;
                        }
                    }

                    ui.add_space(8.0);
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for &cat in ALL_CATEGORIES {
                        let active = self.category == cat;
                        if ui
                            .add(
                                egui::Button::new(RichText::new(cat.label()).size(11.5).color(
                                    if active {
                                        Color32::WHITE
                                    } else {
                                        pal.text_secondary
                                    },
                                ))
                                .fill(if active {
                                    pal.accent
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .clicked()
                        {
                            self.category = cat;
                            self.reload_clips();
                            self.selected_index = 0;
                            self.scroll_to_selected = true;
                        }
                    }
                });
            });

        draw_divider(ui, pal.border_subtle);

        // Split Left Virtualized Clip List + Right Rich Inspector
        let avail = ui.available_rect_before_wrap();
        let list_w = 330.0_f32.min(avail.width() * 0.42);
        let now_ms = Utc::now().timestamp_millis();

        let mut row_paste: Option<(Arc<ClipItem>, bool)> = None;
        let mut row_toggle_pin: Option<Arc<ClipItem>> = None;
        let mut row_lock_preview: Option<usize> = None;

        ui.horizontal_top(|ui| {
            // LEFT VIRTUALIZED LIST (O(visible rows) — only ~10 rows laid out even with 3,000 clips!)
            ui.allocate_ui_with_layout(
                Vec2::new(list_w, avail.height()),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    egui::Frame::NONE
                        .fill(pal.bg_shell)
                        .inner_margin(Margin::symmetric(6, 6))
                        .show(ui, |ui| {
                            if self.clips.is_empty() {
                                ui.set_min_size(ui.available_size());
                                ui.vertical_centered(|ui| {
                                    ui.add_space(120.0);
                                    ui.label(
                                        RichText::new("没有匹配的剪贴板记录")
                                            .size(12.0)
                                            .color(pal.text_muted),
                                    );
                                });
                                return;
                            }

                            let row_h = 52.0;
                            let total_rows = self.clips.len();
                            let scroll = ScrollArea::vertical()
                                .id_salt("history_clips_vlist")
                                .auto_shrink([false, false]);

                            let shift_down = ui.input(|i| i.modifiers.shift);
                            let pointer_pos = ui.input(|i| i.pointer.hover_pos());

                            scroll.show_rows(ui, row_h, total_rows, |ui, row_range| {
                                for idx in row_range {
                                    let clip = Arc::clone(&self.clips[idx]);
                                    let is_selected = idx == self.selected_index;
                                    let (rect, resp) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), row_h - 3.0),
                                        Sense::click(),
                                    );

                                    if is_selected && self.scroll_to_selected {
                                        ui.scroll_to_rect(rect, None);
                                        self.scroll_to_selected = false;
                                    }

                                    // Hover-to-preview with 4px jitter threshold + 25ms fast-sweep velocity debounce
                                    // so sweeping cursor from top bar down the list never thrashes the right inspector!
                                    if resp.hovered() {
                                        if let Some(pos) = pointer_pos {
                                            match self.last_pointer_pos {
                                                None => self.last_pointer_pos = Some(pos),
                                                Some(prev) => {
                                                    let dist = pos.distance(prev);
                                                    if dist >= 4.0 {
                                                        self.last_pointer_pos = Some(pos);
                                                        if self.selected_index != idx {
                                                            if dist > 12.0 {
                                                                self.pending_hover_preview =
                                                                    Some((idx, Instant::now()));
                                                            } else {
                                                                self.pending_hover_preview = None;
                                                                self.selected_index = idx;
                                                                self.rt
                                                                    .sync_quick_select_index_from_ui(
                                                                        idx,
                                                                    );
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    // Pin hit rect on top-right corner of row
                                    let pin_rect = Rect::from_min_size(
                                        egui::pos2(rect.right() - 26.0, rect.top() + 5.0),
                                        Vec2::new(20.0, 18.0),
                                    );
                                    let pin_clicked = resp.clicked()
                                        && resp
                                            .interact_pointer_pos()
                                            .map(|p| pin_rect.contains(p))
                                            .unwrap_or(false);

                                    if pin_clicked {
                                        row_toggle_pin = Some(Arc::clone(&clip));
                                    } else if resp.secondary_clicked() {
                                        row_lock_preview = Some(idx);
                                    } else if resp.clicked() {
                                        row_paste = Some((Arc::clone(&clip), shift_down));
                                    }

                                    let fill = if is_selected {
                                        pal.accent_soft
                                    } else if resp.hovered() {
                                        pal.bg_hover
                                    } else {
                                        Color32::TRANSPARENT
                                    };
                                    ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
                                    if is_selected {
                                        ui.painter().rect_stroke(
                                            rect,
                                            CornerRadius::same(7),
                                            Stroke::new(1.0, pal.accent_border),
                                            egui::StrokeKind::Inside,
                                        );
                                    }

                                    // Kind badge (color swatch / image thumb / crisp icon tag)
                                    let badge_x = rect.left() + 8.0;
                                    let badge_y = rect.top() + 9.0;
                                    draw_clip_kind_badge(
                                        ctx,
                                        ui,
                                        pal,
                                        &clip,
                                        egui::pos2(badge_x, badge_y),
                                        &mut self.images,
                                    );

                                    // Right area width reservation (pin + Alt+1..9 badge)
                                    let right_reserve = if idx < 9 { 58.0 } else { 26.0 };
                                    let text_left = badge_x + 28.0;
                                    let text_right = (rect.right() - right_reserve).max(text_left + 40.0);

                                    // Title / preview line (single-line truncated)
                                    let preview_rect = Rect::from_min_max(
                                        egui::pos2(text_left, rect.top() + 6.0),
                                        egui::pos2(text_right, rect.top() + 24.0),
                                    );
                                    let mut p_ui = ui.new_child(
                                        egui::UiBuilder::new().max_rect(preview_rect),
                                    );
                                    p_ui.add(
                                        egui::Label::new(
                                            RichText::new(&clip.preview)
                                                .size(12.0)
                                                .strong()
                                                .color(pal.text_primary),
                                        )
                                        .truncate()
                                        .selectable(false),
                                    );

                                    // Subtitle: source_app · relative_time · code_language
                                    let meta_rect = Rect::from_min_max(
                                        egui::pos2(text_left, rect.top() + 26.0),
                                        egui::pos2(rect.right() - 8.0, rect.bottom() - 4.0),
                                    );
                                    let mut m_ui = ui.new_child(
                                        egui::UiBuilder::new().max_rect(meta_rect),
                                    );
                                    m_ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&clip.source_app)
                                                    .size(10.3)
                                                    .color(pal.text_muted),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        );
                                        ui.label(
                                            RichText::new("·").size(10.3).color(pal.text_muted),
                                        );
                                        ui.label(
                                            RichText::new(format_relative_time(
                                                clip.updated_at,
                                                now_ms,
                                            ))
                                            .size(10.3)
                                            .color(pal.text_muted),
                                        );
                                        if let Some(lang) = &clip.code_language {
                                            egui::Frame::NONE
                                                .fill(pal.bg_elevated)
                                                .corner_radius(CornerRadius::same(3))
                                                .inner_margin(Margin::symmetric(4, 0))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(lang.to_ascii_uppercase())
                                                            .monospace()
                                                            .size(9.2)
                                                            .color(pal.accent),
                                                    );
                                                });
                                        }
                                    });

                                    // Pin star icon
                                    if clip.is_pinned || resp.hovered() {
                                        let pin_c = if clip.is_pinned {
                                            pal.accent
                                        } else {
                                            pal.text_muted
                                        };
                                        ui.painter().text(
                                            pin_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            if clip.is_pinned { "★" } else { "☆" },
                                            FontId::proportional(11.5),
                                            pin_c,
                                        );
                                    }

                                    // Alt+1..9 quick shortcut badge
                                    if idx < 9 {
                                        let kbd_rect = Rect::from_min_size(
                                            egui::pos2(rect.right() - 56.0, rect.top() + 6.0),
                                            Vec2::new(30.0, 15.0),
                                        );
                                        ui.painter().rect_filled(
                                            kbd_rect,
                                            CornerRadius::same(3),
                                            pal.bg_elevated,
                                        );
                                        ui.painter().rect_stroke(
                                            kbd_rect,
                                            CornerRadius::same(3),
                                            Stroke::new(1.0, pal.border_subtle),
                                            egui::StrokeKind::Inside,
                                        );
                                        ui.painter().text(
                                            kbd_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            format!("A+{}", idx + 1),
                                            FontId::monospace(9.0),
                                            pal.text_muted,
                                        );
                                    }

                                    ui.add_space(3.0);
                                }
                            });
                        });
                },
            );

            // Vertical divider
            let div_rect =
                Rect::from_min_size(ui.cursor().min, Vec2::new(1.0, avail.height()));
            ui.painter().rect_filled(div_rect, 0.0, pal.border_subtle);
            ui.advance_cursor_after_rect(div_rect);

            // RIGHT RICH INSPECTOR
            let selected_clip = self.clips.get(self.selected_index).cloned();
            let mut inspector_actions = Vec::new();
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), avail.height()),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    self.inspector.render(
                        ui,
                        pal,
                        selected_clip.as_ref(),
                        &self.rt,
                        &mut self.images,
                        &mut inspector_actions,
                    );
                },
            );
            self.apply_inspector_actions(inspector_actions);
        });

        if let Some((clip, plain)) = row_paste {
            if let Err(err) = self.rt.paste_clip(&clip, plain, None) {
                self.notify(err);
            }
        } else if let Some(clip) = row_toggle_pin {
            match self.rt.toggle_pin_clip(&clip.id) {
                Ok(upd) => {
                    self.reload_clips();
                    self.notify(if upd.is_pinned {
                        "已固定保留（免于自动清理）"
                    } else {
                        "已取消固定"
                    });
                }
                Err(err) => self.notify(err),
            }
        } else if let Some(idx) = row_lock_preview {
            self.exit_quick_select();
            self.selected_index = idx;
        }
    }

    fn apply_inspector_actions(&mut self, actions: Vec<InspectorAction>) {
        for act in actions {
            match act {
                InspectorAction::Paste {
                    clip,
                    plain_text_only,
                    override_text,
                } => {
                    if let Err(err) =
                        self.rt
                            .paste_clip(&clip, plain_text_only, override_text.as_deref())
                    {
                        self.notify(err);
                    }
                }
                InspectorAction::CopyOnly {
                    clip,
                    plain_text_only,
                    override_text,
                } => match self
                    .rt
                    .copy_clip_only(&clip, plain_text_only, override_text.as_deref())
                {
                    Ok(()) => {
                        self.reload_clips();
                        self.notify("已写入系统剪贴板");
                    }
                    Err(err) => self.notify(err),
                },
                InspectorAction::TogglePin(clip) => match self.rt.toggle_pin_clip(&clip.id) {
                    Ok(upd) => {
                        self.reload_clips();
                        self.notify(if upd.is_pinned {
                            "已固定保留（免于自动清理）"
                        } else {
                            "已取消固定"
                        });
                    }
                    Err(err) => self.notify(err),
                },
                InspectorAction::PushToStack(clip) => match self.rt.push_clip_to_stack(&clip) {
                    Ok(st) => {
                        let count = st.items.len();
                        self.stack = st;
                        self.notify(format!("已加入粘贴栈（当前共 {count} 项）"));
                    }
                    Err(err) => self.notify(err),
                },
                InspectorAction::Delete(clip) => match self.rt.delete_clip_item(&clip.id) {
                    Ok(()) => {
                        self.images.evict_clip(&clip.id);
                        self.reload_clips();
                        self.notify("条目及密文已彻底删除");
                    }
                    Err(err) => self.notify(err),
                },
                InspectorAction::UpdateContent { clip, new_text } => {
                    match self.rt.update_clip_content(&clip.id, &new_text) {
                        Ok(_) => {
                            self.reload_clips();
                            self.notify("条目内容已加密更新");
                        }
                        Err(err) => self.notify(err),
                    }
                }
                InspectorAction::Notify(msg) => self.notify(msg),
            }
        }
    }

    fn apply_stack_actions(&mut self, actions: Vec<StackViewAction>) {
        for act in actions {
            match act {
                StackViewAction::ToggleCollect(en) => {
                    if let Ok(st) = self.rt.set_stack_collect_mode(en) {
                        self.stack = st;
                        self.notify(if en {
                            "已开启粘贴栈自动收集模式"
                        } else {
                            "已关闭自动收集模式"
                        });
                    }
                }
                StackViewAction::ChangeOrder(order) => {
                    if let Ok(st) = self.rt.set_stack_order(order) {
                        self.stack = st;
                    }
                }
                StackViewAction::PopAndPaste => {
                    if let Err(err) = self.rt.execute_pop_and_paste_stack(false) {
                        self.notify(err);
                    }
                }
                StackViewAction::MergeAndPaste {
                    separator_mode,
                    clear_after,
                } => {
                    if let Err(err) = self.rt.merge_and_paste_stack(&separator_mode, clear_after) {
                        self.notify(err);
                    }
                }
                StackViewAction::RemoveEntry(id) => {
                    if let Ok(st) = self.rt.remove_stack_entry(&id) {
                        self.stack = st;
                    }
                }
                StackViewAction::ClearStack => {
                    if let Ok(st) = self.rt.clear_stack() {
                        self.stack = st;
                        self.notify("粘贴栈已清空");
                    }
                }
            }
        }
    }

    fn apply_settings_actions(&mut self, actions: Vec<SettingsViewAction>) {
        for act in actions {
            match act {
                SettingsViewAction::UpdateSettings(next) => {
                    match self.rt.update_app_settings(next) {
                        Ok(saved) => {
                            self.settings = saved;
                            self.settings_view.mark_dirty();
                        }
                        Err(err) => self.notify(err),
                    }
                }
                SettingsViewAction::ClearUnpinned => match self.rt.clear_unpinned_clips() {
                    Ok(count) => {
                        self.reload_clips();
                        self.settings_view.mark_dirty();
                        self.notify(format!("已清理 {count} 条未固定历史（固定项已保留）"));
                    }
                    Err(err) => self.notify(err),
                },
                SettingsViewAction::RunE2eeSync {
                    folder_path,
                    passphrase,
                } => {
                    self.rt.spawn_e2ee_sync(folder_path, passphrase);
                }
                SettingsViewAction::Notify(msg) => self.notify(msg),
            }
        }
    }

    fn handle_keyboard_shortcuts(&mut self, ctx: &Context) {
        let text_input_focused = ctx.egui_wants_keyboard_input();
        let in_multiline_edit =
            self.show_composer || self.inspector.is_editing || self.snippets_view.is_editing();

        // Escape: close composer -> clear search -> hide overlay
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.show_composer {
                self.show_composer = false;
                return;
            }
            if self.inspector.is_editing {
                self.inspector.is_editing = false;
                return;
            }
            if self.active_tab == ActiveTab::History && !self.search.is_empty() {
                self.search.clear();
                self.reload_clips();
                self.selected_index = 0;
                return;
            }
            self.rt.cancel_quick_select_session(true);
            return;
        }

        // Ctrl+1..4 switch primary tabs
        let tab_switch = ctx.input(|i| {
            if i.modifiers.ctrl && !i.modifiers.shift && !i.modifiers.alt {
                if i.key_pressed(Key::Num1) {
                    return Some(ActiveTab::History);
                }
                if i.key_pressed(Key::Num2) {
                    return Some(ActiveTab::Stack);
                }
                if i.key_pressed(Key::Num3) {
                    return Some(ActiveTab::Snippets);
                }
                if i.key_pressed(Key::Num4) {
                    return Some(ActiveTab::Settings);
                }
            }
            None
        });
        if let Some(tab) = tab_switch {
            self.active_tab = tab;
            return;
        }

        if self.active_tab != ActiveTab::History || in_multiline_edit {
            return;
        }

        // Alt+1..9 quick paste
        let alt_digit = ctx.input(|i| {
            if i.modifiers.alt && !i.modifiers.ctrl && !i.modifiers.shift {
                let keys = [
                    Key::Num1,
                    Key::Num2,
                    Key::Num3,
                    Key::Num4,
                    Key::Num5,
                    Key::Num6,
                    Key::Num7,
                    Key::Num8,
                    Key::Num9,
                ];
                for (idx, k) in keys.iter().enumerate() {
                    if i.key_pressed(*k) {
                        return Some(idx);
                    }
                }
            }
            None
        });
        if let Some(idx) = alt_digit {
            if let Some(clip) = self.clips.get(idx).cloned() {
                if let Err(err) = self.rt.paste_clip(&clip, false, None) {
                    self.notify(err);
                }
            }
            return;
        }

        // ArrowDown / ArrowUp navigate clip list (even while search box has focus!)
        if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
            if !self.clips.is_empty() {
                self.selected_index = (self.selected_index + 1).min(self.clips.len() - 1);
                self.scroll_to_selected = true;
                self.rt
                    .sync_quick_select_index_from_ui(self.selected_index);
            }
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
            if self.selected_index > 0 {
                self.selected_index -= 1;
                self.scroll_to_selected = true;
                self.rt
                    .sync_quick_select_index_from_ui(self.selected_index);
            }
            return;
        }

        // Enter / Shift+Enter paste highlighted clip
        let enter_press = ctx.input(|i| {
            if i.key_pressed(Key::Enter) {
                Some(i.modifiers.shift)
            } else {
                None
            }
        });
        if let Some(shift) = enter_press {
            if let Some(clip) = self.clips.get(self.selected_index).cloned() {
                if let Err(err) = self.rt.paste_clip(&clip, shift, None) {
                    self.notify(err);
                }
            }
            return;
        }

        // Ctrl+P toggle pin
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::P)) {
            if let Some(clip) = self.clips.get(self.selected_index).cloned() {
                if let Ok(upd) = self.rt.toggle_pin_clip(&clip.id) {
                    self.reload_clips();
                    self.notify(if upd.is_pinned {
                        "已固定保留（免于自动清理）"
                    } else {
                        "已取消固定"
                    });
                }
            }
            return;
        }

        // Ctrl+S push to Paste Stack
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::S)) {
            if let Some(clip) = self.clips.get(self.selected_index).cloned() {
                if let Ok(st) = self.rt.push_clip_to_stack(&clip) {
                    let n = st.items.len();
                    self.stack = st;
                    self.notify(format!("已加入粘贴栈（当前共 {n} 项）"));
                }
            }
            return;
        }

        // Delete removes clip only when search box is not focused
        if !text_input_focused && ctx.input(|i| i.key_pressed(Key::Delete)) {
            if let Some(clip) = self.clips.get(self.selected_index).cloned() {
                if self.rt.delete_clip_item(&clip.id).is_ok() {
                    self.images.evict_clip(&clip.id);
                    self.reload_clips();
                    self.notify("条目及密文已彻底删除");
                }
            }
            return;
        }

        // `/` focuses search input when not already typing
        if !text_input_focused && ctx.input(|i| i.key_pressed(Key::Slash)) {
            self.focus_search_next = true;
        }
    }
}

fn draw_clip_kind_badge(
    ctx: &Context,
    ui: &Ui,
    pal: Palette,
    clip: &ClipItem,
    pos: Pos2,
    images: &mut ImageTextureCache,
) {
    let rect = Rect::from_min_size(pos, Vec2::new(22.0, 22.0));
    match clip.kind {
        ClipKind::Color => {
            let c = clip
                .color_info
                .as_ref()
                .map(|ci| Color32::from_rgb(ci.r, ci.g, ci.b))
                .unwrap_or(pal.accent);
            ui.painter().rect_filled(rect, CornerRadius::same(5), c);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(5),
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 55)),
                egui::StrokeKind::Inside,
            );
        }
        ClipKind::Image => {
            if let Some(url) = clip.thumbnail_data_url.as_deref() {
                if let Some(tex) = images.get_or_load_thumbnail(ctx, &clip.id, url) {
                    ui.painter().image(
                        tex.id(),
                        rect,
                        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(4),
                        Stroke::new(1.0, pal.border_subtle),
                        egui::StrokeKind::Inside,
                    );
                    return;
                }
            }
            draw_glyph_badge(ui, rect, pal.bg_elevated, "IMG", pal.success);
        }
        ClipKind::Code => draw_glyph_badge(ui, rect, pal.bg_elevated, "</>", pal.accent),
        ClipKind::Link => draw_glyph_badge(ui, rect, pal.bg_elevated, "URL", pal.link_blue),
        ClipKind::Files => draw_glyph_badge(ui, rect, pal.bg_elevated, "DIR", pal.files_amber),
        ClipKind::Text => draw_glyph_badge(ui, rect, pal.bg_elevated, "TXT", pal.text_secondary),
    }
}

fn draw_glyph_badge(ui: &Ui, rect: Rect, bg: Color32, glyph: &str, fg: Color32) {
    ui.painter().rect_filled(rect, CornerRadius::same(5), bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        FontId::monospace(8.5),
        fg,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::AppDatabase;
    use crate::runtime::{AppRuntime, AppState};
    use uuid::Uuid;

    fn run_frame(
        ctx: &Context,
        app: &mut CliponUiApp,
        events: Vec<egui::Event>,
    ) -> UiFrameSignals {
        let mut ri = egui::RawInput::default();
        ri.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 580.0)));
        ri.events = events;
        let mut sig = None;
        let mut out = ctx.run_ui(ri, |ui| {
            sig = Some(app.render_ui(ctx, ui));
        });
        out.textures_delta.clear();
        sig.unwrap()
    }

    fn click_at(ctx: &Context, app: &mut CliponUiApp, x: f32, y: f32) -> bool {
        let s1 = run_frame(
            ctx,
            app,
            vec![
                egui::Event::PointerMoved(Pos2::new(x, y)),
                egui::Event::PointerButton {
                    pos: Pos2::new(x, y),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let s2 = run_frame(
            ctx,
            app,
            vec![
                egui::Event::PointerMoved(Pos2::new(x, y)),
                egui::Event::PointerButton {
                    pos: Pos2::new(x, y),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        s1.start_window_drag || s2.start_window_drag
    }

    #[test]
    fn top_bar_buttons_clickable_and_empty_bar_drags_cleanly() {
        let dir = std::env::temp_dir().join(format!("clipon_topbar_reg_{}", Uuid::new_v4()));
        let db = Arc::new(AppDatabase::open(&dir).expect("open db"));
        let state = Arc::new(AppState::new(db));
        let rt = AppRuntime::new(state, None);
        let ctx = Context::default();
        theme::install_native_fonts(&ctx);
        let mut app = CliponUiApp::new(rt);

        // Initial layout frame so egui records exact widget hitboxes
        run_frame(&ctx, &mut app, vec![]);

        let [r_hist, r_stack, r_snip, r_sett] = app.last_tab_rects;
        let r_mon = app.last_mon_btn_rect;
        let r_theme = app.last_theme_btn_rect;
        assert!(r_hist.width() > 20.0 && r_stack.width() > 20.0);
        assert!(r_snip.width() > 20.0 && r_sett.width() > 20.0);
        assert!(r_mon.width() > 20.0 && r_theme.width() > 16.0);

        // 1. Clicking all 4 Tabs must switch tabs and NEVER fire accidental drag
        let c_stack = r_stack.center();
        assert!(!click_at(&ctx, &mut app, c_stack.x, c_stack.y));
        assert_eq!(app.active_tab, ActiveTab::Stack, "Stack tab must respond to click");

        let c_snip = r_snip.center();
        assert!(!click_at(&ctx, &mut app, c_snip.x, c_snip.y));
        assert_eq!(app.active_tab, ActiveTab::Snippets, "Snippets tab must respond to click");

        let c_sett = r_sett.center();
        assert!(!click_at(&ctx, &mut app, c_sett.x, c_sett.y));
        assert_eq!(app.active_tab, ActiveTab::Settings, "Settings tab must respond to click");

        let c_hist = r_hist.center();
        assert!(!click_at(&ctx, &mut app, c_hist.x, c_hist.y));
        assert_eq!(app.active_tab, ActiveTab::History, "History tab must respond to click");

        // 2. Monitoring toggle pill & theme toggle button must click cleanly
        let was_mon = app.settings.monitoring_enabled;
        let c_mon = r_mon.center();
        assert!(!click_at(&ctx, &mut app, c_mon.x, c_mon.y));
        assert_ne!(app.settings.monitoring_enabled, was_mon, "Monitoring toggle must respond to click");

        let was_dark = app.is_dark_theme();
        let c_theme = r_theme.center();
        assert!(!click_at(&ctx, &mut app, c_theme.x, c_theme.y));
        assert_ne!(app.is_dark_theme(), was_dark, "Theme toggle must respond to click");

        // 3. Stationary click on empty top-bar space (between Settings tab and right controls) must NOT start drag
        let empty_x = r_sett.right() + 60.0;
        let empty_y = r_sett.center().y;
        assert!(
            !click_at(&ctx, &mut app, empty_x, empty_y),
            "Stationary click on empty bar must not trigger drag"
        );

        // 4. Real drag (>10px) on empty top-bar space MUST trigger start_window_drag
        let _ = run_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(Pos2::new(empty_x, empty_y)),
                egui::Event::PointerButton {
                    pos: Pos2::new(empty_x, empty_y),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let drag_sig = run_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(Pos2::new(empty_x + 25.0, empty_y + 8.0))],
        );
        assert!(drag_sig.start_window_drag, "Dragging empty top-bar space must initiate drag");

        // 5. Regression check: Snippets & Settings tabs must NEVER block click-outside blur auto-hide
        let c_snip = app.last_tab_rects[2].center();
        click_at(&ctx, &mut app, c_snip.x, c_snip.y);
        assert_eq!(app.active_tab, ActiveTab::Snippets);
        assert!(
            !crate::runtime::prevent_blur_auto_hide(),
            "Snippets tab must allow auto-hide when clicking outside"
        );

        let c_sett = app.last_tab_rects[3].center();
        click_at(&ctx, &mut app, c_sett.x, c_sett.y);
        assert_eq!(app.active_tab, ActiveTab::Settings);
        assert!(
            !crate::runtime::prevent_blur_auto_hide(),
            "Settings/Rules tab must allow auto-hide when clicking outside"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
