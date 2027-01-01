// Suppress the console window on Windows release builds so the app launches purely as a GUI.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;
mod config;
mod server;
mod storage;
mod webview;

use auth::{fill_and_submit_script, is_allowed_origin, unix_now, IpcEvent, SessionManager};
use config::{AppConfig, APP_NAME};
use server::{copy_to_clipboard, ensure_server_running, is_server_listening, ServerHandle};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::Child;
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use storage::CryptoVault;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::TrayIconBuilder;
use webview::{
    build_fallback_html, build_loading_html, build_main_window, build_webview, generate_tray_icon,
};
use wry::WebContext;

#[derive(Debug)]
enum UserEvent {
    Ipc(String),
    Menu(MenuEvent),
    ServerStatus(String),
    ServerReady(Option<Child>),
    ServerError(String),
    RetryServerBoot,
    FocusWindow,
}

/// Pure-stdlib single-instance lock using a local loopback port (`server_port + 1`).
/// If another instance is already running, sends `SHOW` so the existing window pops up and exits cleanly.
fn acquire_single_instance(lock_port: u16) -> Option<TcpListener> {
    let addr = SocketAddr::from(([127, 0, 0, 1], lock_port));
    match TcpListener::bind(addr) {
        Ok(listener) => Some(listener),
        Err(_) => {
            if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) {
                let _ = stream.write_all(b"SHOW");
            }
            None
        }
    }
}

fn spawn_server_boot(proxy: EventLoopProxy<UserEvent>, port: u16, auto_install: bool) {
    thread::spawn(move || {
        let status_proxy = proxy.clone();
        match ensure_server_running(port, auto_install, move |msg| {
            let _ = status_proxy.send_event(UserEvent::ServerStatus(msg.to_string()));
        }) {
            Ok(child) => {
                let _ = proxy.send_event(UserEvent::ServerReady(child));
            }
            Err(err) => {
                let _ = proxy.send_event(UserEvent::ServerError(err));
            }
        }
    });
}

fn main() {
    let mut config = AppConfig::load();
    let lock_port = config.server_port.saturating_add(1);
    let Some(instance_listener) = acquire_single_instance(lock_port) else {
        // Another instance is already running and has been asked to focus its window.
        return;
    };

    let dashboard_url = config.dashboard_url();
    let api_endpoint = config.api_endpoint();

    let webview_dir = AppConfig::webview_data_dir();
    let _ = fs::create_dir_all(&webview_dir);

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    // Listen for second-instance wakeups to bring the window back from system tray.
    let wake_proxy = proxy.clone();
    thread::spawn(move || {
        for stream in instance_listener.incoming().flatten() {
            let mut s = stream;
            let mut buf = [0u8; 8];
            if s.read(&mut buf).is_ok() {
                let _ = wake_proxy.send_event(UserEvent::FocusWindow);
            }
        }
    });

    // Forward tray menu clicks into the main event loop.
    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        let _ = menu_proxy.send_event(UserEvent::Menu(event));
    })));

    let window = build_main_window(&event_loop, &config).expect("create main window");
    let mut web_context = WebContext::new(Some(webview_dir));

    // If local 9router server is already listening, jump straight to dashboard with zero delay.
    let server_already_up = is_server_listening(config.server_port);
    let initial_html = if server_already_up || !config.auto_start_server {
        None
    } else {
        Some(build_loading_html(
            "Memeriksa & menjalankan server lokal 9router...",
            &api_endpoint,
        ))
    };

    let ipc_proxy = proxy.clone();
    let webview = build_webview(
        &window,
        &mut web_context,
        &dashboard_url,
        initial_html.as_deref(),
        move |msg| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc(msg));
        },
    )
    .expect("create persistent webview");

    // Start local 9router daemon silently in the background if not already running.
    if !server_already_up && config.auto_start_server {
        spawn_server_boot(proxy.clone(), config.server_port, config.auto_install_if_missing);
    }

    // System tray menu & icon (kept alive for the full lifetime of the event loop).
    let tray_menu = Menu::new();
    let item_show = MenuItem::new(format!("Buka Dashboard {APP_NAME}"), true, None);
    let item_reload = MenuItem::new("Muat Ulang Dashboard", true, None);
    let item_copy_endpoint = MenuItem::new(format!("Salin Endpoint ({api_endpoint})"), true, None);
    let item_restart_server = MenuItem::new("Restart Server Lokal", true, None);
    let item_auto_auth =
        CheckMenuItem::new("Auto-Auth Aktif", true, config.auto_auth_enabled, None);
    let item_tray_toggle = CheckMenuItem::new(
        "Minimize ke Tray saat Tutup",
        true,
        config.minimize_to_tray,
        None,
    );
    let item_clear_session = MenuItem::new("Hapus Sesi & Kredensial", true, None);
    let item_quit = MenuItem::new("Keluar", true, None);

    let _ = tray_menu.append_items(&[
        &item_show,
        &item_reload,
        &item_copy_endpoint,
        &item_restart_server,
        &PredefinedMenuItem::separator(),
        &item_auto_auth,
        &item_tray_toggle,
        &PredefinedMenuItem::separator(),
        &item_clear_session,
        &item_quit,
    ]);

    let _tray_icon = generate_tray_icon().ok().and_then(|icon| {
        TrayIconBuilder::new()
            .with_menu(Box::new(tray_menu))
            .with_tooltip(format!("{APP_NAME} — {api_endpoint}"))
            .with_icon(icon)
            .build()
            .ok()
    });

    // Open AES-256-GCM encrypted vault backed by OS credential store.
    let vault = CryptoVault::open().ok();
    let mut vault_data = vault
        .as_ref()
        .and_then(|v| v.load().ok())
        .unwrap_or_default();

    let mut session = SessionManager::new(config.max_network_retries);
    let mut server_handle = ServerHandle::default();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if config.minimize_to_tray {
                    window.set_visible(false);
                } else {
                    server_handle.stop();
                    vault_data.wipe_sensitive();
                    *control_flow = ControlFlow::Exit;
                }
            }

            Event::UserEvent(UserEvent::FocusWindow) => {
                window.set_visible(true);
                window.set_focus();
            }

            Event::UserEvent(UserEvent::ServerStatus(status)) => {
                let html = build_loading_html(&status, &api_endpoint);
                let _ = webview.load_html(&html);
            }

            Event::UserEvent(UserEvent::ServerReady(maybe_child)) => {
                if let Some(child) = maybe_child {
                    server_handle.set_child(child);
                }
                session.reset_retries();
                session.reset_auto_fill_guard();
                let _ = webview.load_url(&dashboard_url);
            }

            Event::UserEvent(UserEvent::ServerError(reason)) => {
                if let Some(delay) = session.next_retry_delay(reason.clone()) {
                    let attempts = session.retry_attempts();
                    let html = build_loading_html(
                        &format!(
                            "Server belum siap ({reason}). Mencoba ulang #{attempts} dalam {} dtk...",
                            delay.as_secs()
                        ),
                        &api_endpoint,
                    );
                    let _ = webview.load_html(&html);
                    let retry_proxy = proxy.clone();
                    thread::spawn(move || {
                        thread::sleep(delay);
                        let _ = retry_proxy.send_event(UserEvent::RetryServerBoot);
                    });
                } else {
                    let html =
                        build_fallback_html(&dashboard_url, &reason, session.retry_attempts());
                    let _ = webview.load_html(&html);
                }
            }

            Event::UserEvent(UserEvent::RetryServerBoot) => {
                spawn_server_boot(
                    proxy.clone(),
                    config.server_port,
                    config.auto_install_if_missing,
                );
            }

            Event::UserEvent(UserEvent::Menu(menu_event)) => {
                let id = menu_event.id;
                if id == item_show.id() {
                    window.set_visible(true);
                    window.set_focus();
                } else if id == item_reload.id() {
                    session.reset_retries();
                    session.reset_auto_fill_guard();
                    if config.auto_start_server && !is_server_listening(config.server_port) {
                        let html = build_loading_html(
                            "Server tidak aktif, menyalakan ulang 9router...",
                            &api_endpoint,
                        );
                        let _ = webview.load_html(&html);
                        spawn_server_boot(
                            proxy.clone(),
                            config.server_port,
                            config.auto_install_if_missing,
                        );
                    } else {
                        let _ = webview.load_url(&dashboard_url);
                    }
                } else if id == item_copy_endpoint.id() {
                    copy_to_clipboard(&api_endpoint);
                } else if id == item_restart_server.id() {
                    server_handle.stop();
                    session.reset_retries();
                    session.reset_auto_fill_guard();
                    let html = build_loading_html(
                        "Merestart server lokal 9router...",
                        &api_endpoint,
                    );
                    let _ = webview.load_html(&html);
                    spawn_server_boot(
                        proxy.clone(),
                        config.server_port,
                        config.auto_install_if_missing,
                    );
                } else if id == item_auto_auth.id() {
                    config.auto_auth_enabled = item_auto_auth.is_checked();
                    let _ = config.save();
                } else if id == item_tray_toggle.id() {
                    config.minimize_to_tray = item_tray_toggle.is_checked();
                    let _ = config.save();
                } else if id == item_clear_session.id() {
                    vault_data.wipe_sensitive();
                    if let Some(ref v) = vault {
                        let _ = v.clear();
                    }
                    session.reset_auto_fill_guard();
                    session.mark_unauthenticated();
                    let _ = webview.load_url(&dashboard_url);
                } else if id == item_quit.id() {
                    server_handle.stop();
                    vault_data.wipe_sensitive();
                    *control_flow = ControlFlow::Exit;
                }
            }

            Event::UserEvent(UserEvent::Ipc(raw)) => {
                let Ok(msg) = serde_json::from_str::<IpcEvent>(&raw) else {
                    return;
                };
                match msg {
                    IpcEvent::RetryNow => {
                        session.reset_retries();
                        session.reset_auto_fill_guard();
                        if config.auto_start_server && !is_server_listening(config.server_port) {
                            let html = build_loading_html(
                                "Mencoba menyalakan kembali server lokal 9router...",
                                &api_endpoint,
                            );
                            let _ = webview.load_html(&html);
                            spawn_server_boot(
                                proxy.clone(),
                                config.server_port,
                                config.auto_install_if_missing,
                            );
                        } else {
                            let _ = webview.load_url(&dashboard_url);
                        }
                    }
                    IpcEvent::SaveCredentials {
                        url,
                        username,
                        password,
                    } => {
                        if !config.auto_auth_enabled || !is_allowed_origin(&url) {
                            return;
                        }
                        vault_data.username = Some(username);
                        vault_data.password = Some(password);
                        vault_data.last_authenticated_url = Some(url);
                        vault_data.last_authenticated_unix = Some(unix_now());
                        if let Some(ref v) = vault {
                            let _ = v.save(&vault_data);
                        }
                    }
                    IpcEvent::PageState {
                        url,
                        has_password_field,
                        has_captcha,
                    } => {
                        if !is_allowed_origin(&url) {
                            return;
                        }
                        if has_password_field {
                            session.mark_unauthenticated();
                            // Never bypass CAPTCHA or endlessly retry wrong credentials.
                            if config.auto_auth_enabled
                                && !has_captcha
                                && vault_data.has_credentials()
                                && session.claim_auto_fill_attempt()
                            {
                                if let (Some(u), Some(p)) = (
                                    vault_data.username.as_deref(),
                                    vault_data.password.as_deref(),
                                ) {
                                    if let Ok(js) = fill_and_submit_script(u, p) {
                                        let _ = webview.evaluate_script(&js);
                                    }
                                }
                            }
                        } else {
                            session.mark_authenticated();
                            vault_data.last_authenticated_url = Some(url);
                            vault_data.last_authenticated_unix = Some(unix_now());
                            if let Some(ref v) = vault {
                                let _ = v.save(&vault_data);
                            }
                        }
                    }
                }
            }

            _ => {}
        }
    });
}
