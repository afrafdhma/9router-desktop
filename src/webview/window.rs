use crate::auth::auth_bridge_script;
use crate::config::AppConfig;
use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Icon as WindowIcon, Window, WindowBuilder};
use tray_icon::Icon as TrayIcon;
use wry::{WebContext, WebView, WebViewBuilder};

const EMBEDDED_ICON_RGBA: &[u8] = include_bytes!("../../assets/icon_32x32.rgba");

/// Creates the native desktop window with embedded brand icon and sensible minimum dimensions.
pub fn build_main_window<T: 'static>(
    event_loop: &EventLoopWindowTarget<T>,
    config: &AppConfig,
) -> Result<Window, String> {
    let window_icon = WindowIcon::from_rgba(EMBEDDED_ICON_RGBA.to_vec(), 32, 32).ok();
    let mut builder = WindowBuilder::new()
        .with_title(&config.window_title)
        .with_inner_size(LogicalSize::new(config.window_width, config.window_height))
        .with_min_inner_size(LogicalSize::new(640.0, 480.0));
    if let Some(icon) = window_icon {
        builder = builder.with_window_icon(Some(icon));
    }
    builder
        .build(event_loop)
        .map_err(|e| format!("failed to create window: {e}"))
}

/// Builds the persistent WebView bound to `web_context` (shared persistent profile directory).
/// If `initial_html` is provided, it renders immediately while the local server boots up.
pub fn build_webview<F>(
    window: &Window,
    web_context: &mut WebContext,
    target_url: &str,
    initial_html: Option<&str>,
    on_ipc: F,
) -> Result<WebView, String>
where
    F: Fn(String) + 'static,
{
    let mut builder = WebViewBuilder::new_with_web_context(web_context)
        .with_initialization_script(auth_bridge_script())
        .with_ipc_handler(move |req| {
            on_ipc(req.body().to_string());
        });

    builder = match initial_html {
        Some(html) => builder.with_html(html),
        None => builder.with_url(target_url),
    };

    builder
        .build(window)
        .map_err(|e| format!("failed to build webview: {e}"))
}

/// Clean, instant HTML loading screen shown while starting or installing the local 9router daemon.
pub fn build_loading_html(status: &str, endpoint: &str) -> String {
    let safe_status = html_escape(status);
    let safe_endpoint = html_escape(endpoint);
    format!(
        r#"<!doctype html>
<html lang="id">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>9Router — Memulai</title>
<style>
  :root {{ color-scheme: light dark; }}
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{
    font-family: system-ui, -apple-system, "Segoe UI", sans-serif;
    min-height: 100vh;
    display: grid;
    place-items: center;
    padding: 24px;
    background: Canvas;
    color: CanvasText;
  }}
  main {{ width: 100%; max-width: 400px; text-align: center; }}
  h1 {{ font-size: 1.25rem; font-weight: 650; margin-bottom: 10px; }}
  p {{ font-size: 0.92rem; opacity: 0.78; margin-bottom: 14px; line-height: 1.45; }}
  code {{ font-size: 0.8rem; opacity: 0.62; }}
  .bar {{
    width: 100%;
    height: 3px;
    margin: 18px 0 12px;
    background: color-mix(in srgb, CanvasText 14%, transparent);
    border-radius: 99px;
    overflow: hidden;
  }}
  .bar > span {{
    display: block;
    width: 38%;
    height: 100%;
    background: CanvasText;
    border-radius: 99px;
    animation: slide 1.15s ease-in-out infinite;
  }}
  @keyframes slide {{
    0% {{ transform: translateX(-100%); }}
    100% {{ transform: translateX(300%); }}
  }}
  @media (prefers-reduced-motion: reduce) {{
    .bar > span {{ width: 100%; animation: none; opacity: 0.5; }}
  }}
</style>
</head>
<body>
  <main>
    <h1>9Router</h1>
    <div class="bar"><span></span></div>
    <p>{safe_status}</p>
    <code>Endpoint API: {safe_endpoint}</code>
  </main>
</body>
</html>"#
    )
}

/// Embedded 32x32 RGBA tray icon matching the app logo and Windows executable icon.
pub fn generate_tray_icon() -> Result<TrayIcon, String> {
    TrayIcon::from_rgba(EMBEDDED_ICON_RGBA.to_vec(), 32, 32)
        .map_err(|e| format!("failed to create tray icon: {e}"))
}

/// Clean fallback HTML shown when the network is unreachable or retries are exhausted.
pub fn build_fallback_html(target_url: &str, reason: &str, attempts: u32) -> String {
    let safe_url = html_escape(target_url);
    let safe_reason = html_escape(reason);
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>9Router — Connection Error</title>
<style>
  :root {{ color-scheme: light dark; }}
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{
    font-family: system-ui, -apple-system, "Segoe UI", sans-serif;
    min-height: 100vh;
    display: grid;
    place-items: center;
    padding: 24px;
    background: Canvas;
    color: CanvasText;
  }}
  main {{
    width: 100%;
    max-width: 420px;
    border: 1px solid color-mix(in srgb, CanvasText 18%, transparent);
    border-radius: 10px;
    padding: 28px;
  }}
  h1 {{ font-size: 1.2rem; margin-bottom: 10px; font-weight: 650; }}
  p {{ font-size: 0.92rem; line-height: 1.5; opacity: 0.82; margin-bottom: 14px; word-break: break-word; }}
  code {{ font-size: 0.82rem; opacity: 0.72; display: block; margin-bottom: 18px; }}
  button {{
    font: inherit;
    font-weight: 600;
    padding: 10px 18px;
    border-radius: 7px;
    border: 1px solid color-mix(in srgb, CanvasText 25%, transparent);
    background: CanvasText;
    color: Canvas;
    cursor: pointer;
  }}
  button:focus-visible {{ outline: 2px solid Highlight; outline-offset: 2px; }}
</style>
</head>
<body>
  <main>
    <h1>Tidak dapat terhubung ke 9Router</h1>
    <p>{safe_reason}</p>
    <code>{safe_url} (percobaan: {attempts})</code>
    <button type="button" onclick="window.ipc && window.ipc.postMessage(JSON.stringify({{type:'retry_now'}}))">
      Coba Muat Ulang
    </button>
  </main>
</body>
</html>"#
    )
}

fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
