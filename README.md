# 9Router Desktop (Rust Standalone)

Aplikasi desktop standalone berbasis **Rust** (`tao` + `wry` + `tray-icon`) yang menjalankan server lokal **`9router`** secara otomatis di background tanpa membuka jendela terminal/CLI, lalu langsung membuka dashboard **`http://localhost:20128/dashboard`** dengan persistent session dan auto-authentication.

## Struktur Proyek

```text
ruat/
├── Cargo.toml
├── README.md
└── src/
    ├── main.rs            # Entry point GUI (zero-CLI), event loop, system tray, IPC dispatch
    ├── config.rs          # Konfigurasi lokal (port 20128, URL dashboard, endpoint /v1, toggle)
    ├── server.rs          # Deteksi, auto-install opsional, hidden launch (CREATE_NO_WINDOW), shutdown
    ├── auth/
    │   ├── mod.rs
    │   └── session.rs     # State machine sesi, guard anti-loop, exponential backoff, JS bridge
    ├── storage/
    │   ├── mod.rs
    │   └── crypto.rs      # Enkripsi AES-256-GCM + master key di OS Keyring (vault.enc)
    └── webview/
        ├── mod.rs
        └── window.rs      # Window native, WebView persistent profile, loading & fallback HTML
```

## Cara Kerja

1. **Zero-CLI Startup & Daemon Lokal (`src/server.rs`)**
   - Release build di Windows memakai `#![windows_subsystem = "windows"]` sehingga tidak ada jendela command prompt/terminal yang muncul.
   - Saat dibuka, aplikasi memeriksa apakah `127.0.0.1:20128` sudah aktif:
     - **Sudah aktif**: langsung memuat `http://localhost:20128/dashboard`.
     - **Belum aktif**: memeriksa apakah `9router` terinstal secara global (`npm install -g 9router`). Jika belum dan `auto_install_if_missing = true`, aplikasi menginstalnya diam-diam di background dengan `CREATE_NO_WINDOW`.
     - Setelah tersedia, aplikasi menjalankan `9router` di background (`CREATE_NO_WINDOW`), melakukan polling ringan ke `localhost:20128` sampai siap, lalu otomatis membuka dashboard.
   - Saat keluar lewat menu tray **Keluar** (atau menutup jendela ketika mode minimize-to-tray mati), aplikasi menghentikan *process tree* `9router` **hanya jika** proses tersebut dijalankan oleh aplikasi ini.

2. **Persistent Session & Auto-Authentication (`src/auth/session.rs`, `src/storage/crypto.rs`)**
   - **Persistent WebView profile** disimpan di `%LOCALAPPDATA%\9router-desktop\webview` (cookies, `localStorage`, `sessionStorage`, dan IndexedDB tersimpan antar-sesi).
   - **Encrypted local vault (`vault.enc`)** memakai **AES-256-GCM** dengan nonce acak 96-bit setiap kali disimpan dan master key 256-bit yang disimpan di OS credential store (**Windows Credential Manager** via `keyring`).
   - Script bridge ringan yang disuntikkan ke WebView memantau perubahan DOM dengan `MutationObserver` ter-debounce (tanpa busy polling), hanya aktif di origin `http://localhost`, `http://127.0.0.1`, atau `https://9router.com`.
   - Jika halaman menampilkan form login dan kredensial sudah tersimpan, aplikasi mengisi dan mengirim form **sekali** (*anti-loop guard*) agar tidak mengulang terus jika password salah atau muncul verifikasi tambahan.

3. **System Tray Menu**
   - **Buka Dashboard 9Router**
   - **Muat Ulang Dashboard**
   - **Salin Endpoint (`http://localhost:20128/v1`)** — langsung menyalin URL OpenAI-compatible endpoint ke clipboard untuk Cursor / Cline / Claude Code / Codex.
   - **Restart Server Lokal**
   - **Auto-Auth Aktif** (toggle)
   - **Minimize ke Tray saat Tutup** (toggle)
   - **Hapus Sesi & Kredensial**
   - **Keluar**

## Batasan Keamanan & Autentikasi

- **OAuth / SSO**: Login provider eksternal tetap mengikuti alur browser standar di WebView; sesi/token akan bertahan selama cookies/storage belum kedaluwarsa atau dicabut oleh provider.
- **2FA / MFA**: Tidak dilewati; pengguna menyelesaikan langkah verifikasi sekali di jendela aplikasi.
- **CAPTCHA (reCAPTCHA / hCaptcha / Cloudflare Turnstile)**: Bridge mendeteksi keberadaan CAPTCHA dan **menonaktifkan** auto-submit agar tidak memicu blokir atau loop.
- **Node.js / npm**: Diperlukan hanya jika paket global `9router` belum terinstal atau untuk menjalankan CLI `9router` di background.

## Konfigurasi

File konfigurasi dibuat otomatis di:
- Windows: `%LOCALAPPDATA%\9router-desktop\config.json`

Field utama:
- `server_port`: default `20128`
- `target_url`: default `"http://localhost:20128/dashboard"`
- `auto_start_server`: `true`
- `auto_install_if_missing`: `true`
- `auto_auth_enabled`: `true`
- `minimize_to_tray`: `true`
- `max_network_retries`: `5`

## Build Release Optimal

```powershell
cargo build --release
```

Binary hasil kompilasi tersedia di:
```text
target\release\9router-desktop.exe
```

Profil optimasi di `Cargo.toml`:
- `opt-level = "z"` (ukuran binary minimal)
- `lto = "fat"` (link-time optimization penuh)
- `codegen-units = 1`
- `panic = "abort"`
- `strip = true`
