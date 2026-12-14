use crate::classifier::{classify_text, make_preview};
use crate::clipboard_win::RawClipboardCapture;
use crate::crypto::CryptoVault;
use crate::models::{
    AppSettings, ClipItem, ClipKind, ColorFormats, ExclusionRule, FileEntryInfo, RuleKind,
    SnippetItem, VaultStats,
};
use chrono::{Local, Utc};
use regex::Regex;
use rusqlite::{params, Connection};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};
use uuid::Uuid;

pub struct AppDatabase {
    conn: Mutex<Connection>,
    vault: CryptoVault,
    blobs_dir: PathBuf,
    clips_cache: RwLock<Vec<ClipItem>>,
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

        let db = Self {
            conn: Mutex::new(conn),
            vault,
            blobs_dir,
            clips_cache: RwLock::new(Vec::new()),
        };

        db.seed_defaults()?;
        db.reload_clips_cache()?;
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
            let now = Utc::now().timestamp_millis();
            let starter_snippets = [
                (
                    "日报时间戳抬头",
                    "办公效率",
                    "/daily",
                    "【工作进展 - {{date}}】\n1. 今日完成：\n2. 明日计划：\n3. 风险与协同：",
                ),
                (
                    "标准 Git Commit 模板",
                    "开发代码",
                    "/commit",
                    "feat(scope): 简述变更内容\n\n- 变更背景：\n- 验证方式：",
                ),
                (
                    "带剪贴板引用的 AI 审阅指令",
                    "AI Prompt",
                    "/review",
                    "请帮我审阅以下代码或文本，指出潜在边界问题并给出改进方案：\n\n```\n{{clipboard}}\n```",
                ),
            ];
            for (title, cat, alias, body) in starter_snippets {
                if let Ok(enc) = self.vault.encrypt_str(body) {
                    let _ = conn.execute(
                        "INSERT INTO snippets (id, title, category, alias, content_enc, use_count, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?6)",
                        params![Uuid::new_v4().to_string(), title, cat, alias, enc, now],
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

            list.push(ClipItem {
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
            });
        }

        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache write lock poisoned")?;
        *cache = list;
        Ok(())
    }

    pub fn get_settings(&self) -> AppSettings {
        let Ok(conn) = self.conn.lock() else {
            return AppSettings::default();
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
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<AppSettings, String> {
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
        let _ = self.enforce_retention(settings.max_history_items, settings.retention_days);
        Ok(settings.clone())
    }

    pub fn list_rules(&self) -> Result<Vec<ExclusionRule>, String> {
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

    pub fn upsert_rule(&self, mut rule: ExclusionRule) -> Result<ExclusionRule, String> {
        if rule.pattern.trim().is_empty() {
            return Err("规则匹配模式不能为空".to_string());
        }
        if rule.rule_kind == RuleKind::ContentRegex {
            Regex::new(&rule.pattern).map_err(|e| format!("正则表达式语法无效: {e}"))?;
        }
        if rule.id.trim().is_empty() {
            rule.id = Uuid::new_v4().to_string();
        }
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
                rule.name.trim(),
                rule.rule_kind.as_str(),
                rule.pattern.trim(),
                if rule.enabled { 1 } else { 0 },
                if rule.is_builtin { 1 } else { 0 },
            ],
        )
        .map_err(|e| format!("Save rule error: {e}"))?;
        Ok(rule)
    }

    pub fn delete_rule(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
        conn.execute("DELETE FROM exclusion_rules WHERE id = ?1", params![id])
            .map_err(|e| format!("Delete rule error: {e}"))?;
        Ok(())
    }

    pub fn check_rule_exclusion(
        &self,
        source_app: &str,
        text_content: Option<&str>,
    ) -> Option<String> {
        let rules = self.list_rules().ok()?;
        let src_lower = source_app.to_lowercase();
        for rule in rules.into_iter().filter(|r| r.enabled) {
            match rule.rule_kind {
                RuleKind::AppProcess => {
                    let pat_lower = rule.pattern.trim().to_lowercase();
                    if !pat_lower.is_empty()
                        && (src_lower == pat_lower
                            || src_lower.trim_end_matches(".exe")
                                == pat_lower.trim_end_matches(".exe"))
                    {
                        return Some(format!("App rule: {}", rule.name));
                    }
                }
                RuleKind::ContentRegex => {
                    if let Some(txt) = text_content {
                        if let Ok(re) = Regex::new(&rule.pattern) {
                            if re.is_match(txt) {
                                return Some(format!("Regex rule: {}", rule.name));
                            }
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
                if let Some(existing) =
                    self.bump_if_duplicate(&content_hash, &source_app, &source_title, now)?
                {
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
                if let Some(existing) =
                    self.bump_if_duplicate(&content_hash, &source_app, &source_title, now)?
                {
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
                if let Some(existing) =
                    self.bump_if_duplicate(&content_hash, &source_app, &source_title, now)?
                {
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
    ) -> Result<Option<ClipItem>, String> {
        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        if let Some(pos) = cache.iter().position(|c| c.content_hash == content_hash) {
            let mut item = cache.remove(pos);
            item.copy_count += 1;
            item.updated_at = now;
            if !source_app.is_empty() && source_app != "Windows" {
                item.source_app = source_app.to_string();
            }
            if !source_title.is_empty() {
                item.source_title = source_title.to_string();
            }
            {
                let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
                conn.execute(
                    "UPDATE clips SET copy_count = ?1, updated_at = ?2, source_app = ?3, source_title = ?4 WHERE id = ?5",
                    params![item.copy_count, item.updated_at, item.source_app, item.source_title, item.id],
                )
                .map_err(|e| format!("Update duplicate clip error: {e}"))?;
            }
            cache.insert(0, item.clone());
            return Ok(Some(item));
        }
        Ok(None)
    }

    pub fn insert_clip_item(
        &self,
        item: &ClipItem,
        raw_image_png: Option<&[u8]>,
    ) -> Result<(), String> {
        if let Some(png) = raw_image_png {
            let enc_blob = self.vault.encrypt_bytes(png)?;
            let blob_path = self.blobs_dir.join(format!("{}.png.enc", item.id));
            fs::write(blob_path, enc_blob)
                .map_err(|e| format!("Failed to write encrypted image blob: {e}"))?;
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
                    is_pinned = excluded.is_pinned,
                    updated_at = excluded.updated_at",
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
            cache.retain(|c| c.id != item.id);
            cache.insert(0, item.clone());
            cache.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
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

    pub fn query_clips(
        &self,
        search: Option<&str>,
        category: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ClipItem>, String> {
        let cache = self
            .clips_cache
            .read()
            .map_err(|_| "Clips cache read lock poisoned")?;

        let q = search.unwrap_or("").trim().to_lowercase();
        let terms: Vec<&str> = q.split_whitespace().filter(|t| !t.is_empty()).collect();
        let cat = category.unwrap_or("all").to_lowercase();

        let filtered: Vec<ClipItem> = cache
            .iter()
            .filter(|item| {
                let cat_ok = match cat.as_str() {
                    "all" | "" => true,
                    "pinned" => item.is_pinned,
                    "text" => item.kind == ClipKind::Text,
                    "code" => item.kind == ClipKind::Code,
                    "link" => item.kind == ClipKind::Link,
                    "color" => item.kind == ClipKind::Color,
                    "image" => item.kind == ClipKind::Image,
                    "files" => item.kind == ClipKind::Files,
                    _ => true,
                };
                if !cat_ok {
                    return false;
                }
                if terms.is_empty() {
                    return true;
                }
                let hay_content = item.content.to_lowercase();
                let hay_app = item.source_app.to_lowercase();
                let hay_title = item.source_title.to_lowercase();
                let hay_lang = item
                    .code_language
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase();
                terms.iter().all(|term| {
                    hay_content.contains(term)
                        || hay_app.contains(term)
                        || hay_title.contains(term)
                        || hay_lang.contains(term)
                        || fuzzy_subsequence_match(term, &hay_content)
                })
            })
            .take(limit)
            .cloned()
            .collect();

        Ok(filtered)
    }

    pub fn get_clip_by_id(&self, id: &str) -> Option<ClipItem> {
        self.clips_cache
            .read()
            .ok()?
            .iter()
            .find(|c| c.id == id)
            .cloned()
    }

    pub fn list_pinned_clips(&self) -> Vec<ClipItem> {
        self.clips_cache
            .read()
            .map(|c| c.iter().filter(|i| i.is_pinned).cloned().collect())
            .unwrap_or_default()
    }

    pub fn toggle_pin(&self, id: &str) -> Result<ClipItem, String> {
        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        let item = cache
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| "Clip not found".to_string())?;
        item.is_pinned = !item.is_pinned;
        let updated = item.clone();
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute(
                "UPDATE clips SET is_pinned = ?1 WHERE id = ?2",
                params![if updated.is_pinned { 1 } else { 0 }, id],
            )
            .map_err(|e| format!("Toggle pin error: {e}"))?;
        }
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

        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        let item = cache
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| "Clip not found".to_string())?;

        item.kind = cls.kind;
        item.content = new_text.to_string();
        item.preview = preview;
        item.code_language = cls.code_language;
        item.url_domain = cls.url_domain;
        item.color_info = cls.color_info;
        item.char_count = new_text.chars().count();
        item.updated_at = now;
        let updated = item.clone();

        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute(
                "UPDATE clips SET kind = ?1, content_enc = ?2, preview_enc = ?3, code_language = ?4,
                 url_domain = ?5, color_json = ?6, char_count = ?7, updated_at = ?8 WHERE id = ?9",
                params![
                    updated.kind.as_str(),
                    content_enc,
                    preview_enc,
                    updated.code_language,
                    updated.url_domain,
                    color_json,
                    updated.char_count as i64,
                    updated.updated_at,
                    id
                ],
            )
            .map_err(|e| format!("Update clip error: {e}"))?;
        }
        Ok(updated)
    }

    pub fn touch_clip_used(&self, id: &str) {
        let now = Utc::now().timestamp_millis();
        if let Ok(mut cache) = self.clips_cache.write() {
            if let Some(pos) = cache.iter().position(|c| c.id == id) {
                let mut item = cache.remove(pos);
                item.updated_at = now;
                if let Ok(conn) = self.conn.lock() {
                    let _ = conn.execute(
                        "UPDATE clips SET updated_at = ?1 WHERE id = ?2",
                        params![now, id],
                    );
                }
                cache.insert(0, item);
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
        if blob_path.exists() {
            let _ = fs::remove_file(blob_path);
        }
        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        cache.retain(|c| c.id != id);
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
                .filter(|c| !c.is_pinned)
                .map(|c| c.id.clone())
                .collect()
        };
        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            conn.execute("DELETE FROM clips WHERE is_pinned = 0", [])
                .map_err(|e| format!("Clear unpinned error: {e}"))?;
        }
        for id in &removed_ids {
            let blob_path = self.blobs_dir.join(format!("{id}.png.enc"));
            if blob_path.exists() {
                let _ = fs::remove_file(blob_path);
            }
        }
        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        cache.retain(|c| c.is_pinned);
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
            for item in cache.iter() {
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

        {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
            for id in &to_remove {
                let _ = conn.execute("DELETE FROM clips WHERE id = ?1 AND is_pinned = 0", params![id]);
                let blob_path = self.blobs_dir.join(format!("{id}.png.enc"));
                if blob_path.exists() {
                    let _ = fs::remove_file(blob_path);
                }
            }
        }

        let mut cache = self
            .clips_cache
            .write()
            .map_err(|_| "Clips cache lock poisoned")?;
        cache.retain(|c| !to_remove.contains(&c.id));
        Ok(to_remove.len())
    }

    // ---------------- Snippets ----------------

    pub fn list_snippets(&self, search: Option<&str>) -> Result<Vec<SnippetItem>, String> {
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

        let q = search.unwrap_or("").trim().to_lowercase();
        let mut out = Vec::new();
        for row in rows.flatten() {
            let (id, title, category, alias, content_enc, use_count, created_at, updated_at) = row;
            let Ok(content) = self.vault.decrypt_str(&content_enc) else {
                continue;
            };
            if !q.is_empty()
                && !title.to_lowercase().contains(&q)
                && !category.to_lowercase().contains(&q)
                && !alias.to_lowercase().contains(&q)
                && !content.to_lowercase().contains(&q)
            {
                continue;
            }
            out.push(SnippetItem {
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
        Ok(out)
    }

    pub fn upsert_snippet(&self, mut snippet: SnippetItem) -> Result<SnippetItem, String> {
        if snippet.title.trim().is_empty() || snippet.content.trim().is_empty() {
            return Err("片段标题与正文不能为空".to_string());
        }
        let now = Utc::now().timestamp_millis();
        if snippet.id.trim().is_empty() {
            snippet.id = Uuid::new_v4().to_string();
            snippet.created_at = now;
        }
        if snippet.category.trim().is_empty() {
            snippet.category = "默认".to_string();
        }
        snippet.updated_at = now;

        let content_enc = self.vault.encrypt_str(&snippet.content)?;
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
        conn.execute(
            "INSERT INTO snippets (id, title, category, alias, content_enc, use_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
               title = excluded.title,
               category = excluded.category,
               alias = excluded.alias,
               content_enc = excluded.content_enc,
               updated_at = excluded.updated_at",
            params![
                snippet.id,
                snippet.title.trim(),
                snippet.category.trim(),
                snippet.alias.trim(),
                content_enc,
                snippet.use_count,
                snippet.created_at,
                snippet.updated_at
            ],
        )
        .map_err(|e| format!("Save snippet error: {e}"))?;
        Ok(snippet)
    }

    pub fn delete_snippet(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned")?;
        conn.execute("DELETE FROM snippets WHERE id = ?1", params![id])
            .map_err(|e| format!("Delete snippet error: {e}"))?;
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
        Ok(self
            .list_snippets(None)?
            .into_iter()
            .find(|s| s.id == id))
    }

    pub fn get_vault_stats(&self) -> VaultStats {
        let (total_clips, pinned_clips) = self
            .clips_cache
            .read()
            .map(|c| (c.len(), c.iter().filter(|i| i.is_pinned).count()))
            .unwrap_or((0, 0));
        let snippets_count = self.list_snippets(None).map(|s| s.len()).unwrap_or(0);
        let encrypted_blobs_count = fs::read_dir(&self.blobs_dir)
            .map(|rd| rd.flatten().count())
            .unwrap_or(0);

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

pub fn render_snippet_template(template: &str, current_clipboard: &str) -> String {
    let now = Local::now();
    template
        .replace("{{date}}", &now.format("%Y-%m-%d").to_string())
        .replace("{{time}}", &now.format("%H:%M:%S").to_string())
        .replace("{{datetime}}", &now.format("%Y-%m-%d %H:%M:%S").to_string())
        .replace("{{clipboard}}", current_clipboard)
        .replace("{{uuid}}", &Uuid::new_v4().to_string())
}

fn fuzzy_subsequence_match(needle: &str, haystack: &str) -> bool {
    if needle.chars().count() < 2 || needle.chars().count() > 24 {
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
    }
}
