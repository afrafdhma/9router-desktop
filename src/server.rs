use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Owns the local `9router` server child process ONLY if this app spawned it.
#[derive(Default)]
pub struct ServerHandle {
    child: Option<Child>,
}

impl ServerHandle {
    pub fn set_child(&mut self, child: Child) {
        self.stop();
        self.child = Some(child);
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let pid = child.id();
            #[cfg(windows)]
            {
                // Terminate full process tree (node + Next.js worker children) silently.
                let _ = hide_window(Command::new("taskkill"))
                    .args(["/PID", &pid.to_string(), "/T", "/F"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Resolved runtime paths for self-contained portable mode (`<exe_dir>/runtime/...`).
pub struct BundledRuntime {
    pub node_exe: PathBuf,
    pub cli_js: PathBuf,
    pub sqlite_node_modules: Option<PathBuf>,
}

/// Locates bundled portable runtime next to the executable, if present.
pub fn find_bundled_runtime() -> Option<BundledRuntime> {
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let runtime_dir = exe_dir.join("runtime");

    let node_name = if cfg!(windows) { "node.exe" } else { "node" };
    let node_exe = runtime_dir.join(node_name);
    let cli_js = runtime_dir.join("9router").join("cli.js");

    if !node_exe.exists() || !cli_js.exists() {
        return None;
    }

    let sqlite_nm = runtime_dir.join("sqlite").join("node_modules");
    let sqlite_node_modules = sqlite_nm.exists().then_some(sqlite_nm);

    Some(BundledRuntime {
        node_exe,
        cli_js,
        sqlite_node_modules,
    })
}

/// Fast TCP probe to check whether `127.0.0.1:<port>` is already listening.
pub fn is_server_listening(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(180)).is_ok()
}

/// Ensures the local `9router` server is running silently in background and responding to HTTP.
/// Prefers the bundled `<exe_dir>/runtime/` so no system Node.js or npm is required.
pub fn ensure_server_running<F>(
    port: u16,
    auto_install: bool,
    mut on_status: F,
) -> Result<Option<Child>, String>
where
    F: FnMut(&str),
{
    if is_server_http_ready(port) {
        return Ok(None);
    }

    let bundled = find_bundled_runtime();

    if bundled.is_none() && !is_9router_installed() {
        if !auto_install {
            return Err(
                "Runtime 9router tidak ditemukan. Gunakan paket portable lengkap atau jalankan: npm install -g 9router"
                    .to_string(),
            );
        }
        on_status("Menginstal 9router secara otomatis (npm install -g 9router)...");
        install_9router_global()?;
    }

    if bundled.is_some() {
        on_status("Menjalankan server 9router dari runtime bawaan...");
    } else {
        on_status("Menjalankan server lokal 9router di background...");
    }

    let mut child = spawn_9router_hidden(port, bundled.as_ref())?;

    let deadline = Instant::now() + Duration::from_secs(35);
    while Instant::now() < deadline {
        if is_server_http_ready(port) {
            return Ok(Some(child));
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "Proses 9router berhenti lebih awal (exit code: {status})."
            ));
        }
        thread::sleep(Duration::from_millis(250));
    }

    let _ = child.kill();
    let _ = child.wait();
    Err(format!(
        "Server 9router tidak merespons di http://127.0.0.1:{port} dalam 35 detik."
    ))
}

/// Sends a lightweight HTTP probe so WebView only navigates once the HTTP server responds.
pub fn is_server_http_ready(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(600)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
    if stream
        .write_all(b"GET /dashboard HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buf = [0u8; 16];
    matches!(stream.read(&mut buf), Ok(n) if n > 0)
}

fn is_9router_installed() -> bool {
    if find_9router_cli_js().is_some() {
        return true;
    }
    #[cfg(windows)]
    {
        hide_window(Command::new("where.exe"))
            .arg("9router")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(not(windows))]
    {
        Command::new("which")
            .arg("9router")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}

fn install_9router_global() -> Result<(), String> {
    #[cfg(windows)]
    let output = hide_window(Command::new("cmd"))
        .args(["/C", "npm", "install", "-g", "9router"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Gagal menjalankan npm (pastikan Node.js terinstal): {e}"))?;

    #[cfg(not(windows))]
    let output = Command::new("npm")
        .args(["install", "-g", "9router"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Gagal menjalankan npm (pastikan Node.js terinstal): {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "Instalasi global 9router gagal: {}",
            stderr.trim().chars().take(300).collect::<String>()
        ))
    }
}

fn find_9router_cli_js() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let p = PathBuf::from(appdata)
                .join("npm")
                .join("node_modules")
                .join("9router")
                .join("cli.js");
            if p.exists() {
                return Some(p);
            }
        }
    }
    let out = Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" })
        .args(["root", "-g"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let root = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let p = PathBuf::from(root).join("9router").join("cli.js");
    p.exists().then_some(p)
}

fn spawn_9router_hidden(port: u16, bundled: Option<&BundledRuntime>) -> Result<Child, String> {
    let port_str = port.to_string();
    let args = [
        "--port",
        port_str.as_str(),
        "--host",
        "127.0.0.1",
        "--no-browser",
        "--skip-update",
    ];

    if let Some(rt) = bundled {
        let mut cmd = Command::new(&rt.node_exe);
        cmd.arg(&rt.cli_js)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        if let Some(ref sqlite_nm) = rt.sqlite_node_modules {
            let path_sep = if cfg!(windows) { ";" } else { ":" };
            let combined = match std::env::var("NODE_PATH") {
                Ok(existing) if !existing.trim().is_empty() => {
                    format!("{}{path_sep}{existing}", sqlite_nm.display())
                }
                _ => sqlite_nm.display().to_string(),
            };
            cmd.env("NODE_PATH", combined);
        }

        #[cfg(windows)]
        let cmd = hide_window(cmd);

        let mut cmd = cmd;
        return cmd
            .spawn()
            .map_err(|e| format!("Gagal menjalankan bundled node 9router: {e}"));
    }

    if let Some(cli_js) = find_9router_cli_js() {
        let mut cmd = Command::new("node");
        cmd.arg(cli_js)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        let mut cmd = hide_window(cmd);
        return cmd
            .spawn()
            .map_err(|e| format!("Gagal menjalankan node 9router: {e}"));
    }

    #[cfg(windows)]
    {
        hide_window(Command::new("cmd"))
            .args(["/C", "9router"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Gagal menjalankan 9router: {e}"))
    }
    #[cfg(not(windows))]
    {
        Command::new("9router")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Gagal menjalankan 9router: {e}"))
    }
}

#[cfg(windows)]
fn hide_window(mut cmd: Command) -> Command {
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Copies text to the OS clipboard without extra dependencies.
pub fn copy_to_clipboard(text: &str) {
    #[cfg(windows)]
    {
        if let Ok(mut child) = hide_window(Command::new("clip"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            let _ = child.wait();
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(mut child) = Command::new("pbcopy").stdin(Stdio::piped()).spawn() {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            let _ = child.wait();
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = text;
    }
}
