#![windows_subsystem = "windows"]

mod log;
mod shell;

use packetlink_core::WinNet;
use packetlink_core::app::{App, Mode, Res, code};
use packetlink_core::server::{Server, suggest_port};
use packetlink_core::settings::Settings;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, DragDropEvent, Emitter, Manager, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_dialog::DialogExt;

/// The WebView2 runtime contacts Microsoft on its own. This window needs no network at all, so names do not
/// resolve inside it. The first switch is Tauri's own default, which setting any argument replaces.
const WEBVIEW_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
    --host-resolver-rules=\"MAP * ~NOTFOUND\" --disable-background-networking --disable-component-update \
    --disable-domain-reliability --disable-sync --no-pings";

struct Ctx {
    app: Arc<App>,
    server: Server,
    data: PathBuf,
    exiting: AtomicBool,
}
type S<'a> = State<'a, Ctx>;

/// Runs file or registry work away from the window's thread.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err("internal".into()))
}

#[tauri::command]
fn view(c: S) -> Value {
    c.app.desktop_view()
}
#[tauri::command]
async fn adapters(c: S<'_>) -> Res<Value> {
    let app = c.app.clone();
    blocking(move || {
        let (ok, refused) = app.net.bindings();
        Ok(json!({
            "ok": ok.iter().map(|b| json!({ "id": b.id(), "name": b.adapter.name, "kind": b.kind, "ip": b.ip, "prefix": b.prefix })).collect::<Vec<_>>(),
            "refused": refused.iter().map(|r| json!({ "name": r.0, "why": r.1 })).collect::<Vec<_>>(),
        }))
    })
    .await
}
#[tauri::command]
async fn start(c: S<'_>, binding: String, mode: Mode, port: u16) -> Res<()> {
    c.server.start(&c.app, &binding, mode, port).await
}
#[tauri::command]
async fn stop(c: S<'_>) -> Res<()> {
    c.server.stop(&c.app).await;
    Ok(())
}
#[tauri::command]
async fn suggest(c: S<'_>, binding: String, port: u16) -> Res<Option<u16>> {
    let app = c.app.clone();
    blocking(move || {
        Ok(app
            .net
            .bindings()
            .0
            .iter()
            .find(|b| b.id() == binding)
            .and_then(|b| suggest_port(b.ip, port)))
    })
    .await
}
#[tauri::command]
fn new_qr(c: S) -> Res<()> {
    c.app.new_qr()
}
#[tauri::command]
fn answer(c: S, request: String, allow: bool) -> Res<()> {
    c.app.answer_pairing(&request, allow)
}
#[tauri::command]
fn disconnect(c: S) {
    c.app.disconnect(None);
}

fn paths(list: Option<Vec<tauri_plugin_dialog::FilePath>>) -> Vec<PathBuf> {
    list.unwrap_or_default()
        .into_iter()
        .filter_map(|p| p.into_path().ok())
        .collect()
}
#[tauri::command]
async fn pick_files(h: AppHandle, w: WebviewWindow, c: S<'_>) -> Res<()> {
    let app = c.app.clone();
    blocking(move || {
        app.queue_paths(paths(
            h.dialog().file().set_parent(&w).blocking_pick_files(),
        ));
        Ok(())
    })
    .await
}
fn pick_dir(h: &AppHandle, w: &WebviewWindow) -> Option<PathBuf> {
    h.dialog()
        .file()
        .set_parent(w)
        .blocking_pick_folder()
        .and_then(|p| p.into_path().ok())
}
#[tauri::command]
async fn pick_folder(h: AppHandle, w: WebviewWindow, c: S<'_>) -> Res<()> {
    let app = c.app.clone();
    blocking(move || {
        app.queue_paths(pick_dir(&h, &w).into_iter().collect());
        Ok(())
    })
    .await
}
#[tauri::command]
async fn paste_image(c: S<'_>, request: tauri::ipc::Request<'_>) -> Res<()> {
    let tauri::ipc::InvokeBody::Raw(b) = request.body() else {
        return Err("internal".into());
    };
    if b.len() > 64 * 1024 * 1024 || !b.starts_with(b"\x89PNG") {
        return Err("too_large".into());
    }
    let (app, b) = (c.app.clone(), b.clone());
    blocking(move || app.queue_bytes("clipboard.png", &b)).await
}
#[tauri::command]
fn queue_remove(c: S, id: Option<String>) {
    c.app.queue_remove(id.as_deref());
}
#[tauri::command]
async fn send(c: S<'_>, zip: bool) -> Res<()> {
    let app = c.app.clone();
    blocking(move || app.send_queue(zip)).await
}
#[tauri::command]
fn send_text(c: S, text: String) -> Res<()> {
    c.app.send_text(text)
}
#[tauri::command]
async fn accept(
    h: AppHandle,
    w: WebviewWindow,
    c: S<'_>,
    id: String,
    confirmed: bool,
    choose: bool,
) -> Res<()> {
    let app = c.app.clone();
    blocking(move || {
        let dir = if choose { pick_dir(&h, &w) } else { None };
        if choose && dir.is_none() {
            return Ok(()); // the dialog was closed, the offer keeps waiting
        }
        app.accept_incoming(&id, dir, confirmed)
    })
    .await
}
#[tauri::command]
fn reject(c: S, id: String) -> Res<()> {
    c.app.reject_incoming(&id)
}
#[tauri::command]
fn cancel(c: S, id: String, file: Option<String>) -> Res<()> {
    c.app.cancel(&id, file.as_deref())
}
#[tauri::command]
fn pause(c: S, id: String, paused: bool) -> Res<()> {
    c.app.pause(&id, paused)
}
#[tauri::command]
fn clear_finished(c: S) {
    c.app.clear_finished();
}
#[tauri::command]
async fn info(c: S<'_>) -> Res<Value> {
    let app = c.app.clone();
    blocking(move || {
        Ok(json!({
            "settings": app.settings(), "receive_dir": app.receive_dir(), "autostart": shell::autostart_enabled(),
            "send_to": shell::send_to_enabled(), "version": env!("CARGO_PKG_VERSION"),
        }))
    })
    .await
}
/// Paths can only be changed through the native pickers below.
#[tauri::command]
async fn set_settings(h: AppHandle, c: S<'_>, settings: Settings) -> Res<()> {
    let app = c.app.clone();
    blocking(move || {
        let old = app.settings();
        log::set_debug(settings.debug);
        app.update_settings(Settings {
            receive_dir: old.receive_dir,
            cert_path: old.cert_path,
            key_path: old.key_path,
            ..settings
        })
    })
    .await?;
    refresh_tray(&h);
    Ok(())
}
#[tauri::command]
async fn set_autostart(on: bool) -> Res<()> {
    blocking(move || shell::set_autostart(on)).await
}
#[tauri::command]
async fn set_send_to(on: bool) -> Res<()> {
    blocking(move || shell::set_send_to(on)).await
}
#[tauri::command]
async fn pick_receive_dir(h: AppHandle, w: WebviewWindow, c: S<'_>, reset: bool) -> Res<()> {
    let app = c.app.clone();
    blocking(move || {
        let dir = if reset { None } else { Some(pick_dir(&h, &w)) };
        let dir = match dir {
            Some(None) => return Ok(()),
            Some(Some(d)) => {
                packetlink_core::store::Dest::open(&d)?;
                Some(d)
            }
            None => None,
        };
        app.update_settings(Settings {
            receive_dir: dir,
            ..app.settings()
        })
    })
    .await
}
#[tauri::command]
async fn pick_pem(h: AppHandle, w: WebviewWindow, c: S<'_>, key: bool) -> Res<()> {
    let app = c.app.clone();
    blocking(move || {
        let picked = h
            .dialog()
            .file()
            .set_parent(&w)
            .add_filter("PEM", &["pem", "crt", "cer", "key"])
            .blocking_pick_file();
        let Some(p) = picked.and_then(|p| p.into_path().ok()) else {
            return Ok(());
        };
        let mut s = app.settings();
        *(if key {
            &mut s.key_path
        } else {
            &mut s.cert_path
        }) = Some(p);
        app.update_settings(s)
    })
    .await
}
#[tauri::command]
fn history(c: S) -> Value {
    json!(c.app.history())
}
#[tauri::command]
fn clear_history(c: S) -> Res<()> {
    c.app.clear_history()
}

fn open_dir(app: &App) -> Res<()> {
    let dir = app.receive_dir().ok_or("destination_unusable")?;
    let dir = packetlink_core::store::Dest::open(&dir)?
        .path()
        .to_path_buf();
    let dir = dir
        .to_str()
        .and_then(|s| s.strip_prefix(r"\\?\"))
        .ok_or("destination_unusable")?
        .to_string();
    let explorer =
        Path::new(&std::env::var_os("SystemRoot").ok_or("internal")?).join("explorer.exe");
    std::process::Command::new(explorer)
        .arg(dir)
        .spawn()
        .map_err(|_| "internal")?;
    Ok(())
}
#[tauri::command]
async fn open_receive_dir(c: S<'_>) -> Res<()> {
    let app = c.app.clone();
    blocking(move || open_dir(&app)).await
}

/// A local file the user chooses to share or not. Holds no names, paths, addresses or keys.
#[tauri::command]
async fn export_diagnostics(h: AppHandle, w: WebviewWindow, c: S<'_>) -> Res<()> {
    let (app, data) = (c.app.clone(), c.data.clone());
    blocking(move || {
        let picked = h.dialog().file().set_parent(&w).set_file_name("packet-link-diagnostics.txt").blocking_save_file();
        let Some(p) = picked.and_then(|p| p.into_path().ok()) else { return Ok(()) };
        let s = app.settings();
        let (ok, refused) = app.net.bindings();
        let why: Vec<_> = refused.iter().map(|r| code(r.1)).collect();
        let mut out = format!(
            "Packet Link {}\nusable networks: {}\nrefused adapters: {why:?}\nchunk {} MiB, limit {} MB/s, quick max {} MiB\nWebView2: {}\n\n",
            env!("CARGO_PKG_VERSION"),
            ok.len(),
            s.chunk_mib,
            s.bandwidth_mb,
            s.quick_download_max_mib,
            tauri::webview_version().unwrap_or_default(),
        );
        for f in ["packetlink.old.log", "packetlink.log"] {
            out += &std::fs::read_to_string(data.join(f)).unwrap_or_default();
        }
        std::fs::write(p, out).map_err(|_| "write_failed".into())
    })
    .await
}

#[tauri::command]
async fn close_choice(
    h: AppHandle,
    w: WebviewWindow,
    c: S<'_>,
    exit: bool,
    remember: bool,
) -> Res<()> {
    if remember {
        let on_close = if exit { "exit" } else { "tray" }.to_string();
        c.app.update_settings(Settings {
            on_close,
            ..c.app.settings()
        })?;
    }
    if exit {
        quit(&h)
    } else {
        drop(w.hide())
    }
    Ok(())
}

/// Stops sharing and waits for the port before the process ends.
fn quit(h: &AppHandle) {
    let h = h.clone();
    tauri::async_runtime::spawn(async move {
        let c = h.state::<Ctx>();
        if !c.exiting.swap(true, SeqCst) {
            let _ = tokio::time::timeout(Duration::from_secs(5), c.server.stop(&c.app)).await;
            h.exit(0);
        }
    });
}

fn show(h: &AppHandle) {
    if let Some(w) = h.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Files from Send To or a second start only join the queue; the user still has to press Send.
fn queue_args(h: &AppHandle, args: impl Iterator<Item = PathBuf>) {
    let files: Vec<_> = args.filter(|a| a.is_absolute()).take(500).collect();
    if !files.is_empty() {
        let app = h.state::<Ctx>().app.clone();
        tauri::async_runtime::spawn_blocking(move || app.queue_paths(files));
        let _ = h.emit_to("main", "go", "send");
    }
}

fn tray_menu(h: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let en = h.state::<Ctx>().app.settings().lang == "en";
    let item = |id: &str, vi: &str, eng: &str| {
        MenuItem::with_id(h, id, if en { eng } else { vi }, true, None::<&str>)
    };
    Menu::with_items(
        h,
        &[
            &item("show", "Hiện Packet Link", "Show Packet Link")?,
            &item("send", "Gửi tệp…", "Send files…")?,
            &item("folder", "Mở thư mục nhận", "Open receive folder")?,
            &PredefinedMenuItem::separator(h)?,
            &item("disconnect", "Ngắt kết nối", "Disconnect")?,
            &item("stop", "Dừng chia sẻ", "Stop sharing")?,
            &PredefinedMenuItem::separator(h)?,
            &item("exit", "Thoát", "Exit")?,
        ],
    )
}
fn refresh_tray(h: &AppHandle) {
    if let (Some(t), Ok(m)) = (h.tray_by_id("main"), tray_menu(h)) {
        let _ = t.set_menu(Some(m));
    }
}

fn on_menu(h: &AppHandle, id: &str) {
    let c = h.state::<Ctx>();
    match id {
        "show" => show(h),
        "send" => {
            show(h);
            let _ = h.emit_to("main", "go", "send");
        }
        "folder" => drop(open_dir(&c.app)),
        "disconnect" => c.app.disconnect(None),
        "stop" => c.app.stop(None),
        "exit" => quit(h),
        _ => {}
    }
}

fn setup(h: &AppHandle) -> tauri::Result<()> {
    let w = WebviewWindowBuilder::new(h, "main", WebviewUrl::App("index.html".into()))
        .title("Packet Link")
        .inner_size(1060.0, 740.0)
        .min_inner_size(760.0, 560.0)
        .visible(!std::env::args().any(|a| a == "--hidden"))
        .additional_browser_args(WEBVIEW_ARGS)
        .incognito(true) // no Windows identity in the web runtime, nothing of it kept on disk
        // The privileged window can never leave the bundled pages.
        .on_navigation(|u| {
            matches!(
                (u.scheme(), u.host_str()),
                ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
            )
        })
        .build()?;
    let handle = h.clone();
    w.on_window_event(move |e| match e {
        WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
            queue_args(&handle, paths.clone().into_iter())
        }
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            match handle.state::<Ctx>().app.settings().on_close.as_str() {
                "exit" => quit(&handle),
                "tray" => drop(handle.get_webview_window("main").map(|w| w.hide())),
                _ => drop(handle.emit_to("main", "ask-close", ())),
            }
        }
        _ => {}
    });
    let mut tray = TrayIconBuilder::with_id("main")
        .menu(&tray_menu(h)?)
        .show_menu_on_left_click(false)
        .tooltip("Packet Link")
        .on_menu_event(|h, e| on_menu(h, e.id().as_ref()))
        .on_tray_icon_event(|t, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                show(t.app_handle());
            }
        });
    if let Some(i) = h.default_window_icon() {
        tray = tray.icon(i.clone());
    }
    tray.build(h)?;

    queue_args(h, std::env::args_os().skip(1).map(PathBuf::from));

    // Pushes state to the window at most five times a second and only when something changed.
    let h = h.clone();
    tauri::async_runtime::spawn(async move {
        let app = h.state::<Ctx>().app.clone();
        let mut changes = app.changes();
        let mut tip = String::new();
        while changes.changed().await.is_ok() {
            changes.borrow_and_update();
            let v = app.desktop_view();
            let en = app.settings().lang == "en";
            let now = match (v["share"].is_null(), v["share"]["session"].is_null()) {
                (true, _) => ["Packet Link: chưa chia sẻ", "Packet Link: not sharing"],
                (_, true) => [
                    "Packet Link: đang chia sẻ, chưa có thiết bị",
                    "Packet Link: sharing, no device",
                ],
                _ => ["Packet Link: đã kết nối", "Packet Link: connected"],
            }[usize::from(en)];
            if now != tip {
                tip = now.into();
                let _ = h.tray_by_id("main").map(|t| t.set_tooltip(Some(now)));
            }
            let _ = h.emit_to("main", "view", v);
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
    Ok(())
}

fn main() {
    let r = tauri::Builder::default()
        // Must be first: a second start hands its arguments to the running window of the same user session and ends.
        .plugin(tauri_plugin_single_instance::init(|h, args, _| {
            show(h);
            queue_args(h, args.into_iter().skip(1).map(PathBuf::from));
        }))
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            view,
            adapters,
            start,
            stop,
            suggest,
            new_qr,
            answer,
            disconnect,
            pick_files,
            pick_folder,
            paste_image,
            queue_remove,
            send,
            send_text,
            accept,
            reject,
            cancel,
            pause,
            clear_finished,
            info,
            set_settings,
            set_autostart,
            set_send_to,
            pick_receive_dir,
            pick_pem,
            history,
            clear_history,
            open_receive_dir,
            export_diagnostics,
            close_choice
        ])
        .setup(|a| {
            let data = a.path().app_local_data_dir()?;
            log::init(data.join("packetlink.log"));
            let app = App::new(Arc::new(WinNet::new()), data.clone());
            log::set_debug(app.settings().debug);
            a.manage(Ctx {
                app,
                server: Server::default(),
                data,
                exiting: AtomicBool::new(false),
            });
            setup(a.handle())?;
            Ok(())
        })
        .run(tauri::generate_context!());
    if r.is_err() {
        // Most likely WebView2 is missing. The log is the only place that can say so without a window.
        tracing::error!("the window could not be created; is the WebView2 runtime installed?");
        std::process::exit(1);
    }
}
