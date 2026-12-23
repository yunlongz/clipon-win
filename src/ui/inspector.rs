use crate::formatters::{
    compute_contrast_ratios, format_bytes, format_relative_time, tokenize_code_line,
    transform_text_content, CodeTokenKind, TextTransformAction,
};
use crate::models::{ClipItem, ClipKind};
use crate::platform_win::open_url_in_browser;
use crate::runtime::AppRuntime;
use crate::ui::image_cache::ImageTextureCache;
use crate::ui::theme::{accent_button, danger_button, ghost_button, subtle_button, Palette};
use chrono::Utc;
use egui::{
    text::LayoutJob, Color32, CornerRadius, FontId, Margin, Rect, RichText, ScrollArea, Sense,
    Stroke, TextFormat, Ui, Vec2,
};
use std::sync::Arc;
use std::time::Instant;

const MAX_SYNTAX_HIGHLIGHT_LINES: usize = 350;

pub enum InspectorAction {
    Paste {
        clip: Arc<ClipItem>,
        plain_text_only: bool,
        override_text: Option<String>,
    },
    CopyOnly {
        clip: Arc<ClipItem>,
        plain_text_only: bool,
        override_text: Option<String>,
    },
    TogglePin(Arc<ClipItem>),
    PushToStack(Arc<ClipItem>),
    Delete(Arc<ClipItem>),
    UpdateContent {
        clip: Arc<ClipItem>,
        new_text: String,
    },
    Notify(String),
}

struct CachedCodeHighlight {
    clip_id: String,
    updated_at: i64,
    expanded: bool,
    total_lines: usize,
    job: LayoutJob,
}

#[derive(Default)]
pub struct ClipInspectorState {
    last_clip_id: Option<String>,
    last_updated_at: i64,
    pub is_editing: bool,
    draft_text: String,
    expand_all_code: bool,
    copied_badge: Option<(String, Instant)>,
    code_cache: Option<CachedCodeHighlight>,
}

impl ClipInspectorState {
    fn sync_clip(&mut self, clip: Option<&ClipItem>) {
        let cur_id = clip.map(|c| c.id.as_str());
        let cur_upd = clip.map(|c| c.updated_at).unwrap_or(0);
        if self.last_clip_id.as_deref() != cur_id || self.last_updated_at != cur_upd {
            self.last_clip_id = cur_id.map(str::to_string);
            self.last_updated_at = cur_upd;
            self.is_editing = false;
            self.expand_all_code = false;
            self.draft_text = clip.map(|c| c.content.clone()).unwrap_or_default();
        }
    }

    pub fn render(
        &mut self,
        ui: &mut Ui,
        pal: Palette,
        clip: Option<&Arc<ClipItem>>,
        rt: &AppRuntime,
        images: &mut ImageTextureCache,
        actions: &mut Vec<InspectorAction>,
    ) {
        self.sync_clip(clip.map(|c| c.as_ref()));

        if let Some((_, since)) = &self.copied_badge {
            if since.elapsed().as_millis() > 1400 {
                self.copied_badge = None;
            }
        }

        let Some(clip_arc) = clip else {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(120.0);
                    ui.label(
                        RichText::new("未选择剪贴板条目")
                            .size(14.0)
                            .strong()
                            .color(pal.text_secondary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("在任何软件中按 Ctrl+C 复制内容，这里会自动加密归档")
                            .size(11.5)
                            .color(pal.text_muted),
                    );
                });
            });
            return;
        };

        let clip_ref: &ClipItem = clip_arc.as_ref();

        // 1. Top Action Toolbar
        egui::Frame::NONE
            .fill(pal.bg_panel)
            .inner_margin(Margin::symmetric(14, 9))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if accent_button(ui, pal, "粘贴  ↵")
                        .on_hover_text("切回原窗口并粘贴 (Enter)")
                        .clicked()
                    {
                        actions.push(InspectorAction::Paste {
                            clip: Arc::clone(clip_arc),
                            plain_text_only: false,
                            override_text: None,
                        });
                    }

                    if clip_ref.kind != ClipKind::Image {
                        if subtle_button(ui, pal, "纯文本 ⇧↵")
                            .on_hover_text("剥离富文本样式纯文本粘贴 (Shift+Enter)")
                            .clicked()
                        {
                            actions.push(InspectorAction::Paste {
                                clip: Arc::clone(clip_arc),
                                plain_text_only: true,
                                override_text: None,
                            });
                        }
                    }

                    if ghost_button(ui, pal, "仅复制", false)
                        .on_hover_text("仅写入系统剪贴板（不隐藏面板）")
                        .clicked()
                    {
                        actions.push(InspectorAction::CopyOnly {
                            clip: Arc::clone(clip_arc),
                            plain_text_only: false,
                            override_text: None,
                        });
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if danger_button(ui, pal, "删除")
                            .on_hover_text("删除条目及加密磁盘文件 (Delete)")
                            .clicked()
                        {
                            actions.push(InspectorAction::Delete(Arc::clone(clip_arc)));
                        }

                        if clip_ref.kind != ClipKind::Image && clip_ref.kind != ClipKind::Files {
                            if ghost_button(ui, pal, "编辑", self.is_editing)
                                .on_hover_text("编辑文本内容")
                                .clicked()
                            {
                                self.is_editing = !self.is_editing;
                                if self.is_editing {
                                    self.draft_text = clip_ref.content.clone();
                                }
                            }
                        }

                        let pin_lbl = if clip_ref.is_pinned {
                            "★ 已固定"
                        } else {
                            "☆ 固定"
                        };
                        if ghost_button(ui, pal, pin_lbl, clip_ref.is_pinned)
                            .on_hover_text("固定/取消固定 (Ctrl+P)")
                            .clicked()
                        {
                            actions.push(InspectorAction::TogglePin(Arc::clone(clip_arc)));
                        }

                        if ghost_button(ui, pal, "+ 入栈", false)
                            .on_hover_text("加入粘贴栈队列 (Ctrl+S)")
                            .clicked()
                        {
                            actions.push(InspectorAction::PushToStack(Arc::clone(clip_arc)));
                        }
                    });
                });
            });

        draw_divider(ui, pal.border_subtle);

        // 2. Bottom Metadata Strip (reserve comfortable breathing room above footer)
        let avail_h = (ui.available_height() - 36.0).max(80.0);

        // 3. Main Content Scroll Area
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), avail_h),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                if self.is_editing {
                    egui::Frame::NONE
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            let editor_h = (ui.available_height() - 36.0).max(120.0);
                            ScrollArea::vertical()
                                .id_salt("clip_edit_scroll")
                                .max_height(editor_h)
                                .show(ui, |ui| {
                                    ui.add_sized(
                                        Vec2::new(ui.available_width(), editor_h),
                                        egui::TextEdit::multiline(&mut self.draft_text)
                                            .font(egui::TextStyle::Monospace)
                                            .desired_width(f32::INFINITY),
                                    );
                                });
                            ui.add_space(8.0);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if accent_button(ui, pal, "加密保存").clicked() {
                                        if !self.draft_text.trim().is_empty() {
                                            actions.push(InspectorAction::UpdateContent {
                                                clip: Arc::clone(clip_arc),
                                                new_text: self.draft_text.clone(),
                                            });
                                            self.is_editing = false;
                                        }
                                    }
                                    if subtle_button(ui, pal, "取消").clicked() {
                                        self.is_editing = false;
                                        self.draft_text = clip_ref.content.clone();
                                    }
                                },
                            );
                        });
                } else {
                    ScrollArea::vertical()
                        .id_salt("clip_inspector_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Frame::NONE
                                .inner_margin(Margin::same(14))
                                .show(ui, |ui| {
                                    match clip_ref.kind {
                                        ClipKind::Color => {
                                            self.render_color_inspector(ui, pal, clip_arc, actions);
                                        }
                                        ClipKind::Image => {
                                            self.render_image_inspector(
                                                ui, pal, clip_ref, rt, images,
                                            );
                                        }
                                        ClipKind::Files => {
                                            self.render_files_inspector(ui, pal, clip_ref);
                                        }
                                        ClipKind::Link => {
                                            self.render_link_inspector(ui, pal, clip_ref, actions);
                                        }
                                        ClipKind::Code => {
                                            self.render_code_inspector(ui, pal, clip_arc, actions);
                                        }
                                        ClipKind::Text => {
                                            self.render_text_inspector(ui, pal, clip_arc, actions);
                                        }
                                    }
                                });
                        });
                }
            },
        );

        draw_divider(ui, pal.border_subtle);

        // 4. Bottom Metadata Footer
        let line_count = if clip_ref.content.is_empty() {
            0
        } else {
            clip_ref.content.bytes().filter(|&b| b == b'\n').count() + 1
        };
        let now_ms = Utc::now().timestamp_millis();

        egui::Frame::NONE
            .fill(pal.bg_shell)
            .inner_margin(Margin::symmetric(14, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("来源: {}", clip_ref.source_app))
                            .size(11.0)
                            .color(pal.text_secondary),
                    );
                    if clip_ref.kind != ClipKind::Image && clip_ref.kind != ClipKind::Files {
                        ui.label(
                            RichText::new(format!(
                                "·  {} 字符 · {} 行",
                                clip_ref.char_count, line_count
                            ))
                            .size(11.0)
                            .color(pal.text_muted),
                        );
                    }
                    if clip_ref.copy_count > 1 {
                        ui.label(
                            RichText::new(format!("·  重复复制 ×{}", clip_ref.copy_count))
                                .size(11.0)
                                .color(pal.accent),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format_relative_time(clip_ref.updated_at, now_ms))
                                .size(11.0)
                                .color(pal.text_muted),
                        );
                    });
                });
            });
    }

    fn render_color_inspector(
        &mut self,
        ui: &mut Ui,
        pal: Palette,
        clip_arc: &Arc<ClipItem>,
        actions: &mut Vec<InspectorAction>,
    ) {
        let Some(color) = &clip_arc.color_info else {
            self.render_text_inspector(ui, pal, clip_arc, actions);
            return;
        };
        let swatch_c = Color32::from_rgb(color.r, color.g, color.b);

        // Large rounded color preview swatch
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 116.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(10), swatch_c);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, pal.border_strong),
            egui::StrokeKind::Inside,
        );
        let badge_rect = Rect::from_min_size(
            egui::pos2(rect.left() + 12.0, rect.bottom() - 32.0),
            Vec2::new(82.0, 22.0),
        );
        ui.painter().rect_filled(
            badge_rect,
            CornerRadius::same(5),
            Color32::from_rgba_unmultiplied(0, 0, 0, 175),
        );
        ui.painter().text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            &color.hex,
            FontId::monospace(11.5),
            Color32::WHITE,
        );

        ui.add_space(10.0);

        for (label, value) in [
            ("HEX", color.hex.as_str()),
            ("RGB", color.rgb.as_str()),
            ("HSL", color.hsl.as_str()),
        ] {
            egui::Frame::NONE
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0, pal.border_subtle))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(label)
                                .size(11.0)
                                .strong()
                                .color(pal.text_muted),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(value)
                                .monospace()
                                .size(12.0)
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("直接粘贴").size(11.0).color(pal.accent),
                                    )
                                    .fill(pal.accent_soft)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(5)),
                                )
                                .clicked()
                            {
                                actions.push(InspectorAction::Paste {
                                    clip: Arc::clone(clip_arc),
                                    plain_text_only: true,
                                    override_text: Some(value.to_string()),
                                });
                            }
                            let is_copied = self
                                .copied_badge
                                .as_ref()
                                .map(|(l, _)| l == label)
                                .unwrap_or(false);
                            if subtle_button(ui, pal, if is_copied { "已复制" } else { "复制" })
                                .clicked()
                            {
                                self.copied_badge = Some((label.to_string(), Instant::now()));
                                actions.push(InspectorAction::CopyOnly {
                                    clip: Arc::clone(clip_arc),
                                    plain_text_only: true,
                                    override_text: Some(value.to_string()),
                                });
                            }
                        });
                    });
                });
            ui.add_space(4.0);
        }

        ui.add_space(6.0);
        let (on_dark, on_white) = compute_contrast_ratios(color.r, color.g, color.b);
        ui.columns(2, |cols| {
            egui::Frame::NONE
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0, pal.border_subtle))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(&mut cols[0], |ui| {
                    ui.label(
                        RichText::new("深色背景对比度 (#111317)")
                            .size(10.5)
                            .color(pal.text_muted),
                    );
                    ui.label(
                        RichText::new(&on_dark)
                            .monospace()
                            .strong()
                            .size(13.0)
                            .color(pal.text_primary),
                    );
                });

            egui::Frame::NONE
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0, pal.border_subtle))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(&mut cols[1], |ui| {
                    ui.label(
                        RichText::new("纯白背景对比度 (#FFFFFF)")
                            .size(10.5)
                            .color(pal.text_muted),
                    );
                    ui.label(
                        RichText::new(&on_white)
                            .monospace()
                            .strong()
                            .size(13.0)
                            .color(pal.text_primary),
                    );
                });
        });
    }

    fn render_image_inspector(
        &self,
        ui: &mut Ui,
        pal: Palette,
        clip: &ClipItem,
        rt: &AppRuntime,
        images: &mut ImageTextureCache,
    ) {
        // Non-blocking: shows cached high-res preview immediately if ready, else shows thumbnail at 0ms
        // while background worker decrypts & downscales (<= 1024x768) without stalling the UI thread!
        let tex = images
            .get_or_request_full_image(rt, &clip.id)
            .or_else(|| {
                clip.thumbnail_data_url
                    .as_deref()
                    .and_then(|url| images.get_or_load_thumbnail(ui.ctx(), &clip.id, url))
            });

        let box_w = ui.available_width();
        let box_h = 310.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(box_w, box_h), Sense::hover());

        // Crisp subtle checkerboard background
        ui.painter()
            .rect_filled(rect, CornerRadius::same(10), pal.bg_elevated);
        let tile = 16.0;
        let check_color = if pal.dark {
            Color32::from_rgba_unmultiplied(255, 255, 255, 10)
        } else {
            Color32::from_rgba_unmultiplied(0, 0, 0, 12)
        };
        let mut y = rect.top();
        let mut row = 0;
        while y < rect.bottom() {
            let mut x = rect.left();
            let mut col = row % 2;
            while x < rect.right() {
                if col % 2 == 0 {
                    let tile_rect = Rect::from_min_max(
                        egui::pos2(x, y),
                        egui::pos2((x + tile).min(rect.right()), (y + tile).min(rect.bottom())),
                    );
                    ui.painter().rect_filled(tile_rect, 0.0, check_color);
                }
                x += tile;
                col += 1;
            }
            y += tile;
            row += 1;
        }
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, pal.border_subtle),
            egui::StrokeKind::Inside,
        );

        if let Some(handle) = tex {
            let img_size = handle.size_vec2();
            let max_w = (rect.width() - 20.0).max(16.0);
            let max_h = (rect.height() - 20.0).max(16.0);
            let scale = (max_w / img_size.x).min(max_h / img_size.y).min(1.0);
            let draw_size = img_size * scale;
            let img_rect = Rect::from_center_size(rect.center(), draw_size);
            ui.painter().image(
                handle.id(),
                img_rect,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "未找到图片数据",
                FontId::proportional(12.0),
                pal.text_muted,
            );
        }

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if let (Some(w), Some(h)) = (clip.image_width, clip.image_height) {
                ui.label(
                    RichText::new(format!("分辨率:  {w} × {h} px"))
                        .monospace()
                        .size(11.5)
                        .color(pal.text_secondary),
                );
            }
            if let Some(sz) = clip.image_size_bytes {
                ui.add_space(14.0);
                ui.label(
                    RichText::new(format!("加密前 PNG 体积:  {}", format_bytes(sz)))
                        .monospace()
                        .size(11.5)
                        .color(pal.text_secondary),
                );
            }
        });
    }

    fn render_files_inspector(&self, ui: &mut Ui, pal: Palette, clip: &ClipItem) {
        let Some(files) = &clip.files else {
            return;
        };
        ui.label(
            RichText::new(format!(
                "共 {} 个文件/文件夹（按 Enter 粘贴文件本身，按 Shift+Enter 粘贴路径文本）",
                files.len()
            ))
            .size(11.5)
            .color(pal.text_secondary),
        );
        ui.add_space(8.0);
        for f in files {
            egui::Frame::NONE
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0, pal.border_subtle))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let tag = if f.is_dir { "[DIR]" } else { "[FILE]" };
                        let tag_c = if f.is_dir {
                            pal.accent
                        } else {
                            pal.text_secondary
                        };
                        ui.label(RichText::new(tag).monospace().size(10.5).strong().color(tag_c));
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(&f.name)
                                    .size(12.0)
                                    .strong()
                                    .color(pal.text_primary),
                            );
                            ui.label(
                                RichText::new(&f.path)
                                    .monospace()
                                    .size(10.5)
                                    .color(pal.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (status_lbl, st_fg, st_bg) = if f.exists {
                                (
                                    if f.is_dir { "文件夹" } else { "存在" },
                                    pal.success,
                                    pal.success_soft,
                                )
                            } else {
                                ("已移除", pal.danger, pal.danger_soft)
                            };
                            egui::Frame::NONE
                                .fill(st_bg)
                                .corner_radius(CornerRadius::same(4))
                                .inner_margin(Margin::symmetric(6, 2))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(status_lbl).size(10.0).color(st_fg));
                                });
                            if !f.is_dir {
                                ui.label(
                                    RichText::new(format_bytes(f.size_bytes))
                                        .monospace()
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                );
                            }
                        });
                    });
                });
            ui.add_space(5.0);
        }
    }

    fn render_link_inspector(
        &self,
        ui: &mut Ui,
        pal: Palette,
        clip: &ClipItem,
        actions: &mut Vec<InspectorAction>,
    ) {
        egui::Frame::NONE
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0, pal.border_subtle))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(clip.url_domain.as_deref().unwrap_or("Web Link"))
                            .size(12.5)
                            .strong()
                            .color(pal.accent),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if subtle_button(ui, pal, "↗ 在浏览器中打开").clicked() {
                            if let Err(err) = open_url_in_browser(&clip.content) {
                                actions.push(InspectorAction::Notify(err));
                            }
                        }
                    });
                });
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(&clip.content)
                            .monospace()
                            .size(12.0)
                            .color(pal.text_primary),
                    )
                    .wrap()
                    .selectable(true),
                );
            });
    }

    fn render_code_inspector(
        &mut self,
        ui: &mut Ui,
        pal: Palette,
        clip_arc: &Arc<ClipItem>,
        actions: &mut Vec<InspectorAction>,
    ) {
        let clip = clip_arc.as_ref();
        ui.horizontal(|ui| {
            let lang = clip
                .code_language
                .as_deref()
                .unwrap_or("code")
                .to_ascii_uppercase();
            egui::Frame::NONE
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0, pal.border_subtle))
                .corner_radius(CornerRadius::same(5))
                .inner_margin(Margin::symmetric(7, 2))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("</> {lang}"))
                            .monospace()
                            .size(10.5)
                            .strong()
                            .color(pal.accent),
                    );
                });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if subtle_button(ui, pal, "清理空行").clicked() {
                    run_transform(clip_arc, TextTransformAction::TrimLines, actions);
                }
                if clip.code_language.as_deref() == Some("json") {
                    if subtle_button(ui, pal, "压缩 JSON").clicked() {
                        run_transform(clip_arc, TextTransformAction::MinifyJson, actions);
                    }
                    if subtle_button(ui, pal, "美化 JSON").clicked() {
                        run_transform(clip_arc, TextTransformAction::PrettyJson, actions);
                    }
                }
            });
        });

        ui.add_space(8.0);

        // Rebuild cached syntax-highlighted LayoutJob ONLY when clip/update/expand changes (0 us/frame on steady hover!)
        let need_rebuild = match &self.code_cache {
            Some(c) => {
                c.clip_id != clip.id
                    || c.updated_at != clip.updated_at
                    || c.expanded != self.expand_all_code
            }
            None => true,
        };
        if need_rebuild {
            let (job, total_lines) = build_code_layout_job(&clip.content, self.expand_all_code);
            self.code_cache = Some(CachedCodeHighlight {
                clip_id: clip.id.clone(),
                updated_at: clip.updated_at,
                expanded: self.expand_all_code,
                total_lines,
                job,
            });
        }

        let total_lines = self.code_cache.as_ref().map(|c| c.total_lines).unwrap_or(0);

        egui::Frame::NONE
            .fill(pal.bg_code)
            .stroke(Stroke::new(1.0, pal.border_subtle))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                if let Some(cached) = &self.code_cache {
                    ui.add(egui::Label::new(cached.job.clone()).selectable(true));
                }
                if !self.expand_all_code && total_lines > MAX_SYNTAX_HIGHLIGHT_LINES {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "已快速渲染前 {MAX_SYNTAX_HIGHLIGHT_LINES} 行（共 {total_lines} 行，粘贴时完整保留）"
                            ))
                            .size(11.0)
                            .color(Color32::from_rgb(154, 162, 177)),
                        );
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("展开全部 {total_lines} 行"))
                                        .size(11.0)
                                        .color(pal.accent),
                                )
                                .fill(pal.accent_soft)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(5)),
                            )
                            .clicked()
                        {
                            self.expand_all_code = true;
                        }
                    });
                }
            });
    }

    fn render_text_inspector(
        &self,
        ui: &mut Ui,
        pal: Palette,
        clip_arc: &Arc<ClipItem>,
        actions: &mut Vec<InspectorAction>,
    ) {
        let clip = clip_arc.as_ref();
        ui.horizontal(|ui| {
            if clip.html_content.is_some() {
                egui::Frame::NONE
                    .fill(pal.accent_soft)
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(Margin::symmetric(7, 2))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("含富文本 HTML 样式")
                                .size(10.5)
                                .strong()
                                .color(pal.accent),
                        );
                    });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if subtle_button(ui, pal, "小写").clicked() {
                    run_transform(clip_arc, TextTransformAction::Lower, actions);
                }
                if subtle_button(ui, pal, "大写").clicked() {
                    run_transform(clip_arc, TextTransformAction::Upper, actions);
                }
                if subtle_button(ui, pal, "去空行与首尾空格").clicked() {
                    run_transform(clip_arc, TextTransformAction::TrimLines, actions);
                }
            });
        });

        ui.add_space(8.0);
        egui::Frame::NONE
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0, pal.border_subtle))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(&clip.content)
                            .size(12.5)
                            .color(pal.text_primary),
                    )
                    .wrap()
                    .selectable(true),
                );
            });
    }
}

fn run_transform(
    clip_arc: &Arc<ClipItem>,
    action: TextTransformAction,
    actions: &mut Vec<InspectorAction>,
) {
    match transform_text_content(&clip_arc.content, action) {
        Ok(next) => {
            actions.push(InspectorAction::UpdateContent {
                clip: Arc::clone(clip_arc),
                new_text: next,
            });
            actions.push(InspectorAction::Notify(
                "已完成文本格式转换并加密保存".to_string(),
            ));
        }
        Err(err) => {
            actions.push(InspectorAction::Notify(format!("转换失败：{err}")));
        }
    }
}

fn build_code_layout_job(code: &str, expand_all: bool) -> (LayoutJob, usize) {
    let mut job = LayoutJob::default();
    let font = FontId::monospace(11.8);
    let line_num_font = FontId::monospace(10.8);

    let c_num = Color32::from_rgb(78, 86, 102);
    let c_plain = Color32::from_rgb(230, 225, 216);
    let c_kw = Color32::from_rgb(224, 112, 54);
    let c_str = Color32::from_rgb(138, 184, 122);
    let c_digit = Color32::from_rgb(217, 164, 91);
    let c_prop = Color32::from_rgb(121, 168, 216);
    let c_comment = Color32::from_rgb(104, 112, 128);

    let mut total = 0usize;
    for (idx, line) in code.lines().enumerate() {
        total += 1;
        if !expand_all && idx >= MAX_SYNTAX_HIGHLIGHT_LINES {
            continue;
        }
        if idx > 0 {
            job.append("\n", 0.0, TextFormat::simple(font.clone(), c_plain));
        }
        job.append(
            &format!("{:>3}  ", idx + 1),
            0.0,
            TextFormat::simple(line_num_font.clone(), c_num),
        );
        for tok in tokenize_code_line(line) {
            let color = match tok.kind {
                CodeTokenKind::Keyword => c_kw,
                CodeTokenKind::String => c_str,
                CodeTokenKind::Number => c_digit,
                CodeTokenKind::Property => c_prop,
                CodeTokenKind::Comment => c_comment,
                CodeTokenKind::Plain => c_plain,
            };
            let mut fmt = TextFormat::simple(font.clone(), color);
            if tok.kind == CodeTokenKind::Comment {
                fmt.italics = true;
            }
            job.append(tok.text, 0.0, fmt);
        }
    }
    (job, total)
}

pub fn draw_divider(ui: &mut Ui, color: Color32) {
    let rect = ui.available_rect_before_wrap();
    let line_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 1.0));
    ui.painter().rect_filled(line_rect, 0.0, color);
    ui.advance_cursor_after_rect(line_rect);
}
