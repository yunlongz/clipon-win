use crate::crypto::{decrypt_e2ee_bundle, encrypt_e2ee_bundle};
use crate::db::AppDatabase;
use crate::models::{ClipItem, ClipKind, SnippetItem, SyncResult};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

const SYNC_FILENAME: &str = "clipon-pinned-sync.vault";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SyncedPinnedClip {
    clip: ClipItem,
    image_png_b64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SyncEnvelope {
    version: u32,
    exported_at: i64,
    pinned_clips: Vec<SyncedPinnedClip>,
    snippets: Vec<SnippetItem>,
}

pub fn sync_pinned_and_snippets(
    db: &AppDatabase,
    folder_path: &str,
    passphrase: &str,
) -> Result<SyncResult, String> {
    let trimmed_dir = folder_path.trim();
    if trimmed_dir.is_empty() {
        return Err("请先填写本地或网盘同步目录路径（如 OneDrive / Dropbox / 群晖同步文件夹）".to_string());
    }
    let dir = Path::new(trimmed_dir);
    fs::create_dir_all(dir).map_err(|e| format!("无法创建或访问同步目录: {e}"))?;
    let vault_file = dir.join(SYNC_FILENAME);

    let mut imported_new_count = 0usize;

    // 1. If an encrypted sync vault already exists, decrypt and merge incoming items first
    if vault_file.exists() {
        let encrypted_bytes =
            fs::read(&vault_file).map_err(|e| format!("读取同步加密文件失败: {e}"))?;
        let plain_bytes = decrypt_e2ee_bundle(&encrypted_bytes, passphrase)?;
        let remote: SyncEnvelope = serde_json::from_slice(&plain_bytes)
            .map_err(|e| format!("解析同步数据失败: {e}"))?;

        let local_pinned = db.list_pinned_clips();
        let local_hashes: HashMap<String, i64> = local_pinned
            .iter()
            .map(|c| (c.content_hash.clone(), c.updated_at))
            .collect();

        for remote_entry in remote.pinned_clips {
            if !local_hashes.contains_key(&remote_entry.clip.content_hash) {
                let mut clip = remote_entry.clip;
                clip.is_pinned = true;
                let raw_png = if clip.kind == ClipKind::Image {
                    remote_entry
                        .image_png_b64
                        .as_deref()
                        .and_then(|b| B64.decode(b).ok())
                } else {
                    None
                };
                db.insert_clip_item(&clip, raw_png.as_deref())?;
                imported_new_count += 1;
            }
        }

        let local_snippets = db.list_snippets(None)?;
        let local_snip_map: HashMap<String, SnippetItem> = local_snippets
            .into_iter()
            .map(|s| (s.id.clone(), s))
            .collect();

        for remote_snip in remote.snippets {
            let should_upsert = match local_snip_map.get(&remote_snip.id) {
                None => true,
                Some(existing) => remote_snip.updated_at > existing.updated_at,
            };
            if should_upsert {
                db.upsert_snippet(remote_snip)?;
                imported_new_count += 1;
            }
        }
    }

    // 2. Collect merged union of all Pinned Clips + Snippets and write atomically
    let merged_pinned = db.list_pinned_clips();
    let mut synced_pinned = Vec::with_capacity(merged_pinned.len());
    for clip in merged_pinned {
        let image_png_b64 = if clip.kind == ClipKind::Image {
            db.read_decrypted_image_png(&clip.id)
                .ok()
                .map(|bytes| B64.encode(bytes))
        } else {
            None
        };
        synced_pinned.push(SyncedPinnedClip {
            clip,
            image_png_b64,
        });
    }

    let merged_snippets = db.list_snippets(None)?;
    let now = Utc::now().timestamp_millis();
    let envelope = SyncEnvelope {
        version: 1,
        exported_at: now,
        pinned_clips: synced_pinned,
        snippets: merged_snippets,
    };

    let plain_json =
        serde_json::to_vec(&envelope).map_err(|e| format!("序列化同步包失败: {e}"))?;
    let encrypted = encrypt_e2ee_bundle(&plain_json, passphrase)?;

    let tmp_file = dir.join(format!("{SYNC_FILENAME}.tmp"));
    fs::write(&tmp_file, &encrypted).map_err(|e| format!("写入临时同步文件失败: {e}"))?;
    fs::rename(&tmp_file, &vault_file).map_err(|e| format!("原子替换同步文件失败: {e}"))?;

    let mut settings = db.get_settings();
    settings.sync_folder_path = trimmed_dir.to_string();
    settings.last_synced_at = Some(now);
    let _ = db.save_settings(&settings);

    Ok(SyncResult {
        synced_pinned_count: envelope.pinned_clips.len(),
        synced_snippets_count: envelope.snippets.len(),
        imported_new_count,
        vault_file_path: vault_file.to_string_lossy().to_string(),
        synced_at: now,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard_win::RawClipboardCapture;
    use uuid::Uuid;

    #[test]
    fn test_bidirectional_e2ee_sync_between_two_devices() {
        let root = std::env::temp_dir().join(format!("clipon_sync_e2e_{}", Uuid::new_v4()));
        let dev_a_dir = root.join("device_a");
        let dev_b_dir = root.join("device_b");
        let shared_cloud_dir = root.join("onedrive_vault");

        let db_a = AppDatabase::open(&dev_a_dir).unwrap();
        let db_b = AppDatabase::open(&dev_b_dir).unwrap();

        // Device A creates and pins a clip + custom snippet
        let clip_a = db_a
            .ingest_capture(RawClipboardCapture::Text {
                text: "Pinned secret server IP: 10.24.8.19".to_string(),
                html: None,
                source_app: "WindowsTerminal.exe".to_string(),
                source_title: "SSH".to_string(),
                content_hash: "sync_hash_ip".to_string(),
            })
            .unwrap()
            .unwrap();
        db_a.toggle_pin(&clip_a.id).unwrap();

        let res_a = sync_pinned_and_snippets(
            &db_a,
            &shared_cloud_dir.to_string_lossy(),
            "vault-pass-2026",
        )
        .unwrap();
        assert_eq!(res_a.synced_pinned_count, 1);

        // Verify sync file on disk does NOT expose plaintext IP
        let raw_vault = fs::read(shared_cloud_dir.join(SYNC_FILENAME)).unwrap();
        assert!(!String::from_utf8_lossy(&raw_vault).contains("10.24.8.19"));

        // Wrong password on Device B must be rejected
        assert!(sync_pinned_and_snippets(
            &db_b,
            &shared_cloud_dir.to_string_lossy(),
            "wrong-pass"
        )
        .is_err());

        // Correct password on Device B imports Device A's pinned clip!
        let res_b = sync_pinned_and_snippets(
            &db_b,
            &shared_cloud_dir.to_string_lossy(),
            "vault-pass-2026",
        )
        .unwrap();
        assert!(res_b.imported_new_count >= 1);
        let b_pinned = db_b.list_pinned_clips();
        assert_eq!(b_pinned.len(), 1);
        assert_eq!(b_pinned[0].content, "Pinned secret server IP: 10.24.8.19");

        let _ = fs::remove_dir_all(&root);
    }
}

