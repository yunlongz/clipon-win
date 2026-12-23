use crate::classifier::{classify_text, make_preview};
use crate::clipboard_win::{encode_image_and_thumbnail, RawClipboardCapture};
use crate::crypto::CryptoVault;
use crate::models::{
    AppSettings, ClipItem, ClipKind, ColorFormats, ExclusionRule, FileEntryInfo, RuleKind,
    SnippetItem, VaultStats,
};
use chrono::{Local, Utc};
use regex::Regex;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use uuid::Uuid;

struct CachedClip {
    item: Arc<ClipItem>,
    search_haystack: Box<str>,
    /// Byte offset where lowercased `item.content` begins inside `search_haystack`.
    /// Exact `contains()` searches metadata + content; fuzzy subsequence matching runs ONLY on content!
    content_offset: usize,
    /// End byte offset (<= content_offset + 4096) for bounded fuzzy subsequence matching.
    fuzzy_end: usize,
    /// 128-bit exact byte-presence mask (`b & 127`) over full `search_haystack` (zero false negatives!)
    hay_byte_mask: u128,
    /// 128-bit exact byte-presence mask over content-only fuzzy slice `&search_haystack[content_offset..fuzzy_end]`
    fuzzy_byte_mask: u128,
    /// 64-bit consecutive byte-pair bloom filter over full `search_haystack` for O(1) rejection of `contains()`
    hay_bigram_mask: u64,
}

#[inline]
fn compute_byte_mask(bytes: &[u8]) -> u128 {
    let mut mask = 0u128;
    for &b in bytes {
        mask |= 1u128 << (b & 127);
    }
    mask
}

#[inline]
fn compute_bigram_mask(bytes: &[u8]) -> u64 {
    let mut mask = 0u64;
    for w in bytes.windows(2) {
        let h = ((w[0] as u32).wrapping_mul(31) ^ (w[1] as u32).wrapping_mul(17)) & 63;
        mask |= 1u64 << h;
    }
    mask
}

impl CachedClip {
    fn from_item(item: ClipItem) -> Self {
        let (search_haystack, content_offset, fuzzy_end) = build_search_haystack(&item);
        let hay_bytes = search_haystack.as_bytes();
        let hay_byte_mask = compute_byte_mask(hay_bytes);
        let fuzzy_byte_mask = compute_byte_mask(&hay_bytes[content_offset..fuzzy_end]);
        let hay_bigram_mask = compute_bigram_mask(hay_bytes);
        Self {
            item: Arc::new(item),
            search_haystack: search_haystack.into_boxed_str(),
            content_offset,
            fuzzy_end,
            hay_byte_mask,
            fuzzy_byte_mask,
            hay_bigram_mask,
        }
    }

    fn refresh_search_index(&mut self) {
        let (search_haystack, content_offset, fuzzy_end) = build_search_haystack(&self.item);
        let hay_bytes = search_haystack.as_bytes();
        self.hay_byte_mask = compute_byte_mask(hay_bytes);
        self.fuzzy_byte_mask = compute_byte_mask(&hay_bytes[content_offset..fuzzy_end]);
        self.hay_bigram_mask = compute_bigram_mask(hay_bytes);
        self.search_haystack = search_haystack.into_boxed_str();
        self.content_offset = content_offset;
        self.fuzzy_end = fuzzy_end;
    }
}

fn build_search_haystack(item: &ClipItem) -> (String, usize, usize) {
    let mut hay = String::with_capacity(
        item.source_app.len()
            + item.source_title.len()
            + item.content.len().min(65536)
            + 32,
    );
    hay.push_str(&item.source_app.to_lowercase());
    hay.push('\n');
    hay.push_str(&item.source_title.to_lowercase());
    hay.push('\n');
    if let Some(lang) = &item.code_language {
        hay.push_str(&lang.to_lowercase());
        hay.push('\n');
    }
    if let Some(domain) = &item.url_domain {
        hay.push_str(&domain.to_lowercase());
        hay.push('\n');
    }
    let content_offset = hay.len();
    hay.push_str(&item.content.to_lowercase());

    let mut fuzzy_end = hay.len().min(content_offset + 4096);
    while fuzzy_end > content_offset && !hay.is_char_boundary(fuzzy_end) {
        fuzzy_end -= 1;
    }
    (hay, content_offset, fuzzy_end)
}

enum CompiledRuleMatcher {
    AppProcess {
        pattern_lower: String,
        pattern_no_exe: String,
    },
    ContentRegex(Regex),
}

struct CompiledRule {
    name: String,
    matcher: CompiledRuleMatcher,
}

pub struct AppDatabase {
    conn: Mutex<Connection>,
    vault: CryptoVault,
    blobs_dir: PathBuf,
    clips_cache: RwLock<Vec<CachedClip>>,
    clips_generation: AtomicU64,
    encrypted_blobs_count: AtomicUsize,
    rules_cache: RwLock<Vec<CompiledRule>>,
    rules_snapshot: RwLock<Vec<ExclusionRule>>,
    settings_cache: RwLock<AppSettings>,
    snippets_cache: RwLock<Vec<SnippetItem>>,
}

impl AppDatabase {
    pub fn open(app_data_dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(app_data_dir)
            .map_err(|e| format!("Failed to create app data dir: {e}"))?;
        let blobs_dir = app_data_dir.join("blobs");
        fs::create_dir_all(&blobs_dir)
            .map_err(|e| format!("Failed to create encrypted blobs dir: {e}"))?;

        let key_path = app_data_dir.join("vault.dpapi");
        let vault = CryptoVault::load_or_init(&key_path)?;

        let db_path = app_data_dir.join("clipon.sqlite3");
        let conn =
            Connection::open(&db_path).map_err(|e| format!("Failed to open SQLite DB: {e}"))?;
        // Best-effort WAL mode: succeeds on local disks, and gracefully falls back to default
        // DELETE journal mode if `%APPDATA%` is redirected to an enterprise VDI SMB network share.
        let _ = conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS clips (
                 id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 content_enc TEXT NOT NULL,
                 preview_enc TEXT NOT NULL,
                 html_enc TEXT,
                 code_language TEXT,
                 url_domain TEXT,
                 color_json TEXT,
                 image_width INTEGER,
                 image_height INTEGER,
                 image_size_bytes INTEGER,
                 thumbnail_enc TEXT,
                 files_json_enc TEXT,
                 source_app TEXT NOT NULL,
                 source_title TEXT NOT NULL,
                 content_hash TEXT NOT NULL,
                 char_count INTEGER NOT NULL,
                 is_pinned INTEGER NOT NULL DEFAULT 0,
                 copy_count INTEGER NOT NULL DEFAULT 1,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_clips_hash ON clips(content_hash);
             CREATE INDEX IF NOT EXISTS idx_clips_updated ON clips(updated_at DESC);

             CREATE TABLE IF NOT EXISTS snippets (
                 id TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 category TEXT NOT NULL,
                 alias TEXT NOT NULL,
                 content_enc TEXT NOT NULL,
                 use_count INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS exclusion_rules (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 rule_kind TEXT NOT NULL,
                 pattern TEXT NOT NULL,
                 enabled INTEGER NOT NULL DEFAULT 1,
                 is_builtin INTEGER NOT NULL DEFAULT 0
             );

             CREATE TABLE IF NOT EXISTS settings (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );",
        )
        .map_err(|e| format!("Failed to initialize SQLite schema: {e}"))?;

        let initial_blobs = fs::read_dir(&blobs_dir)
            .map(|rd| rd.flatten().count())
            .unwrap_or(0);

        let db = Self {
            conn: Mutex::new(conn),
            vault,
            blobs_dir,
            clips_cache: RwLock::new(Vec::new()),
            clips_generation: AtomicU64::new(0),
            encrypted_blobs_count: AtomicUsize::new(initial_blobs),
            rules_cache: RwLock::new(Vec::new()),
            rules_snapshot: RwLock::new(Vec::new()),
            settings_cache: RwLock::new(AppSettings::default()),
            snippets_cache: RwLock::new(Vec::new()),
        };

        db.seed_defaults()?;
        db.reload_clips_cache()?;
        db.reload_rules_cache()?;
        db.reload_settings_cache();
        db.reload_snippets_cache()?;
        Ok(db)
    }

    pub fn vault(&self) -> &CryptoVault {
        &self.vault
    }

    fn seed_defaults(&self) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;

        let rule_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM exclusion_rules", [], |r| r.get(0))
            .unwrap_or(0);
        if rule_count == 0 {
            let defaults = [
                ("1Password 密码管理器", RuleKind::AppProcess, "1Password.exe", true),
                ("Bitwarden 密码管理器", RuleKind::AppProcess, "Bitwarden.exe", true),
                ("KeePassXC 密码管理器", RuleKind::AppProcess, "KeePassXC.exe", true),
                ("KeePass 密码管理器", RuleKind::AppProcess, "KeePass.exe", true),
                ("Enpass 密码管理器", RuleKind::AppProcess, "Enpass.exe", true),
                (
                    "PEM 私钥块自动忽略",
                    RuleKind::ContentRegex,
                    r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----",
                    true,
                ),
            ];
            for (name, kind, pat, enabled) in defaults {
                let _ = conn.execute(
                    "INSERT INTO exclusion_rules (id, name, rule_kind, pattern, enabled, is_builtin)
                     VALUES (?1, ?2, ?3, ?4, ?5, 1)",
                    params![
                        Uuid::new_v4().to_string(),
                        name,
                        kind.as_str(),
                        pat,
                        if enabled { 1 } else { 0 }
                    ],
                );
            }
        }

        let snip_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM snippets", [], |r| r.get(0))
            .unwrap_or(0);
        if snip_count == 0 {
            // Deterministic starter IDs & baseline timestamp prevent cross-device E2EE sync
            // from duplicating built-in starter templates (/daily, /commit, /review)!
            const BUILTIN_SNIPPET_TS: i64 = 1_700_000_000_000;
            let starter_snippets = [
                (
                    "builtin-snippet-daily",
                    "日报时间戳抬头",
                    "办公效率",
                    "/daily",
                    "【工作进展 - {{date}}】\n1. 今日完成：\n2. 明日计划：\n3. 风险与协同：",
                ),
                (
                    "builtin-snippet-commit",
                    "标准 Git Commit 模板",
                    "开发代码",
                    "/commit",
                    "feat(scope): 简述变更内容\n\n- 变更背景：\n- 验证方式：",
                ),
                (
                    "builtin-snippet-review",
                    "带剪贴板引用的 AI 审阅指令",
                    "AI Prompt",
                    "/review",
                    "请帮我审阅以下代码或文本，指出潜在边界问题并给出改进方案：\n\n```\n{{clipboard}}\n```",
                ),
            ];
            for (id, title, cat, alias, body) in starter_snippets {
                if let Ok(enc) = self.vault.encrypt_str(body) {
                    let _ = conn.execute(
                        "INSERT INTO snippets (id, title, category, alias, content_enc, use_count, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?6)",
                        params![id, title, cat, alias, enc, BUILTIN_SNIPPET_TS],
                    );
                }
            }
        }
        Ok(())
    }

    pub fn reload_clips_cache(&self) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, content_enc, preview_enc, html_enc, code_language, url_domain,
                        color_json, image_width, image_height, image_size_bytes, thumbnail_enc,
                        files_json_enc, source_app, source_title, content_hash, char_count,
                        is_pinned, copy_count, created_at, updated_at
                 FROM clips
                 ORDER BY updated_at DESC",
            )
            .map_err(|e| format!("Failed to query clips: {e}"))?;

        let rows = stmt
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let kind_str: String = row.get(1)?;
                let content_enc: String = row.get(2)?;
                let preview_enc: String = row.get(3)?;
                let html_enc: Option<String> = row.get(4)?;
                let code_language: Option<String> = row.get(5)?;
                let url_domain: Option<String> = row.get(6)?;
                let color_json: Option<String> = row.get(7)?;
                let image_width: Option<u32> = row.get(8)?;
                let image_height: Option<u32> = row.get(9)?;
                let image_size_bytes: Option<u64> = row.get(10)?;
                let thumbnail_enc: Option<String> = row.get(11)?;
                let files_json_enc: Option<String> = row.get(12)?;
                let source_app: String = row.get(13)?;
                let source_title: String = row.get(14)?;
                let content_hash: String = row.get(15)?;
                let char_count: usize = row.get::<_, i64>(16)? as usize;
                let is_pinned: bool = row.get::<_, i64>(17)? != 0;
                let copy_count: u32 = row.get(18)?;
                let created_at: i64 = row.get(19)?;
                let updated_at: i64 = row.get(20)?;

                Ok((
                    id,
                    kind_str,
                    content_enc,
                    preview_enc,
                    html_enc,
                    code_language,
                    url_domain,
                    color_json,
                    image_width,
                    image_height,
                    image_size_bytes,
                    thumbnail_enc,
                    files_json_enc,
                    source_app,
                    source_title,
                    content_hash,
                    char_count,
                    is_pinned,
                    copy_count,
                    created_at,
                    updated_at,
                ))
            })
            .map_err(|e| format!("Query map failed: {e}"))?;

        let mut list = Vec::new();
        for r in rows.flatten() {
            let (
                id,
                kind_str,
                content_enc,
                preview_enc,
                html_enc,
                code_language,
                url_domain,
                color_json,
                image_width,
                image_height,
                image_size_bytes,
                thumbnail_enc,
                files_json_enc,
                source_app,
                source_title,
                content_hash,
                char_count,
                is_pinned,
                copy_count,
                created_at,
                updated_at,
            ) = r;

            let content = match self.vault.decrypt_str(&content_enc) {
                Ok(c) => c,
                Err(_) => continue,
            };
            let preview = self
                .vault
                .decrypt_str(&preview_enc)
                .unwrap_or_else(|_| make_preview(&content, 140));
            let html_content = html_enc.and_then(|e| self.vault.decrypt_str(&e).ok());
            let color_info: Option<ColorFormats> =
                color_json.and_then(|j| serde_json::from_str(&j).ok());
            let thumbnail_data_url = thumbnail_enc.and_then(|e| self.vault.decrypt_str(&e).ok());
            let files: Option<Vec<FileEntryInfo>> = files_json_enc
                .and_then(|e| self.vault.decrypt_str(&e).ok())
                .and_then(|j| serde_json::from_str(&j).ok());

            list.push(CachedClip::from_item(ClipItem {
                id,
                kind: ClipKind::from_str(&kind_str),
                content,
                preview,
                html_content,
                code_language,
                url_domain,
                color_info,
                image_width,
                image_height,
                image_size_bytes,
                thumbnail_data_url,
                files,
                source_app,
                source_title,
                content_hash,
                char_count,
                is_pinned,
                copy_count,
                created_at,
                updated_at,
            }));
        }

        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache write lock poisoned")?;
        *cache = list;
        Ok(())
    }

    fn reload_settings_cache(&self) {
        let loaded = {
            let Ok(conn) = self.conn.lock() else {
                return;
            };
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value FROM settings WHERE key = 'app_settings'",
                    [],
                    |r| r.get(0),
                )
                .ok();
            raw.and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        };
        if let Ok(mut guard) = self.settings_cache.write() {
            *guard = loaded;
        }
    }

    fn load_rules_from_sqlite(&self) -> Result<Vec<ExclusionRule>, String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, rule_kind, pattern, enabled, is_builtin
                 FROM exclusion_rules
                 ORDER BY is_builtin DESC, name ASC",
            )
            .map_err(|e| format!("List rules error: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ExclusionRule {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    rule_kind: RuleKind::from_str(&r.get::<_, String>(2)?),
                    pattern: r.get(3)?,
                    enabled: r.get::<_, i64>(4)? != 0,
                    is_builtin: r.get::<_, i64>(5)? != 0,
                })
            })
            .map_err(|e| format!("Query rules error: {e}"))?;
        Ok(rows.flatten().collect())
    }

    fn reload_rules_cache(&self) -> Result<(), String> {
        let rules = self.load_rules_from_sqlite()?;
        let mut compiled = Vec::with_capacity(rules.len());
        for rule in rules.iter().filter(|r| r.enabled) {
            match rule.rule_kind {
                RuleKind::AppProcess => {
                    let pattern_lower = rule.pattern.trim().to_lowercase();
                    if !pattern_lower.is_empty() {
                        let pattern_no_exe = pattern_lower.trim_end_matches(".exe").to_string();
                        compiled.push(CompiledRule {
                            name: rule.name.clone(),
                            matcher: CompiledRuleMatcher::AppProcess {
                                pattern_lower,
                                pattern_no_exe,
                            },
                        });
                    }
                }
                RuleKind::ContentRegex => {
                    if let Ok(re) = Regex::new(&rule.pattern) {
                        compiled.push(CompiledRule {
                            name: rule.name.clone(),
                            matcher: CompiledRuleMatcher::ContentRegex(re),
                        });
                    }
                }
            }
        }
        {
            let mut snap = self
                .rules_snapshot
                .write()
                .map_err(|_| "Rules snapshot lock poisoned")?;
            *snap = rules;
        }
        let mut guard = self
            .rules_cache
            .write()
            .map_err(|_| "Rules cache lock poisoned")?;
        *guard = compiled;
        Ok(())
    }

    fn reload_snippets_cache(&self) -> Result<(), String> {
        let rows_data: Vec<(String, String, String, String, String, u32, i64, i64)> = {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            let mut stmt = conn
                .prepare(
                    "SELECT id, title, category, alias, content_enc, use_count, created_at, updated_at
                     FROM snippets
                     ORDER BY updated_at DESC",
                )
                .map_err(|e| format!("Prepare snippets error: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, u32>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                    ))
                })
                .map_err(|e| format!("Query snippets error: {e}"))?;
            rows.flatten().collect()
        };

        let mut list = Vec::with_capacity(rows_data.len());
        for (id, title, category, alias, content_enc, use_count, created_at, updated_at) in
            rows_data
        {
            let Ok(content) = self.vault.decrypt_str(&content_enc) else {
                continue;
            };
            list.push(SnippetItem {
                id,
                title,
                category,
                alias,
                content,
                use_count,
                created_at,
                updated_at,
            });
        }
        let mut guard = self
            .snippets_cache
            .write()
            .map_err(|_| "Snippets cache lock poisoned")?;
        *guard = list;
        Ok(())
    }

    pub fn get_settings(&self) -> AppSettings {
        self.settings_cache
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn update_settings_memory_only(&self, settings: &AppSettings) {
        if let Ok(mut guard) = self.settings_cache.write() {
            *guard = settings.clone();
        }
    }

    pub fn persist_settings_and_retention(
        &self,
        settings: &AppSettings,
        run_retention: bool,
    ) -> Result<usize, String> {
        let json =
            serde_json::to_string(settings).map_err(|e| format!("Serialize settings error: {e}"))?;
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('app_settings', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![json],
            )
            .map_err(|e| format!("Save settings failed: {e}"))?;
        }
        if run_retention {
            self.enforce_retention(settings.max_history_items, settings.retention_days)
        } else {
            Ok(0)
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<AppSettings, String> {
        self.persist_settings_and_retention(settings, true)?;
        self.update_settings_memory_only(settings);
        Ok(settings.clone())
    }

    /// Lock-free / SQLite-free in-memory rules snapshot for instant UI rendering.
    pub fn list_rules(&self) -> Result<Vec<ExclusionRule>, String> {
        self.rules_snapshot
            .read()
            .map(|g| g.clone())
            .map_err(|_| "Rules snapshot lock poisoned".to_string())
    }

    pub fn upsert_rule(&self, mut rule: ExclusionRule) -> Result<ExclusionRule, String> {
        rule.name = rule.name.trim().to_string();
        if rule.pattern.trim().is_empty() {
            return Err("规则匹配模式不能为空".to_string());
        }
        // Preserve ContentRegex patterns verbatim (trimming could break e.g. trailing escaped space `\ `),
        // while trimming AppProcess names before validation/storage so stored == returned == compiled!
        match rule.rule_kind {
            RuleKind::ContentRegex => {
                Regex::new(&rule.pattern).map_err(|e| format!("正则表达式语法无效: {e}"))?;
            }
            RuleKind::AppProcess => {
                rule.pattern = rule.pattern.trim().to_string();
            }
        }
        if rule.id.trim().is_empty() {
            rule.id = Uuid::new_v4().to_string();
        }
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute(
                "INSERT INTO exclusion_rules (id, name, rule_kind, pattern, enabled, is_builtin)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                   name = excluded.name,
                   rule_kind = excluded.rule_kind,
                   pattern = excluded.pattern,
                   enabled = excluded.enabled",
                params![
                    rule.id,
                    rule.name,
                    rule.rule_kind.as_str(),
                    rule.pattern,
                    if rule.enabled { 1 } else { 0 },
                    if rule.is_builtin { 1 } else { 0 },
                ],
            )
            .map_err(|e| format!("Save rule error: {e}"))?;
        }
        self.reload_rules_cache()?;
        Ok(rule)
    }

    pub fn delete_rule(&self, id: &str) -> Result<(), String> {
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute("DELETE FROM exclusion_rules WHERE id = ?1", params![id])
                .map_err(|e| format!("Delete rule error: {e}"))?;
        }
        let _ = self.reload_rules_cache();
        Ok(())
    }

    pub fn check_rule_exclusion(
        &self,
        source_app: &str,
        text_content: Option<&str>,
    ) -> Option<String> {
        let rules = self.rules_cache.read().ok()?;
        let src_lower = source_app.to_lowercase();
        let src_no_exe = src_lower.trim_end_matches(".exe");
        for rule in rules.iter() {
            match &rule.matcher {
                CompiledRuleMatcher::AppProcess {
                    pattern_lower,
                    pattern_no_exe,
                } => {
                    if src_lower == *pattern_lower || src_no_exe == pattern_no_exe.as_str() {
                        return Some(format!("App rule: {}", rule.name));
                    }
                }
                CompiledRuleMatcher::ContentRegex(re) => {
                    if let Some(txt) = text_content {
                        if re.is_match(txt) {
                            return Some(format!("Regex rule: {}", rule.name));
                        }
                    }
                }
            }
        }
        None
    }

    pub fn ingest_capture(&self, capture: RawClipboardCapture) -> Result<Option<ClipItem>, String> {
        let now = Utc::now().timestamp_millis();

        match capture {
            RawClipboardCapture::PrivacyExcluded { .. } => Ok(None),

            RawClipboardCapture::Text {
                text,
                html,
                source_app,
                source_title,
                content_hash,
            } => {
                if self
                    .check_rule_exclusion(&source_app, Some(&text))
                    .is_some()
                {
                    return Ok(None);
                }
                if let Some(existing) = self.bump_if_duplicate(
                    &content_hash,
                    &source_app,
                    &source_title,
                    now,
                    html.as_deref(),
                    None,
                )? {
                    return Ok(Some(existing));
                }

                let cls = classify_text(&text);
                let preview = make_preview(&text, 160);
                let char_count = text.chars().count();
                let item = ClipItem {
                    id: Uuid::new_v4().to_string(),
                    kind: cls.kind,
                    content: text,
                    preview,
                    html_content: html,
                    code_language: cls.code_language,
                    url_domain: cls.url_domain,
                    color_info: cls.color_info,
                    image_width: None,
                    image_height: None,
                    image_size_bytes: None,
                    thumbnail_data_url: None,
                    files: None,
                    source_app,
                    source_title,
                    content_hash,
                    char_count,
                    is_pinned: false,
                    copy_count: 1,
                    created_at: now,
                    updated_at: now,
                };
                self.insert_clip_item(&item, None)?;
                Ok(Some(item))
            }

            RawClipboardCapture::Files {
                files,
                source_app,
                source_title,
                content_hash,
            } => {
                if self.check_rule_exclusion(&source_app, None).is_some() {
                    return Ok(None);
                }
                if let Some(existing) = self.bump_if_duplicate(
                    &content_hash,
                    &source_app,
                    &source_title,
                    now,
                    None,
                    Some(&files),
                )? {
                    return Ok(Some(existing));
                }
                let joined_paths = files
                    .iter()
                    .map(|f| f.path.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let preview = if files.len() == 1 {
                    files[0].name.clone()
                } else {
                    format!("{} 个文件: {} 等", files.len(), files[0].name)
                };
                let char_count = files.len();
                let item = ClipItem {
                    id: Uuid::new_v4().to_string(),
                    kind: ClipKind::Files,
                    content: joined_paths,
                    preview,
                    html_content: None,
                    code_language: None,
                    url_domain: None,
                    color_info: None,
                    image_width: None,
                    image_height: None,
                    image_size_bytes: None,
                    thumbnail_data_url: None,
                    files: Some(files),
                    source_app,
                    source_title,
                    content_hash,
                    char_count,
                    is_pinned: false,
                    copy_count: 1,
                    created_at: now,
                    updated_at: now,
                };
                self.insert_clip_item(&item, None)?;
                Ok(Some(item))
            }

            RawClipboardCapture::ImageRaw {
                rgba_bytes,
                width,
                height,
                source_app,
                source_title,
                content_hash,
            } => {
                if self.check_rule_exclusion(&source_app, None).is_some() {
                    return Ok(None);
                }
                if let Some(existing) = self.bump_if_duplicate(
                    &content_hash,
                    &source_app,
                    &source_title,
                    now,
                    None,
                    None,
                )? {
                    return Ok(Some(existing));
                }
                let Some((png_bytes, thumbnail_data_url)) =
                    encode_image_and_thumbnail(rgba_bytes, width, height)
                else {
                    return Ok(None);
                };
                let size_bytes = png_bytes.len() as u64;
                let label = format!("图片 ({width} × {height})");
                let item = ClipItem {
                    id: Uuid::new_v4().to_string(),
                    kind: ClipKind::Image,
                    content: label.clone(),
                    preview: label,
                    html_content: None,
                    code_language: None,
                    url_domain: None,
                    color_info: None,
                    image_width: Some(width),
                    image_height: Some(height),
                    image_size_bytes: Some(size_bytes),
                    thumbnail_data_url: Some(thumbnail_data_url),
                    files: None,
                    source_app,
                    source_title,
                    content_hash,
                    char_count: 0,
                    is_pinned: false,
                    copy_count: 1,
                    created_at: now,
                    updated_at: now,
                };
                self.insert_clip_item(&item, Some(&png_bytes))?;
                Ok(Some(item))
            }

            RawClipboardCapture::Image {
                png_bytes,
                thumbnail_data_url,
                width,
                height,
                source_app,
                source_title,
                content_hash,
            } => {
                if self.check_rule_exclusion(&source_app, None).is_some() {
                    return Ok(None);
                }
                if let Some(existing) = self.bump_if_duplicate(
                    &content_hash,
                    &source_app,
                    &source_title,
                    now,
                    None,
                    None,
                )? {
                    return Ok(Some(existing));
                }
                let size_bytes = png_bytes.len() as u64;
                let label = format!("图片 ({width} × {height})");
                let item = ClipItem {
                    id: Uuid::new_v4().to_string(),
                    kind: ClipKind::Image,
                    content: label.clone(),
                    preview: label,
                    html_content: None,
                    code_language: None,
                    url_domain: None,
                    color_info: None,
                    image_width: Some(width),
                    image_height: Some(height),
                    image_size_bytes: Some(size_bytes),
                    thumbnail_data_url: Some(thumbnail_data_url),
                    files: None,
                    source_app,
                    source_title,
                    content_hash,
                    char_count: 0,
                    is_pinned: false,
                    copy_count: 1,
                    created_at: now,
                    updated_at: now,
                };
                self.insert_clip_item(&item, Some(&png_bytes))?;
                Ok(Some(item))
            }
        }
    }

    fn bump_if_duplicate(
        &self,
        content_hash: &str,
        source_app: &str,
        source_title: &str,
        now: i64,
        new_html: Option<&str>,
        new_files: Option<&[FileEntryInfo]>,
    ) -> Result<Option<ClipItem>, String> {
        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        let Some(pos) = cache
            .iter()
            .position(|c| c.item.content_hash == content_hash)
        else {
            return Ok(None);
        };

        // Prepare updated metadata & encrypted columns BEFORE mutating or removing from `clips_cache`
        // so any SQLite error (e.g. SQLITE_BUSY) leaves the existing cached clip completely intact!
        let existing = &cache[pos].item;
        let next_copy_count = existing.copy_count + 1;
        let next_source_app = if !source_app.is_empty() && source_app != "Windows" {
            source_app.to_string()
        } else {
            existing.source_app.clone()
        };
        let next_source_title = if !source_title.is_empty() {
            source_title.to_string()
        } else {
            existing.source_title.clone()
        };
        let meta_changed =
            next_source_app != existing.source_app || next_source_title != existing.source_title;

        let updated_html_enc = if let Some(h) = new_html {
            if existing.html_content.as_deref() != Some(h) {
                Some(self.vault.encrypt_str(h)?)
            } else {
                None
            }
        } else {
            None
        };
        let updated_files_enc = if let Some(files) = new_files {
            let j = serde_json::to_string(files).unwrap_or_default();
            Some(self.vault.encrypt_str(&j)?)
        } else {
            None
        };
        let target_id = existing.id.clone();

        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute(
                "UPDATE clips SET
                    copy_count = ?1,
                    updated_at = ?2,
                    source_app = ?3,
                    source_title = ?4,
                    html_enc = COALESCE(?5, html_enc),
                    files_json_enc = COALESCE(?6, files_json_enc)
                 WHERE id = ?7",
                params![
                    next_copy_count,
                    now,
                    next_source_app,
                    next_source_title,
                    updated_html_enc,
                    updated_files_enc,
                    target_id
                ],
            )
            .map_err(|e| format!("Update duplicate clip error: {e}"))?;
        }

        // SQLite write succeeded — now safely apply the update to `clips_cache`!
        let mut entry = cache.remove(pos);
        {
            let item_mut = Arc::make_mut(&mut entry.item);
            item_mut.copy_count = next_copy_count;
            item_mut.updated_at = now;
            item_mut.source_app = next_source_app;
            item_mut.source_title = next_source_title;
            if let Some(h) = new_html {
                if item_mut.html_content.as_deref() != Some(h) {
                    item_mut.html_content = Some(h.to_string());
                }
            }
            if let Some(files) = new_files {
                item_mut.files = Some(files.to_vec());
            }
        }
        if meta_changed {
            entry.refresh_search_index();
        }
        let out = (*entry.item).clone();
        let insert_at = cache.partition_point(|c| c.item.updated_at > entry.item.updated_at);
        cache.insert(insert_at, entry);
        self.clips_generation.fetch_add(1, Ordering::Release);
        Ok(Some(out))
    }

    pub fn insert_clip_item(
        &self,
        item: &ClipItem,
        raw_image_png: Option<&[u8]>,
    ) -> Result<(), String> {
        if let Some(png) = raw_image_png {
            let enc_blob = self.vault.encrypt_bytes(png)?;
            let blob_path = self.blobs_dir.join(format!("{}.png.enc", item.id));
            let existed = blob_path.exists();
            fs::write(blob_path, enc_blob)
                .map_err(|e| format!("Failed to write encrypted image blob: {e}"))?;
            if !existed {
                self.encrypted_blobs_count.fetch_add(1, Ordering::Relaxed);
            }
        }

        let content_enc = self.vault.encrypt_str(&item.content)?;
        let preview_enc = self.vault.encrypt_str(&item.preview)?;
        let html_enc = match &item.html_content {
            Some(h) => Some(self.vault.encrypt_str(h)?),
            None => None,
        };
        let color_json = item
            .color_info
            .as_ref()
            .and_then(|c| serde_json::to_string(c).ok());
        let thumbnail_enc = match &item.thumbnail_data_url {
            Some(t) => Some(self.vault.encrypt_str(t)?),
            None => None,
        };
        let files_json_enc = match &item.files {
            Some(f) => {
                let j = serde_json::to_string(f).unwrap_or_default();
                Some(self.vault.encrypt_str(&j)?)
            }
            None => None,
        };

        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute(
                "INSERT INTO clips (
                    id, kind, content_enc, preview_enc, html_enc, code_language, url_domain,
                    color_json, image_width, image_height, image_size_bytes, thumbnail_enc,
                    files_json_enc, source_app, source_title, content_hash, char_count,
                    is_pinned, copy_count, created_at, updated_at
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16, ?17,
                    ?18, ?19, ?20, ?21
                 )
                 ON CONFLICT(id) DO UPDATE SET
                    kind = excluded.kind,
                    content_enc = excluded.content_enc,
                    preview_enc = excluded.preview_enc,
                    html_enc = excluded.html_enc,
                    code_language = excluded.code_language,
                    url_domain = excluded.url_domain,
                    color_json = excluded.color_json,
                    image_width = excluded.image_width,
                    image_height = excluded.image_height,
                    image_size_bytes = excluded.image_size_bytes,
                    thumbnail_enc = excluded.thumbnail_enc,
                    files_json_enc = excluded.files_json_enc,
                    source_app = excluded.source_app,
                    source_title = excluded.source_title,
                    content_hash = excluded.content_hash,
                    char_count = excluded.char_count,
                    is_pinned = excluded.is_pinned,
                    copy_count = excluded.copy_count,
                    updated_at = excluded.updated_at
                 WHERE excluded.updated_at >= clips.updated_at",
                params![
                    item.id,
                    item.kind.as_str(),
                    content_enc,
                    preview_enc,
                    html_enc,
                    item.code_language,
                    item.url_domain,
                    color_json,
                    item.image_width,
                    item.image_height,
                    item.image_size_bytes,
                    thumbnail_enc,
                    files_json_enc,
                    item.source_app,
                    item.source_title,
                    item.content_hash,
                    item.char_count as i64,
                    if item.is_pinned { 1 } else { 0 },
                    item.copy_count,
                    item.created_at,
                    item.updated_at,
                ],
            )
            .map_err(|e| format!("Insert clip SQL error: {e}"))?;
        }

        {
            let mut cache = self
                .clips_cache
                .write()
                .map_err(|_| "Clips cache lock poisoned")?;
            let skip_stale = cache
                .iter()
                .find(|c| c.item.id == item.id)
                .map(|c| c.item.updated_at > item.updated_at)
                .unwrap_or(false);
            if !skip_stale {
                cache.retain(|c| c.item.id != item.id);
                let cached = CachedClip::from_item(item.clone());
                let pos = cache.partition_point(|c| c.item.updated_at > cached.item.updated_at);
                cache.insert(pos, cached);
                self.clips_generation.fetch_add(1, Ordering::Release);
            }
        }

        let settings = self.get_settings();
        let _ = self.enforce_retention(settings.max_history_items, settings.retention_days);
        Ok(())
    }

    pub fn read_decrypted_image_png(&self, clip_id: &str) -> Result<Vec<u8>, String> {
        let blob_path = self.blobs_dir.join(format!("{clip_id}.png.enc"));
        let enc =
            fs::read(&blob_path).map_err(|e| format!("Encrypted image blob not found: {e}"))?;
        self.vault.decrypt_bytes(&enc)
    }

    #[inline]
    pub fn clips_generation(&self) -> u64 {
        self.clips_generation.load(Ordering::Acquire)
    }

    /// Zero-copy hot-path query returning shared `Arc<ClipItem>` references without cloning
    /// multi-KB content/HTML/thumbnail strings, and using stack buffers for ASCII queries.
    pub fn query_clip_refs(
        &self,
        search: Option<&str>,
        category: Option<&str>,
        limit: usize,
    ) -> Result<Vec<Arc<ClipItem>>, String> {
        let cache = self
            .clips_cache
            .read()
            .map_err(|_| "Clips cache read lock poisoned")?;

        let raw_q = search.unwrap_or("").trim();
        let mut ascii_buf = [0u8; 256];
        let owned_q: String;
        let q_str: &str = if raw_q.is_empty() {
            ""
        } else if raw_q.is_ascii() && raw_q.len() <= ascii_buf.len() {
            for (dst, &src) in ascii_buf.iter_mut().zip(raw_q.as_bytes()) {
                *dst = src.to_ascii_lowercase();
            }
            // SAFETY: input was verified ASCII and ASCII lowercase preserves valid UTF-8.
            unsafe { std::str::from_utf8_unchecked(&ascii_buf[..raw_q.len()]) }
        } else {
            owned_q = raw_q.to_lowercase();
            owned_q.as_str()
        };

        let mut stack_terms: [(&str, u128, u64); 8] = [("", 0, 0); 8];
        let mut stack_len = 0usize;
        let mut heap_terms: Vec<(&str, u128, u64)> = Vec::new();
        let mut combined_byte_mask = 0u128;

        if !q_str.is_empty() {
            for term in q_str.split_whitespace() {
                if term.is_empty() {
                    continue;
                }
                let b = term.as_bytes();
                let bm = compute_byte_mask(b);
                let bg = compute_bigram_mask(b);
                combined_byte_mask |= bm;
                if heap_terms.is_empty() && stack_len < stack_terms.len() {
                    stack_terms[stack_len] = (term, bm, bg);
                    stack_len += 1;
                } else {
                    if heap_terms.is_empty() {
                        heap_terms.extend_from_slice(&stack_terms[..stack_len]);
                    }
                    heap_terms.push((term, bm, bg));
                }
            }
        }
        let term_specs: &[(&str, u128, u64)] = if !heap_terms.is_empty() {
            &heap_terms
        } else {
            &stack_terms[..stack_len]
        };

        #[derive(Clone, Copy)]
        enum CatMode {
            All,
            Pinned,
            Kind(ClipKind),
        }
        let cat_mode = match category.unwrap_or("all") {
            "" | "all" | "ALL" => CatMode::All,
            "pinned" | "PINNED" => CatMode::Pinned,
            "text" | "TEXT" => CatMode::Kind(ClipKind::Text),
            "code" | "CODE" => CatMode::Kind(ClipKind::Code),
            "link" | "LINK" => CatMode::Kind(ClipKind::Link),
            "color" | "COLOR" => CatMode::Kind(ClipKind::Color),
            "image" | "IMAGE" => CatMode::Kind(ClipKind::Image),
            "files" | "FILES" => CatMode::Kind(ClipKind::Files),
            other => match other.to_ascii_lowercase().as_str() {
                "all" | "" => CatMode::All,
                "pinned" => CatMode::Pinned,
                "text" => CatMode::Kind(ClipKind::Text),
                "code" => CatMode::Kind(ClipKind::Code),
                "link" => CatMode::Kind(ClipKind::Link),
                "color" => CatMode::Kind(ClipKind::Color),
                "image" => CatMode::Kind(ClipKind::Image),
                "files" => CatMode::Kind(ClipKind::Files),
                _ => CatMode::All,
            },
        };

        let mut filtered = Vec::with_capacity(limit.min(cache.len()));
        for entry in cache.iter() {
            let item = &entry.item;
            let cat_ok = match cat_mode {
                CatMode::All => true,
                CatMode::Pinned => item.is_pinned,
                CatMode::Kind(k) => item.kind == k,
            };
            if !cat_ok {
                continue;
            }
            if !term_specs.is_empty() {
                // O(1) register-only rejection: if any required byte is absent from haystack, impossible to match!
                if (entry.hay_byte_mask & combined_byte_mask) != combined_byte_mask {
                    continue;
                }
                let hay: &str = &entry.search_haystack;
                let fuzzy_slice = &hay[entry.content_offset..entry.fuzzy_end];
                let matched = term_specs.iter().all(|&(term, t_bytes, t_bigrams)| {
                    let exact_hit = (entry.hay_bigram_mask & t_bigrams) == t_bigrams
                        && hay.contains(term);
                    if exact_hit {
                        return true;
                    }
                    (entry.fuzzy_byte_mask & t_bytes) == t_bytes
                        && fuzzy_subsequence_match(term, fuzzy_slice)
                });
                if !matched {
                    continue;
                }
            }
            filtered.push(Arc::clone(&entry.item));
            if filtered.len() >= limit {
                break;
            }
        }

        Ok(filtered)
    }

    pub fn query_clips(
        &self,
        search: Option<&str>,
        category: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ClipItem>, String> {
        let refs = self.query_clip_refs(search, category, limit)?;
        Ok(refs.into_iter().map(|a| (*a).clone()).collect())
    }

    pub fn get_clip_arc_by_id(&self, id: &str) -> Option<Arc<ClipItem>> {
        self.clips_cache
            .read()
            .ok()?
            .iter()
            .find(|c| c.item.id == id)
            .map(|c| Arc::clone(&c.item))
    }

    pub fn get_clip_by_id(&self, id: &str) -> Option<ClipItem> {
        self.get_clip_arc_by_id(id).map(|a| (*a).clone())
    }

    pub fn list_pinned_clips(&self) -> Vec<ClipItem> {
        self.clips_cache
            .read()
            .map(|c| {
                c.iter()
                    .filter(|e| e.item.is_pinned)
                    .map(|e| (*e.item).clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn toggle_pin(&self, id: &str) -> Result<ClipItem, String> {
        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        let pos = cache
            .iter()
            .position(|c| c.item.id == id)
            .ok_or_else(|| "Clip not found".to_string())?;
        let next_pinned = !cache[pos].item.is_pinned;
        // Persist to SQLite FIRST so a transient DB lock error never desyncs `clips_cache`!
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute(
                "UPDATE clips SET is_pinned = ?1 WHERE id = ?2",
                params![if next_pinned { 1 } else { 0 }, id],
            )
            .map_err(|e| format!("Toggle pin error: {e}"))?;
        }
        let item_mut = Arc::make_mut(&mut cache[pos].item);
        item_mut.is_pinned = next_pinned;
        let updated = item_mut.clone();
        self.clips_generation.fetch_add(1, Ordering::Release);
        Ok(updated)
    }

    pub fn update_clip_text(&self, id: &str, new_text: &str) -> Result<ClipItem, String> {
        let now = Utc::now().timestamp_millis();
        let cls = classify_text(new_text);
        let preview = make_preview(new_text, 160);
        let content_enc = self.vault.encrypt_str(new_text)?;
        let preview_enc = self.vault.encrypt_str(&preview)?;
        let color_json = cls
            .color_info
            .as_ref()
            .and_then(|c| serde_json::to_string(c).ok());

        // Recompute SHA-256 content_hash and drop stale HTML so editing rich text or code
        // never pastes old pre-edit HTML or breaks deduplication / E2EE sync!
        let mut hasher = Sha256::new();
        hasher.update(b"TEXT:");
        hasher.update(new_text.as_bytes());
        let new_hash = format!("{:x}", hasher.finalize());

        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        let pos = cache
            .iter()
            .position(|c| c.item.id == id)
            .ok_or_else(|| "Clip not found".to_string())?;

        // Detect any duplicate clip that already carries `new_hash` (e.g., minifying JSON to match an existing clip)
        let dup_ids: Vec<String> = cache
            .iter()
            .filter(|c| c.item.id != id && c.item.content_hash == new_hash)
            .map(|c| c.item.id.clone())
            .collect();
        let merged_pinned = cache[pos].item.is_pinned
            || cache
                .iter()
                .any(|c| c.item.id != id && c.item.content_hash == new_hash && c.item.is_pinned);
        let extra_copies: u32 = cache
            .iter()
            .filter(|c| c.item.id != id && c.item.content_hash == new_hash)
            .map(|c| c.item.copy_count)
            .sum();
        let merged_copy_count = cache[pos].item.copy_count.saturating_add(extra_copies);
        let new_char_count = new_text.chars().count();

        // Execute SQLite transaction FIRST — never remove or mutate `clips_cache` before persistence succeeds!
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            let exec_res: Result<(), String> = if dup_ids.is_empty() {
                conn.execute(
                    "UPDATE clips SET kind = ?1, content_enc = ?2, preview_enc = ?3, html_enc = NULL,
                     code_language = ?4, url_domain = ?5, color_json = ?6, content_hash = ?7,
                     char_count = ?8, is_pinned = ?9, copy_count = ?10, updated_at = ?11 WHERE id = ?12",
                    params![
                        cls.kind.as_str(),
                        content_enc,
                        preview_enc,
                        cls.code_language,
                        cls.url_domain,
                        color_json,
                        new_hash,
                        new_char_count as i64,
                        if merged_pinned { 1 } else { 0 },
                        merged_copy_count,
                        now,
                        id
                    ],
                )
                .map(|_| ())
                .map_err(|e| format!("Update clip error: {e}"))
            } else {
                conn.execute_batch("BEGIN IMMEDIATE;")
                    .map_err(|e| format!("Update clip begin tx error: {e}"))?;
                let inner: Result<(), String> = (|| {
                    for dup_id in &dup_ids {
                        conn.execute("DELETE FROM clips WHERE id = ?1", params![dup_id])
                            .map_err(|e| format!("Dedup clip delete error: {e}"))?;
                    }
                    conn.execute(
                        "UPDATE clips SET kind = ?1, content_enc = ?2, preview_enc = ?3, html_enc = NULL,
                         code_language = ?4, url_domain = ?5, color_json = ?6, content_hash = ?7,
                         char_count = ?8, is_pinned = ?9, copy_count = ?10, updated_at = ?11 WHERE id = ?12",
                        params![
                            cls.kind.as_str(),
                            content_enc,
                            preview_enc,
                            cls.code_language,
                            cls.url_domain,
                            color_json,
                            new_hash,
                            new_char_count as i64,
                            if merged_pinned { 1 } else { 0 },
                            merged_copy_count,
                            now,
                            id
                        ],
                    )
                    .map_err(|e| format!("Update clip error: {e}"))?;
                    Ok(())
                })();
                match inner {
                    Ok(()) => {
                        conn.execute_batch("COMMIT;")
                            .map_err(|e| format!("Update clip commit error: {e}"))?;
                        Ok(())
                    }
                    Err(e) => {
                        let _ = conn.execute_batch("ROLLBACK;");
                        Err(e)
                    }
                }
            };
            exec_res?;
        }

        // Remove any orphaned encrypted blobs for merged duplicates
        for dup_id in &dup_ids {
            let blob_path = self.blobs_dir.join(format!("{dup_id}.png.enc"));
            if blob_path.exists() && fs::remove_file(blob_path).is_ok() {
                self.encrypted_blobs_count
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                        Some(v.saturating_sub(1))
                    })
                    .ok();
            }
        }

        // SQLite persisted cleanly -> now update `clips_cache` atomically
        let mut entry = cache.remove(pos);
        if !dup_ids.is_empty() {
            let dup_set: HashSet<&str> = dup_ids.iter().map(String::as_str).collect();
            cache.retain(|c| !dup_set.contains(c.item.id.as_str()));
        }
        let updated = {
            let item_mut = Arc::make_mut(&mut entry.item);
            item_mut.kind = cls.kind;
            item_mut.content = new_text.to_string();
            item_mut.preview = preview;
            item_mut.html_content = None;
            item_mut.code_language = cls.code_language;
            item_mut.url_domain = cls.url_domain;
            item_mut.color_info = cls.color_info;
            item_mut.content_hash = new_hash;
            item_mut.char_count = new_char_count;
            item_mut.is_pinned = merged_pinned;
            item_mut.copy_count = merged_copy_count;
            item_mut.updated_at = now;
            item_mut.clone()
        };
        entry.refresh_search_index();
        let insert_at = cache.partition_point(|c| c.item.updated_at > entry.item.updated_at);
        cache.insert(insert_at, entry);
        self.clips_generation.fetch_add(1, Ordering::Release);
        Ok(updated)
    }

    pub fn touch_clip_used(&self, id: &str) {
        let now = Utc::now().timestamp_millis();
        if let Ok(mut cache) = self.clips_cache.write() {
            if let Some(pos) = cache.iter().position(|c| c.item.id == id) {
                let db_ok = self
                    .conn
                    .lock()
                    .ok()
                    .and_then(|conn| {
                        conn.execute(
                            "UPDATE clips SET updated_at = ?1 WHERE id = ?2",
                            params![now, id],
                        )
                        .ok()
                    })
                    .is_some();
                if db_ok {
                    let mut entry = cache.remove(pos);
                    Arc::make_mut(&mut entry.item).updated_at = now;
                    let insert_at =
                        cache.partition_point(|c| c.item.updated_at > entry.item.updated_at);
                    cache.insert(insert_at, entry);
                    self.clips_generation.fetch_add(1, Ordering::Release);
                }
            }
        }
    }

    pub fn delete_clip(&self, id: &str) -> Result<(), String> {
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute("DELETE FROM clips WHERE id = ?1", params![id])
                .map_err(|e| format!("Delete clip error: {e}"))?;
        }
        let blob_path = self.blobs_dir.join(format!("{id}.png.enc"));
        if blob_path.exists() && fs::remove_file(blob_path).is_ok() {
            self.encrypted_blobs_count
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                    Some(v.saturating_sub(1))
                })
                .ok();
        }
        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        cache.retain(|c| c.item.id != id);
        self.clips_generation.fetch_add(1, Ordering::Release);
        Ok(())
    }

    pub fn clear_unpinned_history(&self) -> Result<usize, String> {
        let removed_ids: Vec<String> = {
            let cache = self
                .clips_cache
                .read()
                .map_err(|_| "Clips cache lock poisoned")?;
            cache
                .iter()
                .filter(|c| !c.item.is_pinned)
                .map(|c| c.item.id.clone())
                .collect()
        };
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute("DELETE FROM clips WHERE is_pinned = 0", [])
                .map_err(|e| format!("Clear unpinned error: {e}"))?;
        }
        for id in &removed_ids {
            let blob_path = self.blobs_dir.join(format!("{id}.png.enc"));
            if blob_path.exists() && fs::remove_file(blob_path).is_ok() {
                self.encrypted_blobs_count
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                        Some(v.saturating_sub(1))
                    })
                    .ok();
            }
        }
        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        cache.retain(|c| c.item.is_pinned);
        self.clips_generation.fetch_add(1, Ordering::Release);
        Ok(removed_ids.len())
    }

    pub fn enforce_retention(
        &self,
        max_unpinned_items: usize,
        retention_days: u32,
    ) -> Result<usize, String> {
        let cutoff_ms = if retention_days > 0 {
            Some(Utc::now().timestamp_millis() - (retention_days as i64) * 86_400_000)
        } else {
            None
        };

        let to_remove: Vec<String> = {
            let cache = self
                .clips_cache
                .read()
                .map_err(|_| "Clips cache lock poisoned")?;
            let mut unpinned_seen = 0usize;
            let mut ids = Vec::new();
            for entry in cache.iter() {
                let item = &entry.item;
                if item.is_pinned {
                    continue;
                }
                unpinned_seen += 1;
                let expired_by_count = max_unpinned_items > 0 && unpinned_seen > max_unpinned_items;
                let expired_by_age = cutoff_ms.map(|c| item.updated_at < c).unwrap_or(false);
                if expired_by_count || expired_by_age {
                    ids.push(item.id.clone());
                }
            }
            ids
        };

        if to_remove.is_empty() {
            return Ok(0);
        }

        // Batch all SQLite deletes inside a single transaction (1 fsync instead of N fsyncs!)
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute_batch("BEGIN IMMEDIATE;")
                .map_err(|e| format!("Retention begin tx failed: {e}"))?;
            let tx_res: Result<(), String> = (|| {
                let mut stmt = conn
                    .prepare_cached("DELETE FROM clips WHERE id = ?1 AND is_pinned = 0")
                    .map_err(|e| format!("Retention prepare failed: {e}"))?;
                for id in &to_remove {
                    let _ = stmt.execute(params![id]);
                }
                Ok(())
            })();
            match tx_res {
                Ok(()) => {
                    let _ = conn.execute_batch("COMMIT;");
                }
                Err(e) => {
                    let _ = conn.execute_batch("ROLLBACK;");
                    return Err(e);
                }
            }
        }

        for id in &to_remove {
            let blob_path = self.blobs_dir.join(format!("{id}.png.enc"));
            if blob_path.exists() && fs::remove_file(blob_path).is_ok() {
                self.encrypted_blobs_count
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                        Some(v.saturating_sub(1))
                    })
                    .ok();
            }
        }

        let remove_set: HashSet<&str> = to_remove.iter().map(String::as_str).collect();
        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        cache.retain(|c| !remove_set.contains(c.item.id.as_str()));
        self.clips_generation.fetch_add(1, Ordering::Release);
        Ok(to_remove.len())
    }

    // ---------------- Snippets ----------------

    pub fn list_snippets(&self, search: Option<&str>) -> Result<Vec<SnippetItem>, String> {
        let guard = self
            .snippets_cache
            .read()
            .map_err(|_| "Snippets cache lock poisoned")?;
        let q = search.unwrap_or("").trim().to_lowercase();
        if q.is_empty() {
            return Ok(guard.clone());
        }
        Ok(guard
            .iter()
            .filter(|s| {
                s.title.to_lowercase().contains(&q)
                    || s.category.to_lowercase().contains(&q)
                    || s.alias.to_lowercase().contains(&q)
                    || s.content.to_lowercase().contains(&q)
            })
            .cloned()
            .collect())
    }

    fn save_snippet_internal(
        &self,
        mut snippet: SnippetItem,
        preserve_timestamp: bool,
    ) -> Result<SnippetItem, String> {
        if snippet.title.trim().is_empty() || snippet.content.trim().is_empty() {
            return Err("片段标题与正文不能为空".to_string());
        }
        let now = Utc::now().timestamp_millis();
        if snippet.id.trim().is_empty() {
            snippet.id = Uuid::new_v4().to_string();
            snippet.created_at = now;
        }
        snippet.title = snippet.title.trim().to_string();
        snippet.category = if snippet.category.trim().is_empty() {
            "默认".to_string()
        } else {
            snippet.category.trim().to_string()
        };
        snippet.alias = snippet.alias.trim().to_string();
        if !preserve_timestamp || snippet.updated_at <= 0 {
            snippet.updated_at = now;
        }
        if snippet.created_at <= 0 {
            snippet.created_at = snippet.updated_at;
        }

        let content_enc = self.vault.encrypt_str(&snippet.content)?;
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute(
                "INSERT INTO snippets (id, title, category, alias, content_enc, use_count, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(id) DO UPDATE SET
                   title = excluded.title,
                   category = excluded.category,
                   alias = excluded.alias,
                   content_enc = excluded.content_enc,
                   use_count = MAX(snippets.use_count, excluded.use_count),
                   updated_at = excluded.updated_at",
                params![
                    snippet.id,
                    snippet.title,
                    snippet.category,
                    snippet.alias,
                    content_enc,
                    snippet.use_count,
                    snippet.created_at,
                    snippet.updated_at
                ],
            )
            .map_err(|e| format!("Save snippet error: {e}"))?;
        }
        if let Ok(mut cache) = self.snippets_cache.write() {
            if let Some(existing) = cache.iter().find(|s| s.id == snippet.id) {
                snippet.use_count = snippet.use_count.max(existing.use_count);
                snippet.created_at = existing.created_at;
            }
            cache.retain(|s| s.id != snippet.id);
            let pos = cache.partition_point(|s| s.updated_at > snippet.updated_at);
            cache.insert(pos, snippet.clone());
        }
        Ok(snippet)
    }

    pub fn upsert_snippet(&self, snippet: SnippetItem) -> Result<SnippetItem, String> {
        self.save_snippet_internal(snippet, false)
    }

    /// Imports a snippet from E2EE sync while preserving its remote `updated_at` timestamp
    /// (preventing cross-device timestamp ping-pong re-imports).
    pub fn import_synced_snippet(&self, snippet: SnippetItem) -> Result<SnippetItem, String> {
        self.save_snippet_internal(snippet, true)
    }

    pub fn delete_snippet(&self, id: &str) -> Result<(), String> {
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute("DELETE FROM snippets WHERE id = ?1", params![id])
                .map_err(|e| format!("Delete snippet error: {e}"))?;
        }
        if let Ok(mut cache) = self.snippets_cache.write() {
            cache.retain(|s| s.id != id);
        }
        Ok(())
    }

    pub fn increment_snippet_use(&self, id: &str) -> Result<Option<SnippetItem>, String> {
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            let _ = conn.execute(
                "UPDATE snippets SET use_count = use_count + 1 WHERE id = ?1",
                params![id],
            );
        }
        let mut cache = self
            .snippets_cache
            .write()
            .map_err(|_| "Snippets cache lock poisoned")?;
        if let Some(item) = cache.iter_mut().find(|s| s.id == id) {
            item.use_count += 1;
            return Ok(Some(item.clone()));
        }
        Ok(None)
    }

    pub fn get_vault_stats(&self) -> VaultStats {
        let (total_clips, pinned_clips) = self
            .clips_cache
            .read()
            .map(|c| (c.len(), c.iter().filter(|e| e.item.is_pinned).count()))
            .unwrap_or((0, 0));
        let snippets_count = self.snippets_cache.read().map(|s| s.len()).unwrap_or(0);
        let encrypted_blobs_count = self.encrypted_blobs_count.load(Ordering::Relaxed);

        VaultStats {
            total_clips,
            pinned_clips,
            snippets_count,
            encrypted_blobs_count,
            encryption_algorithm: "AES-256-GCM (96-bit CSPRNG Nonce)".to_string(),
            key_protection: self.vault.key_protection_label().to_string(),
        }
    }
}

/// Single-pass dynamic variable renderer:
/// - Clipboard text containing literal `{{uuid}}` or `{{date}}` is NEVER recursively expanded.
/// - Multiple `{{uuid}}` tokens generate distinct UUID v4 values.
/// - Handles adjacent triple braces (`{{{date}}}`, `{"wrapped": {{{clipboard}}}}`) and unclosed `{{`
///   prefixes accurately by matching exact placeholder prefixes and advancing 1 byte on non-matches.
pub fn render_snippet_template(template: &str, current_clipboard: &str) -> String {
    if !template.contains("{{") {
        return template.to_string();
    }
    let now = Local::now();
    let date_str = now.format("%Y-%m-%d").to_string();
    let time_str = now.format("%H:%M:%S").to_string();
    let datetime_str = format!("{date_str} {time_str}");

    let mut out = String::with_capacity(template.len() + current_clipboard.len().min(1024));
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let candidate = &rest[open..];
        if let Some(after) = candidate.strip_prefix("{{date}}") {
            out.push_str(&date_str);
            rest = after;
        } else if let Some(after) = candidate.strip_prefix("{{time}}") {
            out.push_str(&time_str);
            rest = after;
        } else if let Some(after) = candidate.strip_prefix("{{datetime}}") {
            out.push_str(&datetime_str);
            rest = after;
        } else if let Some(after) = candidate.strip_prefix("{{clipboard}}") {
            out.push_str(current_clipboard);
            rest = after;
        } else if let Some(after) = candidate.strip_prefix("{{uuid}}") {
            out.push_str(&Uuid::new_v4().to_string());
            rest = after;
        } else {
            // Advance by 1 byte ('{') so triple braces `{{{date}}}` or unclosed `{{`
            // never swallow a valid placeholder immediately following!
            out.push('{');
            rest = &candidate[1..];
        }
    }
    out.push_str(rest);
    out
}

fn fuzzy_subsequence_match(needle: &str, haystack: &str) -> bool {
    // Fast ASCII byte path (avoids UTF-8 char decoding on code/URLs/IDs)
    if needle.is_ascii() && haystack.is_ascii() {
        let nb = needle.as_bytes();
        if nb.len() < 2 || nb.len() > 24 {
            return false;
        }
        let mut ni = 0usize;
        let mut target = nb[0];
        for &b in haystack.as_bytes() {
            if b == target {
                ni += 1;
                if ni == nb.len() {
                    return true;
                }
                target = nb[ni];
            }
        }
        return false;
    }

    let n_len = needle.chars().count();
    if !(2..=24).contains(&n_len) {
        return false;
    }
    let mut n_chars = needle.chars();
    let Some(mut target) = n_chars.next() else {
        return true;
    };
    for c in haystack.chars() {
        if c == target {
            if let Some(next_t) = n_chars.next() {
                target = next_t;
            } else {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encrypted_sqlite_crud_and_retention() {
        let dir = std::env::temp_dir().join(format!("clipon_db_test_{}", Uuid::new_v4()));
        let db = AppDatabase::open(&dir).expect("open encrypted db");

        // Excluded password manager app should be ignored
        let blocked = db
            .ingest_capture(RawClipboardCapture::Text {
                text: "MyMasterPassword123!".to_string(),
                html: None,
                source_app: "1Password.exe".to_string(),
                source_title: "1Password".to_string(),
                content_hash: "hash_pw".to_string(),
            })
            .unwrap();
        assert!(blocked.is_none());

        // Allowed clip should be encrypted on disk and searchable
        let saved = db
            .ingest_capture(RawClipboardCapture::Text {
                text: "SUPER_SECRET_CLIP_CONTENT_9981".to_string(),
                html: None,
                source_app: "Code.exe".to_string(),
                source_title: "VS Code".to_string(),
                content_hash: "hash_1".to_string(),
            })
            .unwrap()
            .expect("clip should be saved");

        // Verify raw sqlite file on disk does NOT contain plaintext
        let raw_db_bytes = fs::read(dir.join("clipon.sqlite3")).unwrap();
        let raw_lossy = String::from_utf8_lossy(&raw_db_bytes);
        assert!(
            !raw_lossy.contains("SUPER_SECRET_CLIP_CONTENT_9981"),
            "Plaintext must never appear in raw SQLite file!"
        );

        // Pin item and verify retention cleanup preserves pinned items
        let pinned = db.toggle_pin(&saved.id).unwrap();
        assert!(pinned.is_pinned);

        for i in 0..5 {
            db.ingest_capture(RawClipboardCapture::Text {
                text: format!("Unpinned clip #{i}"),
                html: None,
                source_app: "notepad.exe".to_string(),
                source_title: "Notepad".to_string(),
                content_hash: format!("hash_unpin_{i}"),
            })
            .unwrap();
        }

        let removed = db.enforce_retention(2, 30).unwrap();
        assert_eq!(removed, 3);
        let remaining = db.query_clips(None, Some("all"), 50).unwrap();
        assert_eq!(remaining.len(), 3); // 1 pinned + 2 latest unpinned
        assert!(remaining.iter().any(|c| c.id == saved.id && c.is_pinned));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_snippet_template_variables() {
        let out = render_snippet_template("Today: {{date}} | Ref: {{clipboard}}", "hello");
        assert!(out.contains("Ref: hello"));
        assert!(!out.contains("{{date}}"));

        // Single-pass safety: clipboard containing literal {{uuid}} / {{date}} must NOT be expanded!
        let injected = render_snippet_template("A={{clipboard}} B={{uuid}} C={{uuid}}", "{{date}} {{uuid}}");
        assert!(injected.starts_with("A={{date}} {{uuid}} B="));
        let parts: Vec<&str> = injected.split(" C=").collect();
        assert_eq!(parts.len(), 2);
        let b_uuid = parts[0].split(" B=").nth(1).unwrap();
        let c_uuid = parts[1];
        assert_ne!(b_uuid, c_uuid, "distinct {{uuid}} tokens must generate distinct UUIDs");

        // Adjacent triple braces & unclosed `{{` prefixes must expand valid placeholders cleanly
        assert_eq!(
            render_snippet_template(r#"{"wrapped": {{{clipboard}}}}"#, r#""ok":1"#),
            r#"{"wrapped": {"ok":1}}"#
        );
        assert_eq!(
            render_snippet_template("Syntax '{{' opens tag; pasted={{clipboard}}", "VAL"),
            "Syntax '{{' opens tag; pasted=VAL"
        );
        let braced_date = render_snippet_template("{{{date}}}", "");
        assert!(braced_date.starts_with('{') && braced_date.ends_with('}') && !braced_date.contains("{{date}}"));
    }

    #[test]
    fn test_fuzzy_search_does_not_leak_across_source_app_metadata() {
        let dir = std::env::temp_dir().join(format!("clipon_fuzzy_meta_{}", Uuid::new_v4()));
        let db = AppDatabase::open(&dir).unwrap();
        db.ingest_capture(RawClipboardCapture::Text {
            text: "9876543210".to_string(),
            html: None,
            source_app: "Code.exe".to_string(),
            source_title: "index.ts - Visual Studio Code".to_string(),
            content_hash: "num_only_hash".to_string(),
        })
        .unwrap();

        // Exact app search still works
        assert_eq!(db.query_clips(Some("Code.exe"), Some("all"), 10).unwrap().len(), 1);
        // Fuzzy subsequence must NOT spuriously match letters spread across source_app + source_title
        assert_eq!(db.query_clips(Some("css"), Some("all"), 10).unwrap().len(), 0);
        assert_eq!(db.query_clips(Some("csv"), Some("all"), 10).unwrap().len(), 0);
        assert_eq!(db.query_clips(Some("vue"), Some("all"), 10).unwrap().len(), 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_update_clip_deduplicates_hash_collision_and_preserves_regex_verbatim() {
        let dir = std::env::temp_dir().join(format!("clipon_dedup_regex_{}", Uuid::new_v4()));
        let db = AppDatabase::open(&dir).unwrap();

        // Regex ending in escaped space must NOT be corrupted by .trim()
        let saved_rule = db
            .upsert_rule(ExclusionRule {
                id: String::new(),
                name: "Escaped Space Token".to_string(),
                rule_kind: RuleKind::ContentRegex,
                pattern: r"SECRET_TOKEN\ ".to_string(),
                enabled: true,
                is_builtin: false,
            })
            .unwrap();
        assert_eq!(saved_rule.pattern, r"SECRET_TOKEN\ ");
        assert!(db
            .check_rule_exclusion("notepad.exe", Some("SECRET_TOKEN 12345"))
            .is_some());

        // Editing clip A to match clip B's text must merge into 1 deduplicated clip
        let mut h1 = Sha256::new();
        h1.update(b"TEXT:{\"a\":1}");
        let hash_min = format!("{:x}", h1.finalize());
        let c1 = db
            .ingest_capture(RawClipboardCapture::Text {
                text: "{\"a\":1}".to_string(),
                html: None,
                source_app: "Code.exe".to_string(),
                source_title: "a.json".to_string(),
                content_hash: hash_min,
            })
            .unwrap()
            .unwrap();
        db.toggle_pin(&c1.id).unwrap();

        let c2 = db
            .ingest_capture(RawClipboardCapture::Text {
                text: "{\n  \"a\": 1\n}".to_string(),
                html: None,
                source_app: "Code.exe".to_string(),
                source_title: "b.json".to_string(),
                content_hash: "pretty_json_hash".to_string(),
            })
            .unwrap()
            .unwrap();

        let merged = db.update_clip_text(&c2.id, "{\"a\":1}").unwrap();
        assert!(merged.is_pinned, "merged clip must preserve pinned state");
        assert_eq!(db.query_clips(None, Some("all"), 50).unwrap().len(), 1);

        // Snippet update must preserve created_at in both cache and SQLite
        let orig_snip = db
            .import_synced_snippet(SnippetItem {
                id: "snip-created-check".to_string(),
                title: "Initial".to_string(),
                category: "Test".to_string(),
                alias: "/t".to_string(),
                content: "v1".to_string(),
                use_count: 2,
                created_at: 1_700_000_000_000,
                updated_at: 1_700_000_000_000,
            })
            .unwrap();
        let upd_snip = db
            .upsert_snippet(SnippetItem {
                id: orig_snip.id.clone(),
                title: "Updated".to_string(),
                category: "Test".to_string(),
                alias: "/t".to_string(),
                content: "v2".to_string(),
                use_count: 0,
                created_at: 0,
                updated_at: 0,
            })
            .unwrap();
        assert_eq!(upd_snip.created_at, 1_700_000_000_000);
        assert_eq!(upd_snip.use_count, 2);

        // ImageRaw race-free ingest after deleting previous copy
        let raw_rgba = vec![224u8, 112, 54, 255].repeat(16);
        let img1 = db
            .ingest_capture(RawClipboardCapture::ImageRaw {
                rgba_bytes: raw_rgba.clone(),
                width: 4,
                height: 4,
                source_app: "SnippingTool.exe".to_string(),
                source_title: "Snip".to_string(),
                content_hash: "raw_img_hash_1".to_string(),
            })
            .unwrap()
            .unwrap();
        // Duplicate fast-path bumps copy_count without re-encoding
        let img_dup = db
            .ingest_capture(RawClipboardCapture::ImageRaw {
                rgba_bytes: raw_rgba.clone(),
                width: 4,
                height: 4,
                source_app: "SnippingTool.exe".to_string(),
                source_title: "Snip".to_string(),
                content_hash: "raw_img_hash_1".to_string(),
            })
            .unwrap()
            .unwrap();
        assert_eq!(img_dup.id, img1.id);
        assert_eq!(img_dup.copy_count, 2);
        // Deleting then re-ingesting ImageRaw cleanly re-encodes and saves instead of dropping!
        db.delete_clip(&img1.id).unwrap();
        let img_re = db
            .ingest_capture(RawClipboardCapture::ImageRaw {
                rgba_bytes: raw_rgba,
                width: 4,
                height: 4,
                source_app: "SnippingTool.exe".to_string(),
                source_title: "Snip".to_string(),
                content_hash: "raw_img_hash_1".to_string(),
            })
            .unwrap();
        assert!(img_re.is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_update_clip_text_refreshes_hash_clears_stale_html_and_search_index() {
        let dir = std::env::temp_dir().join(format!("clipon_edit_test_{}", Uuid::new_v4()));
        let db = AppDatabase::open(&dir).expect("open db");

        let orig = db
            .ingest_capture(RawClipboardCapture::Text {
                text: "old rich text".to_string(),
                html: Some("<b>old rich text</b>".to_string()),
                source_app: "WINWORD.EXE".to_string(),
                source_title: "Doc".to_string(),
                content_hash: "old_hash_1".to_string(),
            })
            .unwrap()
            .unwrap();
        assert_eq!(orig.html_content.as_deref(), Some("<b>old rich text</b>"));

        let edited = db.update_clip_text(&orig.id, "updated plain content").unwrap();
        assert_ne!(edited.content_hash, "old_hash_1");
        assert!(edited.html_content.is_none(), "stale HTML must be cleared after editing");

        // Search cache must immediately find new content and stop matching old content
        assert_eq!(db.query_clips(Some("updated plain"), Some("all"), 10).unwrap().len(), 1);
        assert_eq!(db.query_clips(Some("old rich"), Some("all"), 10).unwrap().len(), 0);

        // Reloading from SQLite must persist updated content_hash and NULL html_enc
        let db2 = AppDatabase::open(&dir).unwrap();
        let reloaded = db2.get_clip_by_id(&orig.id).unwrap();
        assert_eq!(reloaded.content_hash, edited.content_hash);
        assert!(reloaded.html_content.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_rule_cache_invalidation_and_sync_timestamp_preservation() {
        let dir = std::env::temp_dir().join(format!("clipon_rule_cache_{}", Uuid::new_v4()));
        let db = AppDatabase::open(&dir).unwrap();

        assert!(db.check_rule_exclusion("CustomSecretApp.exe", Some("hello")).is_none());
        let saved = db
            .upsert_rule(ExclusionRule {
                id: String::new(),
                name: "Block Custom".to_string(),
                rule_kind: RuleKind::AppProcess,
                pattern: "CustomSecretApp.exe".to_string(),
                enabled: true,
                is_builtin: false,
            })
            .unwrap();
        assert!(db.check_rule_exclusion("customsecretapp.exe", None).is_some());
        db.delete_rule(&saved.id).unwrap();
        assert!(db.check_rule_exclusion("CustomSecretApp.exe", None).is_none());

        // Importing synced snippet preserves remote updated_at (no ping-pong re-import!)
        let remote_ts = 1_700_000_123_456i64;
        let imported = db
            .import_synced_snippet(SnippetItem {
                id: "sync-snip-1".to_string(),
                title: "Remote Template".to_string(),
                category: "Sync".to_string(),
                alias: "/sync".to_string(),
                content: "Hello {{date}}".to_string(),
                use_count: 3,
                created_at: remote_ts - 1000,
                updated_at: remote_ts,
            })
            .unwrap();
        assert_eq!(imported.updated_at, remote_ts);

        let _ = fs::remove_dir_all(&dir);
    }
}
