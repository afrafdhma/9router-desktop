use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const APP_NAME: &str = "9Router";
pub const APP_ID: &str = "9router-desktop";
pub const DEFAULT_PORT: u16 = 20128;
pub const ALLOWED_HOST_SUFFIX: &str = "9router.com";
pub const KEYRING_SERVICE: &str = "com.ninerouter.desktop";
pub const KEYRING_USER: &str = "vault-master-key-v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub server_port: u16,
    pub target_url: String,
    pub window_width: f64,
    pub window_height: f64,
    pub window_title: String,
    pub auto_start_server: bool,
    pub auto_install_if_missing: bool,
    pub auto_auth_enabled: bool,
    pub minimize_to_tray: bool,
    pub max_network_retries: u32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            server_port: DEFAULT_PORT,
            target_url: format!("http://127.0.0.1:{DEFAULT_PORT}/dashboard"),
            window_width: 1280.0,
            window_height: 820.0,
            window_title: APP_NAME.to_string(),
            auto_start_server: true,
            auto_install_if_missing: true,
            auto_auth_enabled: true,
            minimize_to_tray: true,
            max_network_retries: 5,
        }
    }
}

impl AppConfig {
    pub fn dashboard_url(&self) -> String {
        if self.target_url.trim().is_empty() {
            format!("http://127.0.0.1:{}/dashboard", self.server_port)
        } else {
            // Avoid Windows IPv6 `::1` resolution issues when 9router binds IPv4 `127.0.0.1`.
            self.target_url
                .replace("http://localhost:", "http://127.0.0.1:")
        }
    }

    pub fn api_endpoint(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.server_port)
    }

    /// Base local data directory dedicated exclusively to this app.
    pub fn app_data_dir() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(APP_ID)
    }

    /// Persistent WebView profile directory (cookies, localStorage, IndexedDB, cache).
    pub fn webview_data_dir() -> PathBuf {
        Self::app_data_dir().join("webview")
    }

    /// Path to encrypted credential/session vault file.
    pub fn vault_path() -> PathBuf {
        Self::app_data_dir().join("vault.enc")
    }

    /// Path to non-sensitive JSON configuration file.
    pub fn config_path() -> PathBuf {
        Self::app_data_dir().join("config.json")
    }

    /// Load configuration from disk, creating defaults if missing or invalid.
    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<Self>(&raw) {
                return cfg;
            }
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    /// Persist configuration atomically to disk.
    pub fn save(&self) -> Result<(), String> {
        let dir = Self::app_data_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("create data dir failed: {e}"))?;

        let path = Self::config_path();
        let tmp = dir.join("config.json.tmp");
        let payload =
            serde_json::to_string_pretty(self).map_err(|e| format!("serialize config: {e}"))?;

        fs::write(&tmp, payload).map_err(|e| format!("write temp config failed: {e}"))?;
        fs::rename(&tmp, &path).map_err(|e| format!("rename config failed: {e}"))?;
        Ok(())
    }
}
