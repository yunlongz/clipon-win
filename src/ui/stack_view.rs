use crate::models::{StackOrder, StackState};
use crate::ui::inspector::draw_divider;
use crate::ui::theme::{accent_button, danger_button, subtle_button, Palette};
use egui::{Color32, CornerRadius, Margin, RichText, ScrollArea, Stroke, Ui, Vec2};

pub enum StackViewAction {
    ToggleCollect(bool),
    ChangeOrder(StackOrder),
    PopAndPaste,
    MergeAndPaste {
        separator_mode: String,
        clear_after: bool,
    },
    RemoveEntry(String),
    ClearStack,
}

pub struct StackViewState {
    separator_mode: String,
    clear_after_merge: bool,
}

impl Default for StackViewState {
    fn default() -> Self {
        Self {
            separator_mode: "newline".to_string(),
            clear_after_merge: true,
        }
    }
}

const SEP_OPTIONS: &[(&str, &str)] = &[
    ("newline", "多行文本（换行符分隔）"),
    ("bullet", "Markdown 无序列表 (- item)"),
    ("numbered", "编号清单 (1. item)"),
    ("comma", "逗号拼接 (a, b, c)"),
    ("space", "空格拼接 (a b c)"),
];

impl StackViewState {
    pub fn render(
        &mut self,
        ui: &mut Ui,
        pal: Palette,
        stack: &StackState,
        shortcut_label: &str,
        actions: &mut Vec<StackViewAction>,
    ) {
        // 1. Top Control Header
        egui::Frame::NONE
            .fill(pal.bg_panel)
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let collect_btn = if stack.collect_mode {
                        accent_button(ui, pal, "● 自动收集模式：开启中")
                    } else {
                        subtle_button(ui, pal, "○ 开启自动收集模式")
                    };
                    if collect_btn.clicked() {
                        actions.push(StackViewAction::ToggleCollect(!stack.collect_mode));
                    }

                    ui.add_space(6.0);

                    egui::Frame::NONE
                        .fill(pal.bg_elevated)
                        .stroke(Stroke::new(1.0, pal.border_subtle))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let fifo_on = stack.order == StackOrder::Fifo;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("FIFO 先进先出")
                                                .size(11.5)
                                                .color(if fifo_on {
                                                    pal.text_primary
                                                } else {
                                                    pal.text_secondary
                                                }),
                                        )
                                        .fill(if fifo_on {
                                            pal.bg_panel
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(5)),
                                    )
                                    .on_hover_text("先复制的先粘贴 (1 -> 2 -> 3)")
                                    .clicked()
                                {
                                    actions.push(StackViewAction::ChangeOrder(StackOrder::Fifo));
                                }

                                let lifo_on = stack.order == StackOrder::Lifo;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("LIFO 后进先出")
                                                .size(11.5)
                                                .color(if lifo_on {
                                                    pal.text_primary
                                                } else {
                                                    pal.text_secondary
                                                }),
                                        )
                                        .fill(if lifo_on {
                                            pal.bg_panel
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(5)),
                                    )
                                    .on_hover_text("后复制的先粘贴 (3 -> 2 -> 1)")
                                    .clicked()
                                {
                                    actions.push(StackViewAction::ChangeOrder(StackOrder::Lifo));
                                }
                            });
                        });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !stack.items.is_empty() {
                            if danger_button(ui, pal, "清空队列").clicked() {
                                actions.push(StackViewAction::ClearStack);
                            }
                            if accent_button(
                                ui,
                                pal,
                                &format!("粘贴下一条  [{shortcut_label}]"),
                            )
                            .clicked()
                            {
                                actions.push(StackViewAction::PopAndPaste);
                            }
                        }
                    });
                });
            });

        draw_divider(ui, pal.border_subtle);

        let has_items = !stack.items.is_empty();
        let bottom_bar_h = if has_items { 46.0 } else { 0.0 };
        let body_h = (ui.available_height() - bottom_bar_h).max(80.0);

        // 2. Queue Body
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), body_h),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                if !has_items {
                    ui.vertical_centered(|ui| {
                        ui.add_space(100.0);
                        ui.label(
                            RichText::new("Paste Stack 顺序粘贴栈为空")
                                .size(14.5)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!(
                                "开启左上角「自动收集模式」后，在任意窗口连续按 Ctrl+C 复制的多段资料会依次入栈；\n\
                                 随后在目标表格或文档中连按 {shortcut_label} 即可逐条顺序粘贴，或一键合并成列表粘贴。"
                            ))
                            .size(12.0)
                            .color(pal.text_secondary),
                        );
                    });
                } else {
                    ScrollArea::vertical()
                        .id_salt("paste_stack_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Frame::NONE
                                .inner_margin(Margin::symmetric(20, 14))
                                .show(ui, |ui| {
                                    let ordered: Vec<_> = match stack.order {
                                        StackOrder::Fifo => stack.items.iter().collect(),
                                        StackOrder::Lifo => stack.items.iter().rev().collect(),
                                    };

                                    ui.horizontal(|ui| {
                                        let mode_txt = if stack.order == StackOrder::Fifo {
                                            "先进先出 (FIFO)"
                                        } else {
                                            "后进先出 (LIFO)"
                                        };
                                        ui.label(
                                            RichText::new(format!(
                                                "当前按 {mode_txt} 顺序排列，共 {} 项",
                                                ordered.len()
                                            ))
                                            .size(11.5)
                                            .color(pal.text_muted),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "按 {shortcut_label} 每次弹出第 #1 项并自动粘贴"
                                                    ))
                                                    .size(11.5)
                                                    .color(pal.text_muted),
                                                );
                                            },
                                        );
                                    });
                                    ui.add_space(8.0);

                                    for (idx, item) in ordered.iter().enumerate() {
                                        let is_next = idx == 0;
                                        egui::Frame::NONE
                                            .fill(if is_next {
                                                pal.accent_soft
                                            } else {
                                                pal.bg_elevated
                                            })
                                            .stroke(Stroke::new(
                                                1.0,
                                                if is_next {
                                                    pal.accent_border
                                                } else {
                                                    pal.border_subtle
                                                },
                                            ))
                                            .corner_radius(CornerRadius::same(9))
                                            .inner_margin(Margin::symmetric(12, 8))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    egui::Frame::NONE
                                                        .fill(if is_next {
                                                            pal.accent
                                                        } else {
                                                            pal.bg_panel
                                                        })
                                                        .corner_radius(CornerRadius::same(5))
                                                        .inner_margin(Margin::symmetric(7, 2))
                                                        .show(ui, |ui| {
                                                            ui.label(
                                                                RichText::new(if is_next {
                                                                    "#1 下一条".to_string()
                                                                } else {
                                                                    format!("#{}", idx + 1)
                                                                })
                                                                .monospace()
                                                                .size(11.0)
                                                                .strong()
                                                                .color(if is_next {
                                                                    Color32::WHITE
                                                                } else {
                                                                    pal.text_secondary
                                                                }),
                                                            );
                                                        });

                                                    ui.add_space(6.0);
                                                    let max_preview_w = (ui.available_width() - 32.0).max(80.0);
                                                    ui.add_sized(
                                                        Vec2::new(max_preview_w, 18.0),
                                                        egui::Label::new(
                                                            RichText::new(&item.preview)
                                                                .monospace()
                                                                .size(12.0)
                                                                .color(pal.text_primary),
                                                        )
                                                        .truncate(),
                                                    );

                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new("×")
                                                                            .size(13.0)
                                                                            .color(pal.text_muted),
                                                                    )
                                                                    .fill(Color32::TRANSPARENT)
                                                                    .stroke(Stroke::NONE),
                                                                )
                                                                .on_hover_text("移出队列")
                                                                .clicked()
                                                            {
                                                                actions.push(
                                                                    StackViewAction::RemoveEntry(
                                                                        item.entry_id.clone(),
                                                                    ),
                                                                );
                                                            }
                                                        },
                                                    );
                                                });
                                            });
                                        ui.add_space(5.0);
                                    }
                                });
                        });
                }
            },
        );

        // 3. Bottom Merge Bar
        if has_items {
            draw_divider(ui, pal.border_subtle);
            egui::Frame::NONE
                .fill(pal.bg_shell)
                .inner_margin(Margin::symmetric(16, 9))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("合并分隔格式：")
                                .size(11.5)
                                .color(pal.text_secondary),
                        );

                        let current_label = SEP_OPTIONS
                            .iter()
                            .find(|(k, _)| *k == self.separator_mode.as_str())
                            .map(|(_, v)| *v)
                            .unwrap_or("多行文本（换行符分隔）");

                        egui::ComboBox::from_id_salt("stack_sep_combo")
                            .selected_text(current_label)
                            .width(195.0)
                            .show_ui(ui, |ui| {
                                for &(key, label) in SEP_OPTIONS {
                                    ui.selectable_value(
                                        &mut self.separator_mode,
                                        key.to_string(),
                                        label,
                                    );
                                }
                            });

                        ui.add_space(8.0);
                        ui.checkbox(&mut self.clear_after_merge, "合并粘贴后清空栈");

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if subtle_button(
                                ui,
                                pal,
                                &format!("一键合并全部并粘贴 ({} 项)", stack.items.len()),
                            )
                            .clicked()
                            {
                                actions.push(StackViewAction::MergeAndPaste {
                                    separator_mode: self.separator_mode.clone(),
                                    clear_after: self.clear_after_merge,
                                });
                            }
                        });
                    });
                });
        }
    }
}
