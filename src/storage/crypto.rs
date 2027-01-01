use crate::config::{AppConfig, KEYRING_SERVICE, KEYRING_USER};
use aes_gcm::{
    aead::{Aead, KeyInit, OsRng},
    AeadCore, Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use keyring::Entry;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

const NONCE_LEN: usize = 12;

/// Sensitive session & credential data encrypted at rest with AES-256-GCM.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VaultData {
    pub username: Option<String>,
    pub password: Option<String>,
    pub session_token: Option<String>,
    pub last_authenticated_url: Option<String>,
    pub last_authenticated_unix: Option<u64>,
}

impl VaultData {
    pub fn has_credentials(&self) -> bool {
        self.username
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
            && self.password.as_deref().is_some_and(|p| !p.is_empty())
    }

    pub fn wipe_sensitive(&mut self) {
        if let Some(ref mut u) = self.username {
            unsafe { u.as_bytes_mut().fill(0) };
        }
        if let Some(ref mut p) = self.password {
            unsafe { p.as_bytes_mut().fill(0) };
        }
        if let Some(ref mut t) = self.session_token {
            unsafe { t.as_bytes_mut().fill(0) };
        }
        *self = Self::default();
    }
}

/// Manages an AES-256-GCM encrypted vault file whose master key lives in the OS keyring
/// (Windows Credential Manager / macOS Keychain / Linux Secret Service).
pub struct CryptoVault {
    vault_path: PathBuf,
    key: [u8; 32],
}

impl Drop for CryptoVault {
    fn drop(&mut self) {
        self.key.fill(0);
    }
}

impl CryptoVault {
    /// Open or initialize the encrypted vault using a key stored in the OS credential store.
    pub fn open() -> Result<Self, String> {
        let vault_path = AppConfig::vault_path();
        if let Some(parent) = vault_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create vault dir failed: {e}"))?;
        }
        let key = load_or_create_master_key()?;
        Ok(Self { vault_path, key })
    }

    /// Decrypt and load vault contents. Returns default empty vault if file does not exist.
    pub fn load(&self) -> Result<VaultData, String> {
        if !self.vault_path.exists() {
            return Ok(VaultData::default());
        }
        let raw = fs::read(&self.vault_path).map_err(|e| format!("read vault failed: {e}"))?;
        if raw.len() <= NONCE_LEN {
            return Err("vault file is corrupted (too short)".to_string());
        }

        let (nonce_bytes, ciphertext) = raw.split_at(NONCE_LEN);
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|e| format!("invalid AES-256 key: {e}"))?;
        let nonce = Nonce::from_slice(nonce_bytes);

        let mut plaintext = cipher
            .decrypt(nonce, ciphertext)
            .map_err(|_| "vault decryption failed (key mismatch or tampered file)".to_string())?;

        let data: VaultData = serde_json::from_slice(&plaintext)
            .map_err(|e| format!("vault JSON decode failed: {e}"))?;

        plaintext.fill(0);
        Ok(data)
    }

    /// Encrypt and atomically save vault contents to disk.
    pub fn save(&self, data: &VaultData) -> Result<(), String> {
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|e| format!("invalid AES-256 key: {e}"))?;
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);

        let mut plaintext =
            serde_json::to_vec(data).map_err(|e| format!("vault JSON encode failed: {e}"))?;
        let ciphertext = cipher
            .encrypt(&nonce, plaintext.as_slice())
            .map_err(|e| format!("vault encryption failed: {e}"))?;
        plaintext.fill(0);

        let mut blob = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        blob.extend_from_slice(nonce.as_slice());
        blob.extend_from_slice(&ciphertext);

        let tmp = self.vault_path.with_extension("enc.tmp");
        fs::write(&tmp, &blob).map_err(|e| format!("write temp vault failed: {e}"))?;
        fs::rename(&tmp, &self.vault_path).map_err(|e| format!("rename vault failed: {e}"))?;
        Ok(())
    }

    /// Remove the encrypted vault file from disk.
    pub fn clear(&self) -> Result<(), String> {
        if self.vault_path.exists() {
            fs::remove_file(&self.vault_path).map_err(|e| format!("remove vault failed: {e}"))?;
        }
        Ok(())
    }
}

fn load_or_create_master_key() -> Result<[u8; 32], String> {
    let entry = Entry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|e| format!("keyring init failed: {e}"))?;

    if let Ok(encoded) = entry.get_password() {
        let mut bytes = B64
            .decode(encoded.trim())
            .map_err(|e| format!("decode keyring key failed: {e}"))?;
        if bytes.len() == 32 {
            let mut key = [0u8; 32];
            key.copy_from_slice(&bytes);
            bytes.fill(0);
            return Ok(key);
        }
        bytes.fill(0);
    }

    let generated = Aes256Gcm::generate_key(OsRng);
    let mut key = [0u8; 32];
    key.copy_from_slice(generated.as_slice());
    let encoded = B64.encode(key);

    entry
        .set_password(&encoded)
        .map_err(|e| format!("store keyring key failed: {e}"))?;

    Ok(key)
}
