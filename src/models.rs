use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipKind {
    Text,
    Code,
    Link,
    Color,
    Image,
    Files,
}

impl ClipKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ClipKind::Text => "text",
            ClipKind::Code => "code",
            ClipKind::Link => "link",
            ClipKind::Color => "color",
            ClipKind::Image => "image",
            ClipKind::Files => "files",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "code" => ClipKind::Code,
            "link" => ClipKind::Link,
            "color" => ClipKind::Color,
            "image" => ClipKind::Image,
            "files" => ClipKind::Files,
            _ => ClipKind::Text,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorFormats {
    pub hex: String,
    pub rgb: String,
    pub hsl: String,
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntryInfo {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipItem {
    pub id: String,
    pub kind: ClipKind,
    pub content: String,
    pub preview: String,
    pub html_content: Option<String>,
    pub code_language: Option<String>,
    pub url_domain: Option<String>,
    pub color_info: Option<ColorFormats>,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    pub image_size_bytes: Option<u64>,
    pub thumbnail_data_url: Option<String>,
    pub files: Option<Vec<FileEntryInfo>>,
    pub source_app: String,
    pub source_title: String,
    pub content_hash: String,
    pub char_count: usize,
    pub is_pinned: bool,
    pub copy_count: u32,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetItem {
    pub id: String,
    pub title: String,
    pub category: String,
    pub alias: String,
    pub content: String,
    pub use_count: u32,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    AppProcess,
    ContentRegex,
}

impl RuleKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            RuleKind::AppProcess => "app_process",
            RuleKind::ContentRegex => "content_regex",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "content_regex" => RuleKind::ContentRegex,
            _ => RuleKind::AppProcess,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExclusionRule {
    pub id: String,
    pub name: String,
    pub rule_kind: RuleKind,
    pub pattern: String,
    pub enabled: bool,
    pub is_builtin: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StackOrder {
    Fifo,
    Lifo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackEntry {
    pub entry_id: String,
    pub clip_id: String,
    pub kind: ClipKind,
    pub preview: String,
    pub content: String,
    pub added_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackState {
    pub collect_mode: bool,
    pub order: StackOrder,
    pub items: Vec<StackEntry>,
}

fn default_true() -> bool {
    true
}

fn default_hold_ctrl_v_ms() -> u32 {
    240
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub shortcut_toggle: String,
    pub shortcut_stack_paste: String,
    #[serde(default = "default_true")]
    pub hold_ctrl_v_enabled: bool,
    #[serde(default = "default_hold_ctrl_v_ms")]
    pub hold_ctrl_v_ms: u32,
    #[serde(default)]
    pub release_ctrl_to_paste: bool,
    #[serde(default)]
    pub double_ctrl_enabled: bool,
    #[serde(default = "default_true")]
    pub capture_on_startup: bool,
    pub monitoring_enabled: bool,
    pub honor_windows_privacy_flags: bool,
    pub max_history_items: usize,
    pub retention_days: u32,
    pub auto_paste_on_select: bool,
    pub theme: String,
    pub sync_folder_path: String,
    pub auto_sync_pinned: bool,
    pub last_synced_at: Option<i64>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            shortcut_toggle: "Alt+Shift+V".to_string(),
            shortcut_stack_paste: "Alt+Shift+B".to_string(),
            hold_ctrl_v_enabled: true,
            hold_ctrl_v_ms: 240,
            release_ctrl_to_paste: false,
            double_ctrl_enabled: false,
            capture_on_startup: true,
            monitoring_enabled: true,
            honor_windows_privacy_flags: true,
            max_history_items: 1000,
            retention_days: 30,
            auto_paste_on_select: true,
            theme: "dark".to_string(),
            sync_folder_path: String::new(),
            auto_sync_pinned: false,
            last_synced_at: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultStats {
    pub total_clips: usize,
    pub pinned_clips: usize,
    pub snippets_count: usize,
    pub encrypted_blobs_count: usize,
    pub encryption_algorithm: String,
    pub key_protection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncResult {
    pub synced_pinned_count: usize,
    pub synced_snippets_count: usize,
    pub imported_new_count: usize,
    pub vault_file_path: String,
    pub synced_at: i64,
}
