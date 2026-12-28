use super::policy::{allowed, selection, Page};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::{run_return::EventLoopExtRunReturn, windows::EventLoopBuilderExtWindows},
    window::WindowBuilder,
};
use webview2_com::{
    BasicAuthenticationRequestedEventHandler, LaunchingExternalUriSchemeEventHandler,
    Microsoft::Web::WebView2::Win32::*, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, ScreenCaptureStartingEventHandler,
    WebResourceRequestedEventHandler,
};
use windows::core::{w, Interface, PWSTR};
use wry::{
    NewWindowResponse, PermissionResponse, WebContext, WebView, WebViewBuilder,
    WebViewBuilderExtWindows, WebViewExtWindows,
};

#[derive(Debug)]
pub enum Command {
    Close,
    Focus,
    Resize(u32, u32),
    Reload,
    Loaded(bool),
    Pick,
    Cancel,
    Result(u64, String),
    Blocked,
    #[cfg(test)]
    Inspect(std::sync::mpsc::Sender<String>),
    #[cfg(test)]
    Exercise(std::sync::mpsc::Sender<String>),
    #[cfg(test)]
    TryNavigation,
}

pub type Proxy = EventLoopProxy<Command>;

// All COM objects and callbacks stay on the owning STA. Configure before the
// first navigation. Missing security APIs abort creation, even on old runtimes.
fn restrict(view: &WebView, live: bool, profile: &Path) -> Result<()> {
    unsafe {
        // Environment variables or administrator policy can override the
        // requested user data folder. Refuse to navigate a shared profile.
        let mut folder = PWSTR::null();
        view.environment()
            .cast::<ICoreWebView2Environment7>()?
            .UserDataFolder(&mut folder)?;
        let actual = webview2_com::take_pwstr(folder);
        anyhow::ensure!(
            Path::new(&actual).canonicalize()? == profile.canonicalize()?,
            "The preview requires an isolated user data folder."
        );
        let core = view.webview();
        let settings = core.Settings()?;
        settings.SetIsScriptEnabled(live)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings
            .cast::<ICoreWebView2Settings3>()?
            .SetAreBrowserAcceleratorKeysEnabled(false)?;
        let privacy = settings.cast::<ICoreWebView2Settings4>()?;
        privacy.SetIsPasswordAutosaveEnabled(false)?;
        privacy.SetIsGeneralAutofillEnabled(false)?;
        view.controller()
            .cast::<ICoreWebView2Controller4>()?
            .SetAllowExternalDrop(false)?;
        let mut token = 0;
        core.cast::<ICoreWebView2_27>()?.add_ScreenCaptureStarting(
            &ScreenCaptureStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetCancel(true)?;
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetCancel(true)?
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.cast::<ICoreWebView2_18>()?
            .add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        core.cast::<ICoreWebView2_10>()?
            .add_BasicAuthenticationRequested(
                &BasicAuthenticationRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        if !live {
            let denied =
                view.environment()
                    .CreateWebResourceResponse(None, 403, w!("Forbidden"), w!(""))?;
            core.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
            core.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        args.SetResponse(&denied)?
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
    }
    Ok(())
}

pub fn run(
    profile: &Path,
    page: Page,
    size: (u32, u32),
    visible: bool,
    register: impl FnOnce(Proxy) -> bool,
    emit: impl Fn(Value),
) -> Result<()> {
    let mut events = EventLoopBuilder::<Command>::with_user_event()
        .with_any_thread(true)
        .build();
    let proxy = events.create_proxy();
    let origin = match &page {
        Page::Live(url) => Some(url.origin().ascii_serialization()),
        Page::Answer(_) => None,
        #[cfg(test)]
        Page::InteractiveFixture(_) => None,
    };
    let live = origin.is_some();
    let title = format!(
        "{}  —  Zero preview",
        origin.as_deref().unwrap_or("Offline visual")
    );
    let window = WindowBuilder::new()
        .with_title(title)
        .with_visible(false)
        .with_focused(false)
        .with_inner_size(LogicalSize::new(size.0, size.1))
        .build(&events)?;
    let mut context = WebContext::new(Some(profile.to_owned()));
    let blocked = proxy.clone();
    // NavigateToString is surfaced as a data: URL by WebView2. Only the
    // single initial, host-initiated navigation may consume this allowance.
    let initial = std::cell::Cell::new(true);
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_incognito(true)
        .with_browser_extensions_enabled(false)
        .with_clipboard(false)
        .with_default_context_menus(false)
        .with_hotkeys_zoom(false)
        .with_devtools(false)
        .with_focused(false)
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_permission_handler(|_| PermissionResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_navigation_handler(move |url| {
            let allow = if live {
                allowed(origin.as_deref(), &url)
            } else {
                initial.replace(false)
                    && (url.starts_with("data:text/html;charset=utf-8") || url == "about:blank")
            };
            if !allow {
                let _ = blocked.send_event(Command::Blocked);
            }
            allow
        })
        .build(&window)?;
    #[cfg(test)]
    let live = live || matches!(page, Page::InteractiveFixture(_));
    restrict(&view, live, profile)?;
    let loaded = proxy.clone();
    unsafe {
        let mut token = 0;
        view.webview().add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut success = Default::default();
                    args.IsSuccess(&mut success)?;
                    if !success.as_bool() {
                        let mut status = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
                        args.WebErrorStatus(&mut status)?;
                        if status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                            return Ok(());
                        }
                    }
                    let _ = loaded.send_event(Command::Loaded(success.as_bool()));
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    if !register(proxy.clone()) {
        return Ok(());
    }
    match page {
        Page::Live(url) => view.load_url(url.as_str())?,
        Page::Answer(html) => view.load_html(&html)?,
        #[cfg(test)]
        Page::InteractiveFixture(html) => view.load_html(&html)?,
    }
    let focus = || {
        if visible {
            window.set_minimized(false);
            window.set_focus();
            let _ = view.focus();
        }
    };
    window.set_visible(visible);
    let mut generation = 0;
    let mut pending = false;
    let mut deadline = None;
    let mut next = Instant::now();
    let stop = || {
        let _ = view.evaluate_script("window.__zeroStopPicking?.()");
    };
    let mut last_warning = None;
    const POLL: &str = "typeof window.__zeroPick === 'undefined' ? false : window.__zeroPick";
    #[cfg(test)]
    const INSPECT: &str = "[document.body.innerText,typeof window.ipc,typeof window.__TAURI_INTERNALS__,typeof window.bad,innerWidth]";
    events.run_return(|event, _, flow| {
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            }
            | Event::UserEvent(Command::Close) => {
                *flow = ControlFlow::Exit;
                return;
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(size),
                ..
            } if size.width > 0 && size.height > 0 => {
                let size = size.to_logical::<u32>(window.scale_factor());
                emit(json!({"kind":"resize","width":size.width,"height":size.height}));
            }
            Event::UserEvent(Command::Loaded(true)) => emit(json!({"kind":"ready"})),
            Event::UserEvent(Command::Loaded(false)) => {
                emit(json!({"kind":"loadFailed","message":"Page unavailable. Check the address and make sure the server is running."}));
            }
            Event::UserEvent(Command::Reload) if live => {
                if view.reload().is_err() {
                    emit(json!({"kind":"loadFailed","message":"Reload failed. Close the preview and open it again."}));
                }
            }
            Event::UserEvent(Command::Focus) => focus(),
            Event::UserEvent(Command::Resize(w, h)) => {
                window.set_maximized(false);
                window.set_inner_size(LogicalSize::new(w, h));
            }
            Event::UserEvent(Command::Blocked) => {
                if last_warning.is_none_or(|last: Instant| last.elapsed() >= Duration::from_secs(1))
                {
                    emit(json!({"kind":"blocked"}));
                    last_warning = Some(Instant::now());
                }
            }
            Event::UserEvent(Command::Pick) if live => {
                generation += 1;
                pending = false;
                deadline = Some(Instant::now() + Duration::from_secs(30));
                next = Instant::now();
                view.evaluate_script(include_str!("pick.js")).ok();
                focus();
            }
            Event::UserEvent(Command::Cancel) if deadline.is_some() => {
                stop();
                deadline = None;
                emit(json!({"kind":"cancel"}));
            }
            Event::UserEvent(Command::Result(n, raw)) if n == generation && deadline.is_some() => {
                pending = false;
                if raw != "null" {
                    deadline = None;
                    stop();
                    if let Some(item) = selection(&raw) {
                        emit(json!({"kind":"selection","item":item}));
                    } else {
                        emit(json!({"kind":"cancel"}));
                    }
                }
            }
            #[cfg(test)]
            Event::UserEvent(Command::Inspect(tx)) => {
                view.evaluate_script_with_callback(INSPECT, move |data| {
                    let _ = tx.send(data);
                })
                .unwrap();
            }
            #[cfg(test)]
            Event::UserEvent(Command::TryNavigation) => {
                view.load_html("<p>forbidden replacement</p>").unwrap();
            }
            #[cfg(test)]
            Event::UserEvent(Command::Exercise(tx)) => {
                view.evaluate_script_with_callback(
                    "document.querySelector('p').click(); window.__zeroPick",
                    move |data| {
                        let _ = tx.send(data);
                    },
                )
                .unwrap();
            }
            _ => {}
        }
        *flow = ControlFlow::Wait;
        if let Some(end) = deadline {
            let now = Instant::now();
            if now >= end {
                stop();
                deadline = None;
                emit(json!({"kind":"cancel"}));
            } else {
                if now >= next && !pending {
                    let target = proxy.clone();
                    let n = generation;
                    pending = view
                        .evaluate_script_with_callback(POLL, move |raw| {
                            let _ = target.send_event(Command::Result(n, raw));
                        })
                        .is_ok();
                    next = now + Duration::from_millis(160);
                }
                *flow = ControlFlow::WaitUntil(if pending { end } else { next.min(end) });
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, thread};
    #[test]
    #[ignore = "Windows WebView2 integration, hidden synthetic document only"]
    fn isolated_window_lifecycle() {
        for interactive in [false, true, false] {
            let (send, recv) = mpsc::channel();
            let (notify, events) = mpsc::channel();
            let profile = tempfile::tempdir().unwrap();
            let path = profile.path().to_owned();
            let worker = thread::spawn(move || {
                let html = super::super::policy::answer(
                    r#"<meta http-equiv=refresh content="0;url=about:blank">
                       <script>window.bad=1;while(true){}</script>
                       <p id="target">isolation fixture</p>"#,
                )
                .unwrap();
                run(
                    &path,
                    if interactive {
                        Page::InteractiveFixture(html)
                    } else {
                        Page::Answer(html)
                    },
                    (500, 400),
                    false,
                    |proxy| send.send(proxy).is_ok(),
                    |event| {
                        let _ = notify.send(event);
                    },
                )
                .unwrap()
            });
            let proxy = recv.recv_timeout(Duration::from_secs(20)).unwrap();
            while events.recv_timeout(Duration::from_secs(10)).unwrap()["kind"] != "ready" {}
            proxy.send_event(Command::Resize(620, 400)).unwrap();
            let mut output = String::new();
            for _ in 0..20 {
                thread::sleep(Duration::from_millis(100));
                let (tx, rx) = mpsc::channel();
                proxy.send_event(Command::Inspect(tx)).unwrap();
                output = rx.recv_timeout(Duration::from_secs(3)).unwrap();
                if output.contains("isolation fixture") && output.contains("620") {
                    break;
                }
            }
            if interactive {
                let (picked, result) = mpsc::channel();
                proxy.send_event(Command::Pick).unwrap();
                proxy.send_event(Command::Exercise(picked)).unwrap();
                let raw = result.recv_timeout(Duration::from_secs(4)).unwrap();
                let item =
                    selection(&raw).unwrap_or_else(|| panic!("unexpected picker fixture {raw}"));
                assert_eq!(json!(item)["selector"], "#target");
                loop {
                    let event = events.recv_timeout(Duration::from_secs(4)).unwrap();
                    if event["kind"] == "selection" {
                        assert_eq!(event["item"]["selector"], "#target");
                        break;
                    }
                }
            }
            proxy.send_event(Command::TryNavigation).unwrap();
            while events.recv_timeout(Duration::from_secs(4)).unwrap()["kind"] != "blocked" {}
            let (tx, rx) = mpsc::channel();
            proxy.send_event(Command::Inspect(tx)).unwrap();
            assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), output);
            proxy.send_event(Command::Close).unwrap();
            worker.join().unwrap();
            let folder = profile.path().to_owned();
            super::super::cleanup(profile);
            assert!(!folder.exists(), "WebView2 profile survived close");
            assert_eq!(
                serde_json::from_str::<Value>(&output).unwrap(),
                json!([
                    "isolation fixture",
                    "undefined",
                    "undefined",
                    "undefined",
                    620
                ])
            );
        }
    }
}
