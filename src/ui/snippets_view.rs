use crate::db::AppDatabase;
use crate::formatters::preview_snippet_variables;
use crate::models::SnippetItem;
use crate::ui::inspector::draw_divider;
use crate::ui::theme::{accent_button, danger_button, subtle_button, Palette};
use chrono::Utc;
use egui::{Color32, CornerRadius, Margin, RichText, ScrollArea, Sense, Stroke, Ui, Vec2};

pub enum SnippetViewAction {
    PasteSnippet(String),
    Notify(String),
}

const PLACEHOLDERS: &[(&str, &str)] = &[
    ("{{date}}", "当前日期"),
    ("{{time}}", "当前时间"),
    ("{{datetime}}", "完整日期时间"),
    ("{{clipboard}}", "引用剪贴板当前文本"),
    ("{{uuid}}", "随机 UUID"),
];

pub struct SnippetsViewState {
    snippets: Vec<SnippetItem>,
    search: String,
    selected_id: Option<String>,
    editing: Option<SnippetItem>,
    dirty: bool,
    cached_preview: Option<(String, i64, i64, String)>,
}

impl Default for SnippetsViewState {
    fn default() -> Self {
        Self {
            snippets: Vec::new(),
            search: String::new(),
            selected_id: None,
            editing: None,
            dirty: true,
            cached_preview: None,
        }
    }
}

impl SnippetsViewState {
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    fn reload(&mut self, db: &AppDatabase) {
        let q = self.search.trim();
        let list = db
            .list_snippets(if q.is_empty() { None } else { Some(q) })
            .unwrap_or_default();
        let keep = self
            .selected_id
            .as_ref()
            .filter(|id| list.iter().any(|s| &s.id == *id))
            .cloned();
        self.selected_id = keep.or_else(|| list.first().map(|s| s.id.clone()));
        self.snippets = list;
        self.dirty = false;
    }

    pub fn render(
        &mut self,
        ui: &mut Ui,
        pal: Palette,
        db: &AppDatabase,
        actions: &mut Vec<SnippetViewAction>,
    ) {
        if self.dirty {
            self.reload(db);
        }

        let total_rect = ui.available_rect_before_wrap();
        let left_w = 305.0_f32.min(total_rect.width() * 0.4);

        ui.horizontal_top(|ui| {
            // LEFT COLUMN: Search + Snippets List
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, total_rect.height()),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    egui::Frame::NONE
                        .fill(pal.bg_shell)
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut self.search)
                                        .hint_text("搜索片段标题、/别名或正文…")
                                        .desired_width(left_w - 86.0),
                                );
                                if resp.changed() {
                                    self.reload(db);
                                }
                                if accent_button(ui, pal, "+ 新建").clicked() {
                                    let now = Utc::now().timestamp_millis();
                                    self.editing = Some(SnippetItem {
                                        id: String::new(),
                                        title: String::new(),
                                        category: "常用回复".to_string(),
                                        alias: "/".to_string(),
                                        content: String::new(),
                                        use_count: 0,
                                        created_at: now,
                                        updated_at: now,
                                    });
                                }
                            });
                        });

                    draw_divider(ui, pal.border_subtle);

                    ScrollArea::vertical()
                        .id_salt("snippets_list_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Frame::NONE
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    if self.snippets.is_empty() {
                                        ui.add_space(40.0);
                                        ui.vertical_centered(|ui| {
                                            ui.label(
                                                RichText::new("暂无匹配片段，点击右上角「+ 新建」")
                                                    .size(11.5)
                                                    .color(pal.text_muted),
                                            );
                                        });
                                        return;
                                    }

                                    let mut clicked_id: Option<String> = None;
                                    let mut dbl_clicked_id: Option<String> = None;

                                    for snip in &self.snippets {
                                        let active = self.editing.is_none()
                                            && self.selected_id.as_deref() == Some(snip.id.as_str());
                                        let (row_rect, resp) = ui.allocate_exact_size(
                                            Vec2::new(ui.available_width(), 52.0),
                                            Sense::click(),
                                        );
                                        let fill = if active {
                                            pal.accent_soft
                                        } else if resp.hovered() {
                                            pal.bg_hover
                                        } else {
                                            Color32::TRANSPARENT
                                        };
                                        let stroke = if active {
                                            Stroke::new(1.0, pal.accent_border)
                                        } else {
                                            Stroke::NONE
                                        };
                                        ui.painter().rect_filled(
                                            row_rect,
                                            CornerRadius::same(7),
                                            fill,
                                        );
                                        if stroke != Stroke::NONE {
                                            ui.painter().rect_stroke(
                                                row_rect,
                                                CornerRadius::same(7),
                                                stroke,
                                                egui::StrokeKind::Inside,
                                            );
                                        }

                                        let inner = row_rect.shrink2(Vec2::new(10.0, 7.0));
                                        let mut child_ui = ui.new_child(
                                            egui::UiBuilder::new().max_rect(inner),
                                        );
                                        child_ui.horizontal(|ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&snip.title)
                                                        .size(12.0)
                                                        .strong()
                                                        .color(pal.text_primary),
                                                )
                                                .truncate(),
                                            );
                                            if !snip.alias.is_empty() {
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        egui::Frame::NONE
                                                            .fill(pal.bg_elevated)
                                                            .corner_radius(CornerRadius::same(4))
                                                            .inner_margin(Margin::symmetric(5, 1))
                                                            .show(ui, |ui| {
                                                                ui.label(
                                                                    RichText::new(&snip.alias)
                                                                        .monospace()
                                                                        .size(10.5)
                                                                        .color(pal.accent),
                                                                );
                                                            });
                                                    },
                                                );
                                            }
                                        });
                                        child_ui.add_space(2.0);
                                        child_ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(&snip.category)
                                                    .size(10.5)
                                                    .color(pal.text_muted),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "使用 {} 次",
                                                            snip.use_count
                                                        ))
                                                        .size(10.5)
                                                        .color(pal.text_muted),
                                                    );
                                                },
                                            );
                                        });

                                        if resp.double_clicked() {
                                            dbl_clicked_id = Some(snip.id.clone());
                                        } else if resp.clicked() {
                                            clicked_id = Some(snip.id.clone());
                                        }
                                        ui.add_space(3.0);
                                    }

                                    if let Some(id) = dbl_clicked_id {
                                        actions.push(SnippetViewAction::PasteSnippet(id));
                                    } else if let Some(id) = clicked_id {
                                        self.editing = None;
                                        self.selected_id = Some(id);
                                    }
                                });
                        });
                },
            );

            // Vertical divider
            let div_rect = egui::Rect::from_min_size(
                ui.cursor().min,
                Vec2::new(1.0, total_rect.height()),
            );
            ui.painter().rect_filled(div_rect, 0.0, pal.border_subtle);
            ui.advance_cursor_after_rect(div_rect);

            // RIGHT COLUMN: Editor or Preview
            let right_w = ui.available_width();
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, total_rect.height()),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ScrollArea::vertical()
                        .id_salt("snippets_detail_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Frame::NONE
                                .fill(pal.bg_panel)
                                .inner_margin(Margin::same(18))
                                .show(ui, |ui| {
                                    if self.editing.is_some() {
                                        self.render_editor(ui, pal, db, actions);
                                    } else {
                                        self.render_detail(ui, pal, db, actions);
                                    }
                                });
                        });
                },
            );
        });
    }

    fn render_editor(
        &mut self,
        ui: &mut Ui,
        pal: Palette,
        db: &AppDatabase,
        actions: &mut Vec<SnippetViewAction>,
    ) {
        let mut cancel_clicked = false;
        let mut save_clicked = false;

        if let Some(edit) = self.editing.as_mut() {
            ui.label(
                RichText::new(if edit.id.is_empty() {
                    "新建常用片段"
                } else {
                    "编辑常用片段"
                })
                .size(14.0)
                .strong()
                .color(pal.text_primary),
            );
            ui.add_space(10.0);

            ui.columns(3, |cols| {
                cols[0].label(
                    RichText::new("片段标题 *")
                        .size(11.0)
                        .color(pal.text_secondary),
                );
                cols[0].add(
                    egui::TextEdit::singleline(&mut edit.title)
                        .hint_text("如：日报抬头")
                        .desired_width(f32::INFINITY),
                );

                cols[1].label(
                    RichText::new("分组标签")
                        .size(11.0)
                        .color(pal.text_secondary),
                );
                cols[1].add(
                    egui::TextEdit::singleline(&mut edit.category)
                        .hint_text("办公效率 / 代码 / Prompt")
                        .desired_width(f32::INFINITY),
                );

                cols[2].label(
                    RichText::new("快捷触发词")
                        .size(11.0)
                        .color(pal.text_secondary),
                );
                cols[2].add(
                    egui::TextEdit::singleline(&mut edit.alias)
                        .font(egui::TextStyle::Monospace)
                        .hint_text("/daily")
                        .desired_width(f32::INFINITY),
                );
            });

            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("模板内容（点击插入变量）：")
                        .size(11.0)
                        .color(pal.text_secondary),
                );
                for &(tok, desc) in PLACEHOLDERS {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(format!("+{tok}"))
                                    .monospace()
                                    .size(10.5)
                                    .color(pal.accent),
                            )
                            .fill(pal.bg_elevated)
                            .stroke(Stroke::new(1.0, pal.border_subtle))
                            .corner_radius(CornerRadius::same(4)),
                        )
                        .on_hover_text(desc)
                        .clicked()
                    {
                        edit.content.push_str(tok);
                    }
                }
            });

            ui.add_space(6.0);
            ui.add(
                egui::TextEdit::multiline(&mut edit.content)
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(8)
                    .desired_width(f32::INFINITY)
                    .hint_text("输入常用文本、代码模板或 AI Prompt…"),
            );

            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if accent_button(ui, pal, "保存片段").clicked() {
                    save_clicked = true;
                }
                if subtle_button(ui, pal, "取消").clicked() {
                    cancel_clicked = true;
                }
            });
        }

        if cancel_clicked {
            self.editing = None;
        } else if save_clicked {
            if let Some(draft) = self.editing.clone() {
                match db.upsert_snippet(draft) {
                    Ok(saved) => {
                        self.editing = None;
                        self.selected_id = Some(saved.id);
                        self.reload(db);
                        actions.push(SnippetViewAction::Notify(
                            "常用片段已加密保存".to_string(),
                        ));
                    }
                    Err(err) => {
                        actions.push(SnippetViewAction::Notify(err));
                    }
                }
            }
        }
    }

    fn render_detail(
        &mut self,
        ui: &mut Ui,
        pal: Palette,
        db: &AppDatabase,
        actions: &mut Vec<SnippetViewAction>,
    ) {
        let Some(active) = self
            .selected_id
            .as_ref()
            .and_then(|id| self.snippets.iter().find(|s| &s.id == id))
            .cloned()
        else {
            ui.add_space(100.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("选择左侧常用片段或点击「+ 新建」")
                        .size(12.0)
                        .color(pal.text_muted),
                );
            });
            return;
        };

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(&active.title)
                    .size(14.5)
                    .strong()
                    .color(pal.text_primary),
            );
            egui::Frame::NONE
                .fill(pal.bg_elevated)
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(&active.category)
                            .size(10.5)
                            .color(pal.text_secondary),
                    );
                });
            if !active.alias.is_empty() {
                egui::Frame::NONE
                    .fill(pal.accent_soft)
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(Margin::symmetric(6, 2))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(&active.alias)
                                .monospace()
                                .size(10.5)
                                .color(pal.accent),
                        );
                    });
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if danger_button(ui, pal, "删除").clicked() {
                    if db.delete_snippet(&active.id).is_ok() {
                        self.reload(db);
                        actions.push(SnippetViewAction::Notify("已删除片段".to_string()));
                    }
                }
                if subtle_button(ui, pal, "编辑").clicked() {
                    self.editing = Some(active.clone());
                }
                if accent_button(ui, pal, "渲染变量并粘贴 ↵").clicked() {
                    actions.push(SnippetViewAction::PasteSnippet(active.id.clone()));
                }
            });
        });

        ui.add_space(10.0);
        draw_divider(ui, pal.border_subtle);
        ui.add_space(12.0);

        ui.label(
            RichText::new("原始模板")
                .size(11.0)
                .strong()
                .color(pal.text_muted),
        );
        ui.add_space(4.0);
        egui::Frame::NONE
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0, pal.border_subtle))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(&active.content)
                            .monospace()
                            .size(12.0)
                            .color(pal.text_primary),
                    )
                    .wrap()
                    .selectable(true),
                );
            });

        ui.add_space(14.0);
        ui.label(
            RichText::new("动态变量实时渲染预览")
                .size(11.0)
                .strong()
                .color(pal.accent),
        );
        ui.add_space(4.0);
        egui::Frame::NONE
            .fill(pal.bg_shell)
            .stroke(Stroke::new(1.0, pal.border_subtle))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let now_sec = Utc::now().timestamp();
                let need_recompute = match &self.cached_preview {
                    Some((cid, upd, sec, _)) => {
                        cid != &active.id || *upd != active.updated_at || *sec != now_sec
                    }
                    None => true,
                };
                if need_recompute {
                    let rendered = preview_snippet_variables(&active.content);
                    self.cached_preview = Some((
                        active.id.clone(),
                        active.updated_at,
                        now_sec,
                        rendered,
                    ));
                }
                let preview = self
                    .cached_preview
                    .as_ref()
                    .map(|(_, _, _, s)| s.as_str())
                    .unwrap_or("");
                ui.add(
                    egui::Label::new(
                        RichText::new(preview)
                            .size(12.0)
                            .color(pal.text_secondary),
                    )
                    .wrap()
                    .selectable(true),
                );
            });
    }
}
