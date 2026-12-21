use crate::clipboard_win::{
    get_clipboard_sequence, get_foreground_hwnd, restore_focus_and_send_paste,
    restore_focus_and_send_paste_ext, write_files_to_clipboard, write_image_png_to_clipboard,
    write_text_to_clipboard,
};
use crate::db::render_snippet_template;
use crate::keyboard_hook;
use crate::models::{
    AppSettings, ClipItem, ClipKind, ExclusionRule, SnippetItem, StackOrder, StackState,
    SyncResult, VaultStats,
};
use crate::sync::sync_pinned_and_snippets;
use crate::{register_global_shortcuts, AppState};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::thread;
use tauri::{AppHandle, Emitter, Manager, State};

/// Runs a clipboard write originating from Clipon itself and records the resulting exact
/// Windows clipboard sequence number so the monitor skips ONLY this self-write (no blind timeout).
fn with_self_clipboard_write<F>(state: &AppState, op: F) -> Result<(), String>
where
    F: FnOnce() -> Result<(), String>,
{
    state.writing_self_clipboard.store(true, Ordering::SeqCst);
    let res = op();
    if res.is_ok() {
        let seq = get_clipboard_sequence();
        state.ignore_clipboard_seq.store(seq, Ordering::SeqCst);
    }
    state.writing_self_clipboard.store(false, Ordering::SeqCst);
    res
}

fn hide_window_and_trigger_paste(app: &AppHandle, state: &AppState, auto_paste: bool) {
    let target_hwnd = state.last_target_hwnd.load(Ordering::SeqCst);
    let was_already_fg = get_foreground_hwnd() == target_hwnd;
    // Hide Clipon FIRST, then activate target_hwnd (with 0xE8 foreground-lock unlock) so hiding
    // WebView2 never causes a secondary Z-order deactivation of target_hwnd's child text control!
    crate::hide_main_window(app);
    if auto_paste {
        thread::spawn(move || {
            restore_focus_and_send_paste_ext(target_hwnd, !was_already_fg);
        });
    }
}

pub fn write_clip_to_system_clipboard(
    state: &AppState,
    clip: &ClipItem,
    plain_text_only: bool,
    override_text: Option<&str>,
) -> Result<(), String> {
    with_self_clipboard_write(state, || {
        if let Some(custom_txt) = override_text {
            return write_text_to_clipboard(custom_txt, None);
        }

        match clip.kind {
            ClipKind::Image => {
                let png = state.db.read_decrypted_image_png(&clip.id)?;
                write_image_png_to_clipboard(&png)
            }
            ClipKind::Files => {
                if plain_text_only {
                    write_text_to_clipboard(&clip.content, None)
                } else if let Some(files) = &clip.files {
                    let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
                    write_files_to_clipboard(&paths)
                } else {
                    write_text_to_clipboard(&clip.content, None)
                }
            }
            _ => {
                let html = if plain_text_only {
                    None
                } else {
                    clip.html_content.as_deref()
                };
                write_text_to_clipboard(&clip.content, html)
            }
        }
    })
}

#[tauri::command]
pub fn get_clips(
    state: State<'_, AppState>,
    search: Option<String>,
    category: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<ClipItem>, String> {
    state
        .db
        .query_clips(search.as_deref(), category.as_deref(), limit.unwrap_or(300))
}

#[tauri::command]
pub fn get_clip_full_image(state: State<'_, AppState>, id: String) -> Result<String, String> {
    let png = state.db.read_decrypted_image_png(&id)?;
    Ok(format!("data:image/png;base64,{}", B64.encode(png)))
}

#[tauri::command]
pub fn paste_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    plain_text_only: bool,
    override_text: Option<String>,
) -> Result<(), String> {
    keyboard_hook::abort_quick_select_mode();
    if let Ok(mut guard) = state.quick_select.lock() {
        *guard = None;
    }

    let clip = state
        .db
        .get_clip_by_id(&id)
        .ok_or_else(|| "未找到该剪贴板条目".to_string())?;
    write_clip_to_system_clipboard(&state, &clip, plain_text_only, override_text.as_deref())?;
    let auto_paste = state.auto_paste_on_select.load(Ordering::Relaxed);
    hide_window_and_trigger_paste(&app, &state, auto_paste);
    let _ = app.emit("quick-select-cancel", ());
    state.db.touch_clip_used(&id);
    let _ = app.emit("clips-updated", ());
    Ok(())
}

#[tauri::command]
pub fn copy_clip_only(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    plain_text_only: bool,
    override_text: Option<String>,
) -> Result<(), String> {
    let clip = state
        .db
        .get_clip_by_id(&id)
        .ok_or_else(|| "未找到该剪贴板条目".to_string())?;
    write_clip_to_system_clipboard(&state, &clip, plain_text_only, override_text.as_deref())?;
    state.db.touch_clip_used(&id);
    let _ = app.emit("clips-updated", ());
    Ok(())
}

#[tauri::command]
pub fn toggle_pin_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<ClipItem, String> {
    let updated = state.db.toggle_pin(&id)?;
    let _ = app.emit("clips-updated", ());
    Ok(updated)
}

#[tauri::command]
pub fn update_clip_content(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    content: String,
) -> Result<ClipItem, String> {
    let updated = state.db.update_clip_text(&id, &content)?;
    let _ = app.emit("clips-updated", ());
    Ok(updated)
}

#[tauri::command]
pub fn delete_clip_item(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    state.db.delete_clip(&id)?;
    let _ = app.emit("clips-updated", ());
    Ok(())
}

#[tauri::command]
pub fn clear_unpinned_clips(app: AppHandle, state: State<'_, AppState>) -> Result<usize, String> {
    let count = state.db.clear_unpinned_history()?;
    let _ = app.emit("clips-updated", ());
    Ok(count)
}

// ---------------- Paste Stack ----------------

#[tauri::command]
pub fn get_stack_state(state: State<'_, AppState>) -> Result<StackState, String> {
    let guard = state.stack.lock().map_err(|_| "Stack lock poisoned")?;
    Ok(guard.state())
}

#[tauri::command]
pub fn set_stack_collect_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<StackState, String> {
    let st = {
        let mut guard = state.stack.lock().map_err(|_| "Stack lock poisoned")?;
        guard.set_collect_mode(enabled)
    };
    let _ = app.emit("stack-updated", &st);
    Ok(st)
}

#[tauri::command]
pub fn set_stack_order(
    app: AppHandle,
    state: State<'_, AppState>,
    order: StackOrder,
) -> Result<StackState, String> {
    let st = {
        let mut guard = state.stack.lock().map_err(|_| "Stack lock poisoned")?;
        guard.set_order(order)
    };
    let _ = app.emit("stack-updated", &st);
    Ok(st)
}

#[tauri::command]
pub fn push_clip_to_stack(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<StackState, String> {
    let clip = state
        .db
        .get_clip_by_id(&id)
        .ok_or_else(|| "未找到该剪贴板条目".to_string())?;
    let st = {
        let mut guard = state.stack.lock().map_err(|_| "Stack lock poisoned")?;
        guard.push_clip(&clip)
    };
    let _ = app.emit("stack-updated", &st);
    Ok(st)
}

#[tauri::command]
pub fn remove_stack_entry(
    app: AppHandle,
    state: State<'_, AppState>,
    entry_id: String,
) -> Result<StackState, String> {
    let st = {
        let mut guard = state.stack.lock().map_err(|_| "Stack lock poisoned")?;
        guard.remove_entry(&entry_id)
    };
    let _ = app.emit("stack-updated", &st);
    Ok(st)
}

#[tauri::command]
pub fn clear_stack(app: AppHandle, state: State<'_, AppState>) -> Result<StackState, String> {
    let st = {
        let mut guard = state.stack.lock().map_err(|_| "Stack lock poisoned")?;
        guard.clear()
    };
    let _ = app.emit("stack-updated", &st);
    Ok(st)
}

pub fn execute_pop_and_paste_stack(
    app: &AppHandle,
    state: &AppState,
    called_from_global_hotkey: bool,
) -> Result<Option<String>, String> {
    let (popped, new_state) = {
        let mut guard = state.stack.lock().map_err(|_| "Stack lock poisoned")?;
        let next = guard.pop_next();
        (next, guard.state())
    };
    let _ = app.emit("stack-updated", &new_state);

    let Some(entry) = popped else {
        return Ok(None);
    };

    if let Some(full_clip) = state.db.get_clip_by_id(&entry.clip_id) {
        write_clip_to_system_clipboard(state, &full_clip, false, None)?;
    } else {
        with_self_clipboard_write(state, || write_text_to_clipboard(&entry.content, None))?;
    }

    if called_from_global_hotkey {
        // Global hotkey triggered while user is already inside target app!
        let current_fg = get_foreground_hwnd();
        let main_hwnd = crate::main_window_hwnd();
        let target = if current_fg != 0 && current_fg != main_hwnd {
            current_fg
        } else {
            state
                .last_target_hwnd
                .load(std::sync::atomic::Ordering::SeqCst)
        };
        if let Some(win) = app.get_webview_window("main") {
            let _ = win.hide();
        }
        thread::spawn(move || {
            restore_focus_and_send_paste(target);
        });
    } else {
        let auto_paste = state.auto_paste_on_select.load(Ordering::Relaxed);
        hide_window_and_trigger_paste(app, state, auto_paste);
    }

    Ok(Some(entry.preview))
}

#[tauri::command]
pub fn paste_next_from_stack(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<String>, String> {
    execute_pop_and_paste_stack(&app, &state, false)
}

#[tauri::command]
pub fn merge_and_paste_stack(
    app: AppHandle,
    state: State<'_, AppState>,
    separator_mode: String,
    clear_after: bool,
) -> Result<String, String> {
    let (merged_opt, new_state) = {
        let mut guard = state.stack.lock().map_err(|_| "Stack lock poisoned")?;
        let m = guard.merge_all(&separator_mode, clear_after);
        (m, guard.state())
    };
    let merged = merged_opt.ok_or_else(|| "粘贴栈当前为空".to_string())?;
    let _ = app.emit("stack-updated", &new_state);

    with_self_clipboard_write(&state, || write_text_to_clipboard(&merged, None))?;

    let auto_paste = state.auto_paste_on_select.load(Ordering::Relaxed);
    hide_window_and_trigger_paste(&app, &state, auto_paste);
    Ok(merged)
}

// ---------------- Snippets ----------------

#[tauri::command]
pub fn get_snippets(
    state: State<'_, AppState>,
    search: Option<String>,
) -> Result<Vec<SnippetItem>, String> {
    state.db.list_snippets(search.as_deref())
}

#[tauri::command]
pub fn save_snippet(
    state: State<'_, AppState>,
    snippet: SnippetItem,
) -> Result<SnippetItem, String> {
    state.db.upsert_snippet(snippet)
}

#[tauri::command]
pub fn delete_snippet_item(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.delete_snippet(&id)
}

#[tauri::command]
pub fn paste_snippet(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<String, String> {
    let snip = state
        .db
        .increment_snippet_use(&id)?
        .ok_or_else(|| "未找到该常用片段".to_string())?;

    let current_clip_text = if snip.content.contains("{{clipboard}}") {
        arboard::Clipboard::new()
            .ok()
            .and_then(|mut c| c.get_text().ok())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let rendered = render_snippet_template(&snip.content, &current_clip_text);

    with_self_clipboard_write(&state, || write_text_to_clipboard(&rendered, None))?;

    let auto_paste = state.auto_paste_on_select.load(Ordering::Relaxed);
    hide_window_and_trigger_paste(&app, &state, auto_paste);
    Ok(rendered)
}

// ---------------- Rules, Settings, Stats & Sync ----------------

#[tauri::command]
pub fn get_exclusion_rules(state: State<'_, AppState>) -> Result<Vec<ExclusionRule>, String> {
    state.db.list_rules()
}

#[tauri::command]
pub fn save_exclusion_rule(
    state: State<'_, AppState>,
    rule: ExclusionRule,
) -> Result<ExclusionRule, String> {
    state.db.upsert_rule(rule)
}

#[tauri::command]
pub fn delete_exclusion_rule(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.delete_rule(&id)
}

#[tauri::command]
pub fn get_app_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    Ok(state.db.get_settings())
}

#[tauri::command]
pub fn update_app_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    let mut normalized = settings;
    normalized.hold_ctrl_v_ms = keyboard_hook::clamp_hold_ms(normalized.hold_ctrl_v_ms);
    state
        .monitoring_enabled
        .store(normalized.monitoring_enabled, Ordering::SeqCst);
    state
        .honor_privacy_flags
        .store(normalized.honor_windows_privacy_flags, Ordering::SeqCst);
    state
        .auto_paste_on_select
        .store(normalized.auto_paste_on_select, Ordering::SeqCst);
    let saved = state.db.save_settings(&normalized)?;
    let _ = register_global_shortcuts(&app, &saved);
    keyboard_hook::update_hook_config(&saved);
    let _ = app.emit("settings-updated", &saved);
    let _ = app.emit("clips-updated", ());
    Ok(saved)
}

#[tauri::command]
pub fn get_vault_statistics(state: State<'_, AppState>) -> Result<VaultStats, String> {
    Ok(state.db.get_vault_stats())
}

#[tauri::command]
pub fn run_e2ee_sync(
    app: AppHandle,
    state: State<'_, AppState>,
    folder_path: String,
    passphrase: String,
) -> Result<SyncResult, String> {
    let res = sync_pinned_and_snippets(&state.db, &folder_path, &passphrase)?;
    let updated_settings = state.db.get_settings();
    let _ = app.emit("settings-updated", &updated_settings);
    let _ = app.emit("snippets-updated", ());
    let _ = app.emit("clips-updated", ());
    Ok(res)
}

#[tauri::command]
pub fn hide_overlay(app: AppHandle) -> Result<(), String> {
    crate::cancel_quick_select_session(&app, true);
    Ok(())
}

#[tauri::command]
pub fn cancel_quick_select(app: AppHandle) -> Result<(), String> {
    crate::cancel_quick_select_session(&app, false);
    Ok(())
}

#[tauri::command]
pub fn set_prevent_blur_hide(prevent: bool) -> Result<(), String> {
    crate::set_prevent_blur_auto_hide(prevent);
    Ok(())
}

#[tauri::command]
pub fn sync_picker_index(app: AppHandle, index: usize) -> Result<(), String> {
    crate::sync_quick_select_index_from_ui(&app, index);
    Ok(())
}

#[tauri::command]
pub fn open_url_in_browser(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err("仅支持打开 http:// 或 https:// 链接".to_string());
    }
    #[cfg(windows)]
    {
        Command::new("explorer.exe")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("打开浏览器失败: {e}"))?;
    }
    Ok(())
}

/// Test/utility helper command allowing manual clip creation from UI ("新建条目")
#[tauri::command]
pub fn create_manual_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
    pin: bool,
) -> Result<ClipItem, String> {
    use sha2::{Digest, Sha256};
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("内容不能为空".to_string());
    }
    let mut hasher = Sha256::new();
    hasher.update(b"TEXT:");
    hasher.update(trimmed.as_bytes());
    let content_hash = format!("{:x}", hasher.finalize());

    let item = state
        .db
        .ingest_capture(crate::clipboard_win::RawClipboardCapture::Text {
            text: trimmed.to_string(),
            html: None,
            source_app: "clipon.exe".to_string(),
            source_title: "Clipon Manual Entry".to_string(),
            content_hash,
        })?
        .ok_or_else(|| "创建条目被排除规则拦截".to_string())?;

    let final_item = if pin && !item.is_pinned {
        state.db.toggle_pin(&item.id)?
    } else {
        item
    };
    let _ = app.emit("clips-updated", ());
    Ok(final_item)
}
