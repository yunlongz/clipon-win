use crate::db::AppDatabase;
use crate::formatters::format_relative_time;
use crate::models::{AppSettings, ExclusionRule, RuleKind, SyncResult, VaultStats};
use crate::platform_win::{is_autostart_enabled, set_autostart_enabled};
use crate::ui::theme::{accent_button, danger_button, Palette};
use chrono::Utc;
use egui::{Color32, CornerRadius, Margin, RichText, ScrollArea, Stroke, Ui};

pub enum SettingsViewAction {
    UpdateSettings(AppSettings),
    ClearUnpinned,
    RunE2eeSync {
        folder_path: String,
        passphrase: String,
    },
    Notify(String),
}

pub struct SettingsViewState {
    rules: Vec<ExclusionRule>,
    stats: Option<VaultStats>,
    autostart: bool,

    new_rule_name: String,
    new_rule_kind: RuleKind,
    new_rule_pattern: String,

    sync_folder: String,
    sync_passphrase: String,
    pub syncing: bool,
    pub last_sync_result: Option<SyncResult>,

    draft_toggle_key: String,
    draft_stack_key: String,
    initialized: bool,
    dirty: bool,
}

impl Default for SettingsViewState {
    fn default() -> Self {
        Self {
            rules: Vec::new(),
            stats: None,
            autostart: false,
            new_rule_name: String::new(),
            new_rule_kind: RuleKind::AppProcess,
            new_rule_pattern: String::new(),
            sync_folder: String::new(),
            sync_passphrase: String::new(),
            syncing: false,
            last_sync_result: None,
            draft_toggle_key: "Alt+Shift+V".to_string(),
            draft_stack_key: "Alt+Shift+B".to_string(),
            initialized: false,
            dirty: true,
        }
    }
}

impl SettingsViewState {
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn sync_from_settings(&mut self, settings: &AppSettings) {
        self.sync_folder = settings.sync_folder_path.clone();
        self.draft_toggle_key = settings.shortcut_toggle.clone();
        self.draft_stack_key = settings.shortcut_stack_paste.clone();
    }

    pub fn on_sync_finished(&mut self, res: Result<SyncResult, String>, actions: &mut Vec<SettingsViewAction>) {
        self.syncing = false;
        self.dirty = true;
        match res {
            Ok(sr) => {
                let msg = format!(
                    "端到端加密同步成功：共 {} 条固定项、{} 条片段",
                    sr.synced_pinned_count, sr.synced_snippets_count
                );
                self.last_sync_result = Some(sr);
                actions.push(SettingsViewAction::Notify(msg));
            }
            Err(err) => {
                actions.push(SettingsViewAction::Notify(err));
            }
        }
    }

    fn refresh(&mut self, db: &AppDatabase, settings: &AppSettings) {
        // Both list_rules() and get_vault_stats() are now O(1) pure RAM reads (zero SQLite / fs::read_dir)!
        self.rules = db.list_rules().unwrap_or_default();
        self.stats = Some(db.get_vault_stats());
        if !self.initialized {
            self.autostart = is_autostart_enabled();
            self.sync_from_settings(settings);
            self.initialized = true;
        }
        self.dirty = false;
    }

    pub fn render(
        &mut self,
        ui: &mut Ui,
        pal: Palette,
        db: &AppDatabase,
        settings: &AppSettings,
        actions: &mut Vec<SettingsViewAction>,
    ) {
        if self.dirty {
            self.refresh(db, settings);
        }

        ScrollArea::vertical()
            .id_salt("settings_rules_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::NONE
                    .fill(pal.bg_panel)
                    .inner_margin(Margin::symmetric(22, 16))
                    .show(ui, |ui| {
                        // 1. Local Encryption Vault Banner
                        section_card(ui, pal, |ui| {
                            ui.horizontal(|ui| {
                                egui::Frame::NONE
                                    .fill(pal.success_soft)
                                    .corner_radius(CornerRadius::same(7))
                                    .inner_margin(Margin::symmetric(8, 6))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new("LOCK")
                                                .monospace()
                                                .size(10.5)
                                                .strong()
                                                .color(pal.success),
                                        );
                                    });
                                ui.add_space(4.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(
                                            "本地零遥测静态加密保险库（Pure-Rust Zero-WebView2 Native）",
                                        )
                                        .size(12.5)
                                        .strong()
                                        .color(pal.text_primary),
                                    );
                                    let kp = self
                                        .stats
                                        .as_ref()
                                        .map(|s| s.key_protection.as_str())
                                        .unwrap_or("Windows DPAPI + AES-256-GCM");
                                    ui.label(
                                        RichText::new(format!(
                                            "密钥保护：{kp} · 无账号绑定、无云端上报，SQLite 与截图缓存落盘均为密文。"
                                        ))
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                    );
                                });
                                if let Some(st) = &self.stats {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "加密历史: {} 条",
                                                        st.total_clips
                                                    ))
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(pal.text_secondary),
                                                );
                                                ui.label(
                                                    RichText::new(format!(
                                                        "固定: {} · 片段: {}",
                                                        st.pinned_clips, st.snippets_count
                                                    ))
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(pal.text_muted),
                                                );
                                            });
                                        },
                                    );
                                }
                            });
                        });

                        ui.add_space(12.0);

                        // 2. Shortcuts, Gestures & Preferences
                        section_card(ui, pal, |ui| {
                            ui.label(
                                RichText::new("全局快捷键与常规行为")
                                    .size(12.5)
                                    .strong()
                                    .color(pal.text_primary),
                            );
                            ui.add_space(8.0);

                            ui.columns(2, |cols| {
                                cols[0].label(
                                    RichText::new("呼出 / 隐藏搜索浮窗热键")
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                );
                                cols[0].add(
                                    egui::TextEdit::singleline(&mut self.draft_toggle_key)
                                        .font(egui::TextStyle::Monospace)
                                        .hint_text("Alt+Shift+V")
                                        .desired_width(f32::INFINITY),
                                );

                                cols[1].label(
                                    RichText::new("Paste Stack 弹出并粘贴下一条热键")
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                );
                                cols[1].horizontal(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.draft_stack_key)
                                            .font(egui::TextStyle::Monospace)
                                            .hint_text("Alt+Shift+B")
                                            .desired_width(ui.available_width() - 82.0),
                                    );
                                    if accent_button(ui, pal, "应用热键").clicked() {
                                        let mut next = settings.clone();
                                        next.shortcut_toggle =
                                            if self.draft_toggle_key.trim().is_empty() {
                                                "Alt+Shift+V".to_string()
                                            } else {
                                                self.draft_toggle_key.trim().to_string()
                                            };
                                        next.shortcut_stack_paste =
                                            if self.draft_stack_key.trim().is_empty() {
                                                "Alt+Shift+B".to_string()
                                            } else {
                                                self.draft_stack_key.trim().to_string()
                                            };
                                        actions.push(SettingsViewAction::UpdateSettings(next));
                                        actions.push(SettingsViewAction::Notify(
                                            "全局快捷键已更新并立即生效".to_string(),
                                        ));
                                    }
                                });
                            });

                            ui.add_space(10.0);

                            // Gesture box
                            egui::Frame::NONE
                                .fill(pal.bg_panel)
                                .stroke(Stroke::new(1.0, pal.border_subtle))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let mut hold_on = settings.hold_ctrl_v_enabled;
                                        if ui
                                            .checkbox(
                                                &mut hold_on,
                                                "长按 Ctrl+V 呼出剪贴板历史（推荐）",
                                            )
                                            .changed()
                                        {
                                            let mut next = settings.clone();
                                            next.hold_ctrl_v_enabled = hold_on;
                                            actions.push(SettingsViewAction::UpdateSettings(next));
                                            actions.push(SettingsViewAction::Notify(if hold_on {
                                                "已开启长按 Ctrl+V 呼出面板".to_string()
                                            } else {
                                                "已关闭长按 Ctrl+V 手势".to_string()
                                            }));
                                        }

                                        if settings.hold_ctrl_v_enabled {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let mut ms = settings.hold_ctrl_v_ms;
                                                    let ms_lbl = match ms {
                                                        160 => "160ms（闪电）",
                                                        200 => "200ms（极速）",
                                                        240 => "240ms（推荐）",
                                                        300 => "300ms（标准）",
                                                        400 => "400ms（稳健）",
                                                        _ => "自定义",
                                                    };
                                                    let mut changed = false;
                                                    egui::ComboBox::from_id_salt("hold_ms_combo")
                                                        .selected_text(ms_lbl)
                                                        .width(120.0)
                                                        .show_ui(ui, |ui| {
                                                            for &(v, lbl) in &[
                                                                (160u32, "160ms（闪电）"),
                                                                (200, "200ms（极速）"),
                                                                (240, "240ms（推荐）"),
                                                                (300, "300ms（标准）"),
                                                                (400, "400ms（稳健）"),
                                                            ] {
                                                                if ui
                                                                    .selectable_value(&mut ms, v, lbl)
                                                                    .changed()
                                                                {
                                                                    changed = true;
                                                                }
                                                            }
                                                        });
                                                    if changed {
                                                        let mut next = settings.clone();
                                                        next.hold_ctrl_v_ms = ms;
                                                        actions.push(
                                                            SettingsViewAction::UpdateSettings(next),
                                                        );
                                                        actions.push(SettingsViewAction::Notify(
                                                            format!(
                                                                "长按 Ctrl+V 触发阈值已调整为 {ms}ms"
                                                            ),
                                                        ));
                                                    }
                                                },
                                            );
                                        }
                                    });
                                    ui.label(
                                        RichText::new(
                                            "短按正常粘贴；长按弹出面板（按住 Ctrl 点 V 可切换），松开 Ctrl 保持打开，单击或回车即贴。",
                                        )
                                        .size(10.5)
                                        .color(pal.text_muted),
                                    );

                                    if settings.hold_ctrl_v_enabled {
                                        ui.add_space(6.0);
                                        let mut rel = settings.release_ctrl_to_paste;
                                        if ui
                                            .checkbox(
                                                &mut rel,
                                                "松开 Ctrl 时立即自动粘贴并关闭（类 Alt+Tab 松手即贴模式）",
                                            )
                                            .changed()
                                        {
                                            let mut next = settings.clone();
                                            next.release_ctrl_to_paste = rel;
                                            actions.push(SettingsViewAction::UpdateSettings(next));
                                        }
                                    }

                                    ui.add_space(6.0);
                                    let mut dbl = settings.double_ctrl_enabled;
                                    if ui
                                        .checkbox(
                                            &mut dbl,
                                            "双击 Ctrl 呼出 / 隐藏面板（自动忽略 Ctrl+C / Ctrl+V 等组合键）",
                                        )
                                        .changed()
                                    {
                                        let mut next = settings.clone();
                                        next.double_ctrl_enabled = dbl;
                                        actions.push(SettingsViewAction::UpdateSettings(next));
                                    }
                                });

                            ui.add_space(10.0);

                            // Core checkboxes
                            ui.columns(2, |cols| {
                                let mut auto_paste = settings.auto_paste_on_select;
                                if cols[0]
                                    .checkbox(&mut auto_paste, "选中条目后自动切回原窗口粘贴")
                                    .changed()
                                {
                                    let mut next = settings.clone();
                                    next.auto_paste_on_select = auto_paste;
                                    actions.push(SettingsViewAction::UpdateSettings(next));
                                }

                                let mut startup = self.autostart;
                                if cols[1]
                                    .checkbox(&mut startup, "随 Windows 登录自动后台启动")
                                    .changed()
                                {
                                    match set_autostart_enabled(startup) {
                                        Ok(()) => {
                                            self.autostart = startup;
                                            actions.push(SettingsViewAction::Notify(if startup {
                                                "已开启开机自动后台启动".to_string()
                                            } else {
                                                "已关闭开机自启".to_string()
                                            }));
                                        }
                                        Err(err) => {
                                            actions.push(SettingsViewAction::Notify(err));
                                        }
                                    }
                                }
                            });

                            let mut cap_start = settings.capture_on_startup;
                            if ui
                                .checkbox(&mut cap_start, "启动时自动收录剪贴板当前已有内容")
                                .changed()
                            {
                                let mut next = settings.clone();
                                next.capture_on_startup = cap_start;
                                actions.push(SettingsViewAction::UpdateSettings(next));
                            }

                            ui.add_space(8.0);
                            ui.columns(3, |cols| {
                                cols[0].label(
                                    RichText::new("最大历史保留条数（不含固定项）")
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                );
                                let mut max_items = settings.max_history_items;
                                let max_lbl = match max_items {
                                    200 => "200 条",
                                    500 => "500 条",
                                    1000 => "1,000 条",
                                    3000 => "3,000 条",
                                    0 => "不限条数",
                                    _ => "自定义",
                                };
                                let mut max_changed = false;
                                egui::ComboBox::from_id_salt("max_hist_combo")
                                    .selected_text(max_lbl)
                                    .width(cols[0].available_width() - 8.0)
                                    .show_ui(&mut cols[0], |ui| {
                                        for &(v, lbl) in &[
                                            (200usize, "200 条"),
                                            (500, "500 条"),
                                            (1000, "1,000 条"),
                                            (3000, "3,000 条"),
                                            (0, "不限条数"),
                                        ] {
                                            if ui.selectable_value(&mut max_items, v, lbl).changed()
                                            {
                                                max_changed = true;
                                            }
                                        }
                                    });
                                if max_changed {
                                    let mut next = settings.clone();
                                    next.max_history_items = max_items;
                                    actions.push(SettingsViewAction::UpdateSettings(next));
                                }

                                cols[1].label(
                                    RichText::new("自动过期清理周期（不含固定项）")
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                );
                                let mut ret_days = settings.retention_days;
                                let ret_lbl = match ret_days {
                                    7 => "7 天自动清理",
                                    30 => "30 天自动清理",
                                    90 => "90 天自动清理",
                                    0 => "永久保留",
                                    _ => "自定义",
                                };
                                let mut ret_changed = false;
                                egui::ComboBox::from_id_salt("ret_days_combo")
                                    .selected_text(ret_lbl)
                                    .width(cols[1].available_width() - 8.0)
                                    .show_ui(&mut cols[1], |ui| {
                                        for &(v, lbl) in &[
                                            (7u32, "7 天自动清理"),
                                            (30, "30 天自动清理"),
                                            (90, "90 天自动清理"),
                                            (0, "永久保留"),
                                        ] {
                                            if ui.selectable_value(&mut ret_days, v, lbl).changed()
                                            {
                                                ret_changed = true;
                                            }
                                        }
                                    });
                                if ret_changed {
                                    let mut next = settings.clone();
                                    next.retention_days = ret_days;
                                    actions.push(SettingsViewAction::UpdateSettings(next));
                                }

                                cols[2].add_space(16.0);
                                if danger_button(&mut cols[2], pal, "清空全部未固定历史").clicked()
                                {
                                    actions.push(SettingsViewAction::ClearUnpinned);
                                }
                            });
                        });

                        ui.add_space(12.0);

                        // 3. Privacy & Exclusion Rules
                        section_card(ui, pal, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("密码管理器防护与排除规则（Rules & Privacy）")
                                        .size(12.5)
                                        .strong()
                                        .color(pal.text_primary),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let mut honor = settings.honor_windows_privacy_flags;
                                        if ui
                                            .checkbox(
                                                &mut honor,
                                                "自动识别 Windows 剪贴板隐私禁录标志位",
                                            )
                                            .changed()
                                        {
                                            let mut next = settings.clone();
                                            next.honor_windows_privacy_flags = honor;
                                            actions.push(SettingsViewAction::UpdateSettings(next));
                                        }
                                    },
                                );
                            });
                            ui.add_space(8.0);

                            // Add rule row
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.new_rule_name)
                                        .hint_text("规则名称（如 KeePass）")
                                        .desired_width(145.0),
                                );
                                let kind_lbl = match self.new_rule_kind {
                                    RuleKind::AppProcess => "按来源进程 (.exe)",
                                    RuleKind::ContentRegex => "按正文正则",
                                };
                                egui::ComboBox::from_id_salt("new_rule_kind_combo")
                                    .selected_text(kind_lbl)
                                    .width(125.0)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut self.new_rule_kind,
                                            RuleKind::AppProcess,
                                            "按来源进程 (.exe)",
                                        );
                                        ui.selectable_value(
                                            &mut self.new_rule_kind,
                                            RuleKind::ContentRegex,
                                            "按正文正则",
                                        );
                                    });
                                let pat_hint = match self.new_rule_kind {
                                    RuleKind::AppProcess => "例如 wechat.exe",
                                    RuleKind::ContentRegex => "例如 ^sk-[A-Za-z0-9]{20,}",
                                };
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.new_rule_pattern)
                                        .font(egui::TextStyle::Monospace)
                                        .hint_text(pat_hint)
                                        .desired_width((ui.available_width() - 92.0).max(120.0)),
                                );
                                if accent_button(ui, pal, "+ 添加规则").clicked() {
                                    let pat_valid = match self.new_rule_kind {
                                        RuleKind::AppProcess => !self.new_rule_pattern.trim().is_empty(),
                                        RuleKind::ContentRegex => !self.new_rule_pattern.is_empty(),
                                    };
                                    if self.new_rule_name.trim().is_empty() || !pat_valid {
                                        actions.push(SettingsViewAction::Notify(
                                            "请填写规则名称与匹配进程名/正则表达式".to_string(),
                                        ));
                                    } else {
                                        let pattern = match self.new_rule_kind {
                                            RuleKind::AppProcess => {
                                                self.new_rule_pattern.trim().to_string()
                                            }
                                            // Preserve ContentRegex verbatim (e.g. leading/trailing whitespace regex)
                                            RuleKind::ContentRegex => self.new_rule_pattern.clone(),
                                        };
                                        match db.upsert_rule(ExclusionRule {
                                            id: String::new(),
                                            name: self.new_rule_name.trim().to_string(),
                                            rule_kind: self.new_rule_kind,
                                            pattern,
                                            enabled: true,
                                            is_builtin: false,
                                        }) {
                                            Ok(_) => {
                                                self.new_rule_name.clear();
                                                self.new_rule_pattern.clear();
                                                self.dirty = true;
                                                actions.push(SettingsViewAction::Notify(
                                                    "隐私排除规则已添加".to_string(),
                                                ));
                                            }
                                            Err(err) => {
                                                actions.push(SettingsViewAction::Notify(err));
                                            }
                                        }
                                    }
                                }
                            });

                            ui.add_space(8.0);
                            let mut toggle_rule: Option<ExclusionRule> = None;
                            let mut delete_rule_id: Option<String> = None;

                            for r in &self.rules {
                                egui::Frame::NONE
                                    .fill(pal.bg_panel)
                                    .stroke(Stroke::new(1.0, pal.border_subtle))
                                    .corner_radius(CornerRadius::same(7))
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            let mut en = r.enabled;
                                            if ui.checkbox(&mut en, "").changed() {
                                                let mut upd = r.clone();
                                                upd.enabled = en;
                                                toggle_rule = Some(upd);
                                            }
                                            ui.label(
                                                RichText::new(&r.name)
                                                    .size(12.0)
                                                    .strong()
                                                    .color(pal.text_primary),
                                            );
                                            egui::Frame::NONE
                                                .fill(pal.bg_elevated)
                                                .corner_radius(CornerRadius::same(4))
                                                .inner_margin(Margin::symmetric(5, 1))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(match r.rule_kind {
                                                            RuleKind::AppProcess => "进程",
                                                            RuleKind::ContentRegex => "正则",
                                                        })
                                                        .size(10.0)
                                                        .color(pal.text_muted),
                                                    );
                                                });
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&r.pattern)
                                                        .monospace()
                                                        .size(11.0)
                                                        .color(pal.text_secondary),
                                                )
                                                .truncate(),
                                            );

                                            if !r.is_builtin {
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    RichText::new("移除")
                                                                        .size(10.5)
                                                                        .color(pal.danger),
                                                                )
                                                                .fill(Color32::TRANSPARENT)
                                                                .stroke(Stroke::NONE),
                                                            )
                                                            .clicked()
                                                        {
                                                            delete_rule_id = Some(r.id.clone());
                                                        }
                                                    },
                                                );
                                            }
                                        });
                                    });
                                ui.add_space(4.0);
                            }

                            if let Some(upd) = toggle_rule {
                                match db.upsert_rule(upd) {
                                    Ok(_) => self.dirty = true,
                                    Err(err) => actions.push(SettingsViewAction::Notify(err)),
                                }
                            }
                            if let Some(id) = delete_rule_id {
                                match db.delete_rule(&id) {
                                    Ok(()) => {
                                        self.dirty = true;
                                        actions.push(SettingsViewAction::Notify(
                                            "已移除规则".to_string(),
                                        ));
                                    }
                                    Err(err) => actions.push(SettingsViewAction::Notify(err)),
                                }
                            }
                        });

                        ui.add_space(12.0);

                        // 4. BYO-Storage E2EE Sync
                        section_card(ui, pal, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(
                                        "端到端加密同步（Pinned & Snippets E2EE Sync — Argon2id + AES-256-GCM）",
                                    )
                                    .size(12.5)
                                    .strong()
                                    .color(pal.text_primary),
                                );
                                if let Some(ts) = settings.last_synced_at {
                                    let now = Utc::now().timestamp_millis();
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "上次同步: {}",
                                                    format_relative_time(ts, now)
                                                ))
                                                .size(11.0)
                                                .color(pal.text_muted),
                                            );
                                        },
                                    );
                                }
                            });
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(
                                    "将固定项（Pinned，含加密图片）与常用片段通过 Argon2id + AES-256-GCM 加密为单个 clipon-pinned-sync.vault，可指向 OneDrive、Dropbox、坚果云、群晖 Drive 或局域网共享目录。",
                                )
                                .size(11.0)
                                .color(pal.text_secondary),
                            );
                            ui.add_space(8.0);

                            ui.horizontal(|ui| {
                                let avail = ui.available_width();
                                let folder_w = (avail * 0.48).max(160.0);
                                let pass_w = (avail - folder_w - 104.0).max(110.0);
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.sync_folder)
                                        .font(egui::TextStyle::Monospace)
                                        .hint_text(r"同步文件夹路径，如 D:\OneDrive\CliponVault")
                                        .desired_width(folder_w),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.sync_passphrase)
                                        .password(true)
                                        .hint_text("端到端加密主密码")
                                        .desired_width(pass_w),
                                );
                                ui.add_enabled_ui(!self.syncing, |ui| {
                                    if accent_button(
                                        ui,
                                        pal,
                                        if self.syncing { "同步中…" } else { "立即同步" },
                                    )
                                    .clicked()
                                    {
                                        if self.sync_folder.trim().is_empty() {
                                            actions.push(SettingsViewAction::Notify(
                                                "请填写本地或网盘挂载同步目录".to_string(),
                                            ));
                                        } else if self.sync_passphrase.trim().len() < 4 {
                                            actions.push(SettingsViewAction::Notify(
                                                "请输入至少 4 位端到端加密同步密码".to_string(),
                                            ));
                                        } else {
                                            self.syncing = true;
                                            actions.push(SettingsViewAction::RunE2eeSync {
                                                folder_path: self.sync_folder.trim().to_string(),
                                                passphrase: self.sync_passphrase.clone(),
                                            });
                                        }
                                    }
                                });
                            });

                            if let Some(res) = &self.last_sync_result {
                                ui.add_space(6.0);
                                egui::Frame::NONE
                                    .fill(pal.success_soft)
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "同步完成：{} 条固定项、{} 条片段（本次新导入 {} 项）· 密文包：{}",
                                                res.synced_pinned_count,
                                                res.synced_snippets_count,
                                                res.imported_new_count,
                                                res.vault_file_path
                                            ))
                                            .size(11.0)
                                            .color(pal.success),
                                        );
                                    });
                            }
                        });
                    });
            });
    }
}

fn section_card(ui: &mut Ui, pal: Palette, add_contents: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE
        .fill(pal.bg_elevated)
        .stroke(Stroke::new(1.0, pal.border_subtle))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}
