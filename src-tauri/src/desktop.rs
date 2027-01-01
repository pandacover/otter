mod clipboard;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WebviewWindowBuilder,
};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

pub struct Desktop {
    pub dir: PathBuf,
    pub bench: Option<PathBuf>,
    pub quitting: AtomicBool,
    pub ready: AtomicBool,
    pub tray: AtomicBool,
    focus: Mutex<Option<String>>,
}

impl Desktop {
    pub fn new(dir: PathBuf, bench: Option<PathBuf>) -> Self {
        Self {
            dir,
            bench,
            quitting: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            tray: AtomicBool::new(false),
            focus: Mutex::default(),
        }
    }
}

pub fn open(app: &AppHandle, thread: Option<String>) -> tauri::Result<()> {
    let state = app.state::<Desktop>();
    if let Some(win) = app.get_webview_window("main") {
        win.unminimize()?;
        win.show()?;
        state.tray.store(false, Ordering::SeqCst);
        if let Some(icon) = app.tray_by_id("zero") {
            icon.set_visible(false)?;
        }
        win.set_focus()?;
        if thread.is_some() {
            if state.ready.load(Ordering::SeqCst) {
                win.emit("zero:shell", json!({"kind":"focus","threadId":thread}))?;
            } else {
                *state.focus.lock().unwrap() = thread;
            }
        }
        return Ok(());
    }
    state.tray.store(false, Ordering::SeqCst);
    state.ready.store(false, Ordering::SeqCst);
    *state.focus.lock().unwrap() = thread;
    let mut config = app.config().app.windows[0].clone();
    #[cfg(feature = "smoke-test")]
    if crate::smoke_profile().is_some() {
        config.visible = false;
        config.focus = false;
    }
    if std::env::var("ZERO_BENCH").as_deref() == Ok("B") {
        config.url = tauri::WebviewUrl::App("blank.html".into());
    }
    WebviewWindowBuilder::from_config(app, &config)?
        // Prefer compact V8 code and heaps for the conversation surface.
        // Preview pages run in their own environment with the normal runtime policy.
        .additional_browser_args("--js-flags=--optimize-for-size")
        .on_navigation(|url| {
            let origin = url.origin().ascii_serialization();
            origin == "http://tauri.localhost"
                || origin == "https://tauri.localhost"
                || (cfg!(debug_assertions) && origin == "http://127.0.0.1:1420")
        })
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .build()?;
    Ok(())
}

pub fn activate(app: &AppHandle, thread: Option<String>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(e) = open(&handle, thread) {
            handle
                .dialog()
                .message(e.to_string())
                .title("Could not open Zero")
                .show(|_| {});
        }
    });
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "open", "Open Zero", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Zero", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    TrayIconBuilder::with_id("zero")
        .icon(app.default_window_icon().expect("bundled icon").clone())
        .tooltip("Zero")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray,event|{
            if matches!(event,TrayIconEvent::Click{button:MouseButton::Left,button_state:MouseButtonState::Up,..}){
                activate(tray.app_handle(),None);
            }
        })
        .on_menu_event(|app,event|match event.id.as_ref(){
            "open"=>activate(app,None),
            "quit"=> {
                if crate::busy(app) {
                    let handle=app.clone();
                    app.dialog().message("Active work will stop and scheduled checks will pause until Zero reopens.")
                        .title("Quit Zero?").buttons(tauri_plugin_dialog::MessageDialogButtons::OkCancelCustom("Stop and quit".into(),"Cancel".into()))
                        .show(move |confirmed|if confirmed {quit_app(&handle)});
                } else {quit_app(app)}
            }
            _=>{}
        })
        .build(app)?.set_visible(false)?;
    Ok(())
}

pub fn quit_app(app: &AppHandle) {
    if app.state::<Desktop>().quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    app.state::<Desktop>().tray.store(false, Ordering::SeqCst);
    app.exit(0)
}

pub fn to_tray(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<Desktop>();
    let icon = app.tray_by_id("zero").ok_or("Tray unavailable")?;
    icon.set_visible(true).map_err(|e| e.to_string())?;
    if let Some(w) = app.get_webview_window("main") {
        w.hide().map_err(|e| e.to_string())?;
    }
    state.tray.store(true, Ordering::SeqCst);
    Ok(())
}

pub fn toast(
    app: &AppHandle,
    title: &str,
    body: &str,
    thread: Option<String>,
) -> Result<(), String> {
    let state = app.state::<Desktop>();
    if state.bench.is_some()
        || state.dir.join("notifications.off").exists()
        || app
            .get_webview_window("main")
            .is_some_and(|w| w.is_focused().unwrap_or(false))
    {
        return Ok(());
    }
    let handle = app.clone();
    tauri_winrt_notification::Toast::new(&app.config().identifier)
        .title(title)
        .text1(body)
        .on_activated(move |_| {
            activate(&handle, thread.clone());
            Ok(())
        })
        .show()
        .map_err(|e| e.to_string())
}

// Resolve trusted Windows install locations. Never use a command, working
// directory or executable supplied by a project, file link or webview.
fn editor_binary(editor: &str) -> Option<PathBuf> {
    let roots = ["ProgramFiles", "LOCALAPPDATA"];
    let relative = match editor {
        "vscode" => [
            "Microsoft VS Code/Code.exe",
            "Programs/Microsoft VS Code/Code.exe",
        ],
        "cursor" => ["Cursor/Cursor.exe", "Programs/cursor/Cursor.exe"],
        "zed" => ["Zed/bin/zed.exe", "Programs/Zed/bin/zed.exe"],
        "notepad" => {
            return std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .map(|p| p.join("System32/notepad.exe"))
                .filter(|p| p.is_absolute() && p.is_file())
        }
        _ => return None,
    };
    roots
        .into_iter()
        .zip(relative)
        .filter_map(|(root, path)| std::env::var_os(root).map(|v| PathBuf::from(v).join(path)))
        .find(|p| p.is_absolute() && p.is_file())
}
const FOLDER_EDITORS: [&str; 3] = ["vscode", "cursor", "zed"];

pub(crate) fn project_editors() -> Vec<&'static str> {
    FOLDER_EDITORS
        .into_iter()
        .filter(|id| editor_binary(id).is_some())
        .collect()
}

pub(crate) fn open_editor(path: &Path, editor: &str, line: Option<u64>) -> Result<(), String> {
    if !path.is_absolute() || !path.is_file() {
        return Err("Choose a regular file.".into());
    }
    launch_editor(path, editor, line, false)
}

fn launch_editor(path: &Path, editor: &str, line: Option<u64>, folder: bool) -> Result<(), String> {
    let exe = editor_binary(editor).ok_or(
        "Editor not installed in a standard location. Choose another in Settings → Workspace.",
    )?;
    let mut command = std::process::Command::new(&exe);
    command.current_dir(exe.parent().ok_or("Missing editor folder.")?);
    if editor == "zed" {
        // Use the bundled CLI without a transient console window.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
    }
    if !folder && editor != "notepad" {
        if editor != "zed" {
            command.arg("--goto");
        }
        command.arg(format!(
            "{}:{}",
            path.display(),
            line.filter(|v| *v > 0).unwrap_or(1)
        ));
    } else {
        command.arg(path);
    }
    command.spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn open_path(app: &AppHandle, path: &str, reveal: bool) -> Result<(), String> {
    if !reveal && (path.starts_with("https://") || path.starts_with("http://")) {
        let url = tauri::Url::parse(path).map_err(|_| "Invalid link")?;
        return app
            .opener()
            .open_url(url.as_str(), None::<&str>)
            .map_err(|e| e.to_string());
    }
    let file = Path::new(path);
    if !file.is_absolute() || !file.exists() {
        return Err("The path no longer exists.".into());
    }
    if reveal || file.is_dir() {
        app.opener()
            .reveal_item_in_dir(file)
            .map_err(|e| e.to_string())
    } else {
        open_editor(file, "notepad", None)
    }
}

pub async fn dispatch(app: AppHandle, action: &str, p: Value) -> Result<Value, String> {
    let state = app.state::<Desktop>();
    match action {
        "version" => {
            let version = app.package_info().version.to_string();
            Ok(json!(match option_env!("ZERO_BUILD_COMMIT") {
                Some(commit) => format!("{version} · {commit}"),
                None => version,
            }))
        }
        "ready" => {
            state.ready.store(true, Ordering::SeqCst);
            let focus = state.focus.lock().unwrap().take();
            let bench = std::env::var("ZERO_BENCH").ok();
            if let Some(dir) = &state.bench {
                crate::lab::ready(dir, &state.dir)?;
            }
            Ok(json!({"threadId":focus,"bench":bench,"smoke":crate::smoke_profile().is_some()}))
        }
        "close" => {
            match p["mode"].as_str() {
                Some("tray") => to_tray(&app)?,
                Some("quit") => quit_app(&app),
                Some("cancel") => {}
                _ => return Err("Unknown close mode.".into()),
            }
            Ok(Value::Null)
        }
        "clipboardFiles" => Ok(json!(clipboard::files()?)),
        "files" | "folder" => {
            let folder = action == "folder";
            tauri::async_runtime::spawn_blocking(move || {
                let win = app.get_webview_window("main").ok_or("Window closed")?;
                let picker = app.dialog().file().set_parent(&win);
                if folder {
                    Ok(json!(picker
                        .blocking_pick_folder()
                        .and_then(|f| f.into_path().ok())))
                } else {
                    Ok(json!(picker
                        .blocking_pick_files()
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|f| f.into_path().ok())
                        .collect::<Vec<_>>()))
                }
            })
            .await
            .map_err(|e| e.to_string())?
        }
        "editProject" => {
            // Resolve the saved checkout, never an arbitrary path or program from the webview.
            let id = p["threadId"].as_str().ok_or("Missing task.")?;
            let path = crate::session::thread_directory(id).await?;
            if !path.is_absolute() || !path.is_dir() {
                return Err("The workspace folder is unavailable.".into());
            }
            match p["editor"].as_str() {
                Some("explorer") => app
                    .opener()
                    .open_path(path.to_string_lossy().to_string(), None::<&str>)
                    .map_err(|e| e.to_string())?,
                Some(editor) if FOLDER_EDITORS.contains(&editor) => {
                    launch_editor(&path, editor, None, true)?
                }
                _ => return Err("Choose a folder editor or File Explorer.".into()),
            }
            Ok(Value::Null)
        }
        "editFile" => {
            let path = crate::git::workspace_item(&p).map_err(|e| format!("{e:#}"))?;
            open_editor(
                &path,
                p["editor"].as_str().unwrap_or("notepad"),
                p["line"].as_u64(),
            )?;
            Ok(Value::Null)
        }
        "copyFile" | "showFile" => {
            let path = crate::git::workspace_item(&p).map_err(|e| format!("{e:#}"))?;
            if action == "showFile" {
                app.opener()
                    .reveal_item_in_dir(path)
                    .map_err(|e| e.to_string())?;
            } else {
                if !path.is_file() {
                    return Err("Choose a regular file to copy.".into());
                }
                let window = app.get_webview_window("main").ok_or("Window closed")?;
                clipboard::copy(window.hwnd().map_err(|e| e.to_string())?.0, &path)?;
            }
            Ok(Value::Null)
        }
        "reveal" | "open" => {
            open_path(
                &app,
                p["path"].as_str().ok_or("Missing path")?,
                action == "reveal",
            )?;
            Ok(Value::Null)
        }
        "notify" => {
            toast(
                &app,
                p["title"].as_str().unwrap_or("Zero"),
                p["body"].as_str().unwrap_or("Task updated"),
                p["threadId"].as_str().map(str::to_owned),
            )?;
            Ok(Value::Null)
        }
        "notifications" => {
            let path = state.dir.join("notifications.off");
            if p["enabled"] == true {
                if path.exists() {
                    std::fs::remove_file(path).map_err(|e| e.to_string())?
                }
            } else {
                std::fs::write(path, []).map_err(|e| e.to_string())?
            }
            Ok(Value::Null)
        }
        _ => Err("Unknown desktop request.".into()),
    }
}
