use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use argon2::Argon2;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rand::RngCore;
use std::fs;
use std::path::Path;

const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;
const SALT_LEN: usize = 16;
const E2EE_MAGIC: &[u8; 14] = b"CLIPON_E2EE_V1";

#[derive(Clone)]
pub struct CryptoVault {
    cipher: Aes256Gcm,
    key_protection_mode: String,
}

impl CryptoVault {
    fn from_key_bytes(mut key: [u8; KEY_LEN], key_protection_mode: String) -> Result<Self, String> {
        let cipher =
            Aes256Gcm::new_from_slice(&key).map_err(|e| format!("Cipher init failed: {e}"))?;
        // Scrub raw key material from stack after expanding into AES-256-GCM key schedule
        key.fill(0);
        Ok(Self {
            cipher,
            key_protection_mode,
        })
    }

    /// Loads or creates a 256-bit master key protected at rest by Windows DPAPI (`CryptProtectData`).
    /// On pooled VDI cloud desktops where a roaming `vault.dpapi` cannot be unprotected on a newly
    /// provisioned VM node, backs up `vault.dpapi.bak` and initializes a fresh DPAPI key gracefully.
    pub fn load_or_init(key_file: &Path) -> Result<Self, String> {
        if key_file.exists() {
            if let Ok(raw) = fs::read(key_file) {
                if let Ok((mut key_bytes, mode)) = unprotect_master_key(&raw) {
                    if key_bytes.len() == KEY_LEN {
                        let mut key = [0u8; KEY_LEN];
                        key.copy_from_slice(&key_bytes);
                        key_bytes.fill(0);
                        return Self::from_key_bytes(key, mode);
                    }
                    key_bytes.fill(0);
                }
            }
            // Rotate unreadable/migrated DPAPI blob so pooled VDI desktops recover automatically
            let backup = key_file.with_extension("dpapi.bak");
            let _ = fs::rename(key_file, backup);
        }

        if let Some(parent) = key_file.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create vault directory: {e}"))?;
        }
        let mut key = [0u8; KEY_LEN];
        rand::thread_rng().fill_bytes(&mut key);
        let (protected, mode) = protect_master_key(&key)?;
        fs::write(key_file, protected)
            .map_err(|e| format!("Failed to persist protected vault key: {e}"))?;
        Self::from_key_bytes(key, mode)
    }

    #[cfg(test)]
    pub fn from_raw_key(key: [u8; KEY_LEN]) -> Self {
        Self::from_key_bytes(key, "TestRawKey".to_string()).expect("32-byte test key")
    }

    pub fn key_protection_label(&self) -> &str {
        &self.key_protection_mode
    }

    pub fn encrypt_bytes(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        let mut nonce_bytes = [0u8; NONCE_LEN];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = self
            .cipher
            .encrypt(nonce, plaintext)
            .map_err(|_| "AES-256-GCM encryption failed".to_string())?;
        let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    pub fn decrypt_bytes(&self, payload: &[u8]) -> Result<Vec<u8>, String> {
        if payload.len() < NONCE_LEN + 16 {
            return Err("Encrypted payload too short".to_string());
        }
        let nonce = Nonce::from_slice(&payload[..NONCE_LEN]);
        self.cipher
            .decrypt(nonce, &payload[NONCE_LEN..])
            .map_err(|_| "AES-256-GCM authentication/decryption failed".to_string())
    }

    pub fn encrypt_str(&self, plaintext: &str) -> Result<String, String> {
        let enc = self.encrypt_bytes(plaintext.as_bytes())?;
        Ok(B64.encode(enc))
    }

    pub fn decrypt_str(&self, encoded: &str) -> Result<String, String> {
        if encoded.is_empty() {
            return Ok(String::new());
        }
        let raw = B64
            .decode(encoded)
            .map_err(|e| format!("Base64 decode failed: {e}"))?;
        let dec = self.decrypt_bytes(&raw)?;
        String::from_utf8(dec).map_err(|e| format!("UTF-8 decode failed: {e}"))
    }
}

/// End-to-End Encrypted Sync envelope using Argon2id KDF + AES-256-GCM.
/// Layout: [14B Magic "CLIPON_E2EE_V1" || 16B Salt || 12B Nonce || Ciphertext+Tag]
pub fn encrypt_e2ee_bundle(plaintext: &[u8], passphrase: &str) -> Result<Vec<u8>, String> {
    if passphrase.trim().len() < 4 {
        return Err("同步密码长度至少需要 4 个字符".to_string());
    }
    let mut salt = [0u8; SALT_LEN];
    rand::thread_rng().fill_bytes(&mut salt);

    let mut derived_key = [0u8; KEY_LEN];
    Argon2::default()
        .hash_password_into(passphrase.as_bytes(), &salt, &mut derived_key)
        .map_err(|e| format!("Argon2id key derivation failed: {e}"))?;

    let cipher = Aes256Gcm::new_from_slice(&derived_key)
        .map_err(|e| format!("Cipher init failed: {e}"))?;
    derived_key.fill(0);
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext)
        .map_err(|_| "E2EE AES-256-GCM encryption failed".to_string())?;

    let mut out = Vec::with_capacity(E2EE_MAGIC.len() + SALT_LEN + NONCE_LEN + ciphertext.len());
    out.extend_from_slice(E2EE_MAGIC);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

pub fn decrypt_e2ee_bundle(bundle: &[u8], passphrase: &str) -> Result<Vec<u8>, String> {
    let header_len = E2EE_MAGIC.len() + SALT_LEN + NONCE_LEN;
    if bundle.len() < header_len + 16 {
        return Err("无效的加密同步文件（长度不足）".to_string());
    }
    if &bundle[..E2EE_MAGIC.len()] != E2EE_MAGIC {
        return Err("无效的加密同步文件头（非 Clipon E2EE 格式）".to_string());
    }
    let salt_start = E2EE_MAGIC.len();
    let nonce_start = salt_start + SALT_LEN;
    let ct_start = nonce_start + NONCE_LEN;

    let salt = &bundle[salt_start..nonce_start];
    let nonce_bytes = &bundle[nonce_start..ct_start];
    let ciphertext = &bundle[ct_start..];

    let mut derived_key = [0u8; KEY_LEN];
    Argon2::default()
        .hash_password_into(passphrase.as_bytes(), salt, &mut derived_key)
        .map_err(|e| format!("Argon2id key derivation failed: {e}"))?;

    let cipher = Aes256Gcm::new_from_slice(&derived_key)
        .map_err(|e| format!("Cipher init failed: {e}"))?;
    derived_key.fill(0);
    cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
        .map_err(|_| "同步密码错误或加密文件已损坏（AES-256-GCM 校验失败）".to_string())
}

#[cfg(windows)]
fn protect_master_key(raw_key: &[u8]) -> Result<(Vec<u8>, String), String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    unsafe {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: raw_key.len() as u32,
            pbData: raw_key.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };
        let ok = CryptProtectData(
            &in_blob,
            null(),
            null(),
            null_mut(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if ok == 0 || out_blob.pbData.is_null() {
            return Err("Windows DPAPI CryptProtectData failed".to_string());
        }
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let mut result = Vec::with_capacity(6 + slice.len());
        result.extend_from_slice(b"DPAPI1");
        result.extend_from_slice(slice);
        LocalFree(out_blob.pbData as *mut core::ffi::c_void);
        Ok((result, "Windows DPAPI + AES-256-GCM".to_string()))
    }
}

#[cfg(windows)]
fn unprotect_master_key(stored: &[u8]) -> Result<(Vec<u8>, String), String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    if !stored.starts_with(b"DPAPI1") {
        return Err("Unrecognized DPAPI key header".to_string());
    }
    let encrypted = &stored[6..];
    unsafe {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: encrypted.len() as u32,
            pbData: encrypted.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };
        let ok = CryptUnprotectData(
            &in_blob,
            null_mut(),
            null(),
            null_mut(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if ok == 0 || out_blob.pbData.is_null() {
            return Err("Windows DPAPI CryptUnprotectData failed".to_string());
        }
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let key = slice.to_vec();
        LocalFree(out_blob.pbData as *mut core::ffi::c_void);
        Ok((key, "Windows DPAPI + AES-256-GCM".to_string()))
    }
}

#[cfg(not(windows))]
fn protect_master_key(raw_key: &[u8]) -> Result<(Vec<u8>, String), String> {
    let mut out = b"RAWKEY".to_vec();
    out.extend_from_slice(raw_key);
    Ok((out, "Local Keyfile + AES-256-GCM".to_string()))
}

#[cfg(not(windows))]
fn unprotect_master_key(stored: &[u8]) -> Result<(Vec<u8>, String), String> {
    if !stored.starts_with(b"RAWKEY") {
        return Err("Unrecognized keyfile header".to_string());
    }
    Ok((
        stored[6..].to_vec(),
        "Local Keyfile + AES-256-GCM".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aes_gcm_string_and_bytes_roundtrip() {
        let vault = CryptoVault::from_raw_key([42u8; 32]);
        let secret = "clipon. 本地加密测试 — API_KEY=sk-live-1234567890 🚀";
        let enc = vault.encrypt_str(secret).expect("encrypt should succeed");
        assert_ne!(enc, secret);
        let dec = vault.decrypt_str(&enc).expect("decrypt should succeed");
        assert_eq!(dec, secret);

        // Tamper detection
        let mut raw = B64.decode(&enc).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0xFF;
        assert!(vault.decrypt_bytes(&raw).is_err());
    }

    #[test]
    fn test_dpapi_vault_persistence() {
        let temp_dir = std::env::temp_dir().join(format!("clipon_test_{}", uuid::Uuid::new_v4()));
        let key_path = temp_dir.join("vault.dpapi");
        let v1 = CryptoVault::load_or_init(&key_path).expect("init dpapi key");
        let ct = v1.encrypt_str("persist across reload").unwrap();

        let v2 = CryptoVault::load_or_init(&key_path).expect("reload dpapi key");
        let pt = v2.decrypt_str(&ct).expect("decrypt with reloaded dpapi key");
        assert_eq!(pt, "persist across reload");
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_e2ee_argon2id_sync_bundle() {
        let payload = br#"{"pinned":["hello"],"snippets":[]}"#;
        let encrypted = encrypt_e2ee_bundle(payload, "correct-horse-battery").unwrap();
        let decrypted = decrypt_e2ee_bundle(&encrypted, "correct-horse-battery").unwrap();
        assert_eq!(decrypted, payload);

        // Wrong passphrase must fail authentication
        assert!(decrypt_e2ee_bundle(&encrypted, "wrong-password").is_err());
    }
}
