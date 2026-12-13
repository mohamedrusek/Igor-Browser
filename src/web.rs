//! Silnik stron: WebView2 (ten sam, który Windows ma już w systemie).
use crate::app::{self, Popup};
use crate::logic::{self, SETTINGS};
use crate::store::{self, Page};
use crate::{ui, update};
use serde_json::{json, Value};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{w, Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::*;

const NEWTAB_HTML: &str = include_str!("pages/newtab.html");
const SETTINGS_HTML: &str = include_str!("pages/settings.html");

fn text(f: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut p = PWSTR::null();
    if f(&mut p).is_err() { return String::new(); }
    take_pwstr(p)
}

pub fn create_environment() {
    let options = CoreWebView2EnvironmentOptions::default();
    unsafe {
        // Limit procesów kart i cache — bez wyłączania zabezpieczeń.
        options.set_additional_browser_arguments("--renderer-process-limit=4 --disk-cache-size=157286400".into());
    }
    let options: ICoreWebView2EnvironmentOptions = options.into();
    let data = HSTRING::from(store::dir("LOCALAPPDATA").join("WebView2").as_os_str());
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(|res, env| {
        match (res, env) {
            (Ok(()), Some(env)) => {
                app::with(|a| a.env = Some(env));
                crate::show_active(false);
            }
            _ => no_runtime(),
        }
        Ok(())
    }));
    if unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &data, &options, &handler) }.is_err() {
        no_runtime();
    }
}

fn no_runtime() {
    let hwnd = app::with(|a| { a.env_failed = true; a.hwnd });
    unsafe {
        MessageBoxW(Some(hwnd), w!("Nie można uruchomić silnika stron.\n\nZainstaluj „Microsoft Edge WebView2 Runtime” ze strony:\nhttps://developer.microsoft.com/microsoft-edge/webview2/"), w!("Igor Browser"), MB_ICONWARNING);
    }
}

/// Tworzy widok karty dopiero wtedy, gdy jest potrzebny.
pub fn ensure_view(id: u32) {
    let Some((env, hwnd)) = app::with(|a| {
        let env = a.env.clone()?;
        let hwnd = a.hwnd;
        let t = a.tab(id)?;
        if t.view.is_some() || t.creating { return None; }
        t.creating = true;
        Some((env, hwnd))
    }) else { return };

    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |res, ctl| {
        let made = match (res, ctl) {
            (Ok(()), Some(c)) => unsafe { c.CoreWebView2() }.ok().map(|v| (c, v)),
            _ => None,
        };
        let Some((ctl, view)) = made else {
            let popup = app::with(|a| a.tab(id).and_then(|t| { t.creating = false; t.popup.take() }));
            if let Some(p) = popup { finish_popup(p, None); }
            return Ok(());
        };
        if app::with(|a| a.tab(id).is_none()) {
            unsafe { let _ = ctl.Close(); }
            return Ok(());
        }
        configure(id, &ctl, &view);
        let (url, popup) = app::with(|a| {
            let t = a.tab(id).expect("tab");
            t.creating = false;
            t.controller = Some(ctl.clone());
            t.view = Some(view.clone());
            t.suspended = false;
            (t.url.clone(), t.popup.take())
        });
        match popup {
            Some(p) => finish_popup(p, Some(&view)),
            None => navigate_view(&view, &url),
        }
        crate::show_active(false);
        Ok(())
    }));
    if unsafe { env.CreateCoreWebView2Controller(hwnd, &handler) }.is_err() {
        app::with(|a| if let Some(t) = a.tab(id) { t.creating = false });
    }
}

pub fn finish_popup(p: Popup, view: Option<&ICoreWebView2>) {
    unsafe {
        if let Some(v) = view { let _ = p.args.SetNewWindow(v); }
        let _ = p.args.SetHandled(true);
        let _ = p.deferral.Complete();
    }
}

pub fn navigate_view(view: &ICoreWebView2, url: &str) {
    unsafe { let _ = view.Navigate(&HSTRING::from(url)); }
}

fn configure(id: u32, ctl: &ICoreWebView2Controller, view: &ICoreWebView2) {
    let (dark, block, env) = app::with(|a| (a.settings.dark, a.settings.block_ads, a.env.clone()));
    apply_look(view, dark, block);
    let url = app::with(|a| a.tab(id).map(|t| t.url.clone())).unwrap_or_default();
    backdrop(ctl, &url);
    unsafe {
        let mut token = 0i64;
        if let Ok(s) = view.Settings() {
            let _ = s.SetIsStatusBarEnabled(true);
            let _ = s.SetAreDevToolsEnabled(true);
        }
        let mut filters: Vec<String> = vec!["https://igor.internal/*".into()];
        for d in logic::BLOCKED {
            filters.push(format!("*://{d}/*"));
            filters.push(format!("*://*.{d}/*"));
        }
        for f in filters {
            let _ = view.AddWebResourceRequestedFilter(&HSTRING::from(f), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
        }
        if let Some(env) = env {
            let h = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args { intercept(&env, &args); }
                Ok(())
            }));
            let _ = view.add_WebResourceRequested(&h, &mut token);
        }

        let h = SourceChangedEventHandler::create(Box::new(move |v, _| { if let Some(v) = v { sync(id, &v) } Ok(()) }));
        let _ = view.add_SourceChanged(&h, &mut token);
        let h = DocumentTitleChangedEventHandler::create(Box::new(move |v, _| { if let Some(v) = v { sync(id, &v) } Ok(()) }));
        let _ = view.add_DocumentTitleChanged(&h, &mut token);
        let h = HistoryChangedEventHandler::create(Box::new(move |v, _| { if let Some(v) = v { sync(id, &v) } Ok(()) }));
        let _ = view.add_HistoryChanged(&h, &mut token);
        let back = ctl.clone();
        let h = NavigationStartingEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args { backdrop(&back, &text(|p| args.Uri(p))); }
            loading(id, true);
            Ok(())
        }));
        let _ = view.add_NavigationStarting(&h, &mut token);
        let h = NavigationCompletedEventHandler::create(Box::new(move |v, _| {
            loading(id, false);
            if let Some(v) = v { sync(id, &v) }
            Ok(())
        }));
        let _ = view.add_NavigationCompleted(&h, &mut token);

        let h = NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut user = BOOL(0);
            args.IsUserInitiated(&mut user)?;
            if !user.as_bool() { return args.SetHandled(true); } // blokada wyskakujących okien
            let url = text(|p| args.Uri(p));
            let deferral = args.GetDeferral()?;
            let new_id = app::with(|a| {
                let mut t = a.make_tab(&url, "");
                t.popup = Some(Popup { args: args.clone(), deferral });
                let nid = t.id;
                let at = a.tabs.iter().position(|t| t.id == id).map_or(a.tabs.len(), |i| i + 1);
                a.tabs.insert(at, t);
                a.active = at;
                nid
            });
            crate::post_show(new_id);
            Ok(())
        }));
        let _ = view.add_NewWindowRequested(&h, &mut token);

        let h = WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
            crate::post_close(id);
            Ok(())
        }));
        let _ = view.add_WindowCloseRequested(&h, &mut token);

        let h = ContainsFullScreenElementChangedEventHandler::create(Box::new(move |v, _| {
            if let Some(v) = v {
                let mut full = BOOL(0);
                v.ContainsFullScreenElement(&mut full)?;
                crate::set_fullscreen(full.as_bool());
            }
            Ok(())
        }));
        let _ = view.add_ContainsFullScreenElementChanged(&h, &mut token);

        let h = WebMessageReceivedEventHandler::create(Box::new(move |v, args| {
            let (Some(v), Some(args)) = (v, args) else { return Ok(()) };
            // Tylko nasze strony mogą wydawać polecenia przeglądarce.
            if !text(|p| args.Source(p)).starts_with("https://igor.internal/") { return Ok(()); }
            if let Ok(m) = serde_json::from_str::<Value>(&text(|p| args.WebMessageAsJson(p))) {
                message(&v, &m);
            }
            Ok(())
        }));
        let _ = view.add_WebMessageReceived(&h, &mut token);

        let h = ProcessFailedEventHandler::create(Box::new(move |v, args| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(a) = args { a.ProcessFailedKind(&mut kind)?; }
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                crate::post_restart_engine();
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                if let Some(v) = v { v.Reload()?; }
            }
            Ok(())
        }));
        let _ = view.add_ProcessFailed(&h, &mut token);

        let h = AcceleratorKeyPressedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
            args.KeyEventKind(&mut kind)?;
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN { return Ok(()); }
            let mut vk = 0u32;
            args.VirtualKey(&mut vk)?;
            let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
            if let Some(cmd) = crate::shortcut(vk as u16, down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU)) {
                args.SetHandled(true)?;
                crate::post_command(cmd);
            }
            Ok(())
        }));
        let _ = ctl.add_AcceleratorKeyPressed(&h, &mut token);
    }
}

fn intercept(env: &ICoreWebView2Environment, args: &ICoreWebView2WebResourceRequestedEventArgs) {
    unsafe {
        let Ok(req) = args.Request() else { return };
        let url = text(|p| req.Uri(p));
        if url.starts_with("https://igor.internal/") {
            let html = if url.starts_with(SETTINGS) { SETTINGS_HTML } else { NEWTAB_HTML };
            let stream = SHCreateMemStream(Some(html.as_bytes()));
            let headers = w!("Content-Type: text/html; charset=utf-8\r\nX-Frame-Options: DENY\r\nCache-Control: no-store");
            if let Ok(r) = env.CreateWebResourceResponse(stream.as_ref(), 200, w!("OK"), headers) {
                let _ = args.SetResponse(&r);
            }
            return;
        }
        let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
        let _ = args.ResourceContext(&mut context);
        if context != COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT && app::with(|a| a.settings.block_ads) && logic::is_blocked(&url) {
            if let Ok(r) = env.CreateWebResourceResponse(None, 403, w!("Blocked"), w!("")) {
                let _ = args.SetResponse(&r);
            }
        }
    }
}

pub fn apply_look(view: &ICoreWebView2, dark: bool, block: bool) {
    unsafe {
        let Ok(v13) = view.cast::<ICoreWebView2_13>() else { return };
        let Ok(profile) = v13.Profile() else { return };
        let _ = profile.SetPreferredColorScheme(if dark { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK } else { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT });
        if let Ok(p3) = profile.cast::<ICoreWebView2Profile3>() {
            let _ = p3.SetPreferredTrackingPreventionLevel(if block { COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT } else { COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED });
        }
    }
}

fn backdrop(ctl: &ICoreWebView2Controller, url: &str) {
    let ours = url.starts_with("https://igor.internal/");
    let c = if ours { ui::theme(app::with(|a| a.settings.dark)).strip } else { 0xffffff };
    if let Ok(c2) = ctl.cast::<ICoreWebView2Controller2>() {
        unsafe { let _ = c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: (c >> 16) as u8, G: (c >> 8) as u8, B: c as u8 }); }
    }
}

fn loading(id: u32, on: bool) {
    let hwnd = app::with(|a| { if let Some(t) = a.tab(id) { t.loading = on; } a.hwnd });
    ui::invalidate(hwnd);
}

fn sync(id: u32, view: &ICoreWebView2) {
    let url = text(|p| unsafe { view.Source(p) });
    let title = text(|p| unsafe { view.DocumentTitle(p) });
    let (mut back, mut fwd) = (BOOL(0), BOOL(0));
    unsafe { let _ = view.CanGoBack(&mut back); let _ = view.CanGoForward(&mut fwd); }
    let changed = app::with(|a| {
        let Some(t) = a.tab(id) else { return false };
        let changed = t.url != url;
        if !url.is_empty() && url != "about:blank" { t.url = url.clone(); }
        if !title.is_empty() { t.title = title; }
        t.can_back = back.as_bool();
        t.can_forward = fwd.as_bool();
        changed
    });
    crate::refresh(changed && app::with(|a| a.current().map(|t| t.id) == Some(id)));
}

fn message(view: &ICoreWebView2, m: &Value) {
    let s = |k: &str| m[k].as_str().unwrap_or("").to_string();
    match s("cmd").as_str() {
        "state" => {}
        "go" => return navigate_view(view, &logic::to_url(&s("q"))),
        "settings" => return navigate_view(view, SETTINGS),
        "set" => {
            let v = &m["value"];
            app::with(|a| {
                let st = &mut a.settings;
                match s("key").as_str() {
                    "suspend_secs" => st.suspend_secs = v.as_u64().unwrap_or(30).clamp(5, 3600),
                    "discard_min" => st.discard_min = v.as_u64().unwrap_or(10).min(600),
                    "game_mode" => st.game_mode = v.as_bool().unwrap_or(true),
                    "block_ads" => st.block_ads = v.as_bool().unwrap_or(true),
                    "restore" => st.restore = v.as_bool().unwrap_or(true),
                    "dark" => st.dark = v.as_bool().unwrap_or(false),
                    "auto_update" => st.auto_update = v.as_bool().unwrap_or(true),
                    "animations" => st.animations = v.as_bool().unwrap_or(true),
                    _ => {}
                }
                store::save("settings.json", st);
            });
            let (views, dark, block) = app::with(|a| (a.tabs.iter().filter_map(|t| t.view.clone()).collect::<Vec<_>>(), a.settings.dark, a.settings.block_ads));
            for v in &views { apply_look(v, dark, block); }
            crate::theme_changed();
        }
        "unfav" => {
            let url = s("url");
            app::with(|a| { a.favorites.retain(|p: &Page| p.url != url); store::save("favorites.json", &a.favorites); });
            crate::refresh(false);
            crate::relayout();
        }
        "check_update" => crate::start_update_check(),
        "install_update" => return crate::post_command(crate::Cmd::Install),
        "clear_data" => unsafe {
            if let Ok(p) = view.cast::<ICoreWebView2_13>().and_then(|v| v.Profile()).and_then(|p| p.cast::<ICoreWebView2Profile2>()) {
                let v = view.clone();
                let h = ClearBrowsingDataCompletedHandler::create(Box::new(move |_| {
                    let _ = v.PostWebMessageAsJson(w!("{\"cleared\":true}"));
                    Ok(())
                }));
                let _ = p.ClearBrowsingDataAll(&h);
            }
            return;
        },
        _ => return,
    }
    send_state(view);
}

pub fn send_state(view: &ICoreWebView2) {
    let ram = memory_mb();
    let state = app::with(|a| {
        json!({
            "settings": a.settings,
            "favorites": a.favorites,
            "ram": ram,
            "tabs": a.tabs.len(),
            "asleep": a.tabs.iter().filter(|t| t.view.is_none() || t.suspended).count(),
            "build": update::current_build(),
            "update": a.update_status,
            "ready": a.update_ready.is_some(),
        })
    });
    unsafe { let _ = view.PostWebMessageAsJson(&HSTRING::from(state.to_string())); }
}

/// Prywatna pamięć przeglądarki i wszystkich procesów silnika, w MB.
pub fn memory_mb() -> u64 {
    let env = app::with(|a| a.env.clone());
    let mut pids = vec![unsafe { GetCurrentProcessId() }];
    unsafe {
        if let Some(list) = env.and_then(|e| e.cast::<ICoreWebView2Environment8>().ok()).and_then(|e| e.GetProcessInfos().ok()) {
            let mut n = 0u32;
            let _ = list.Count(&mut n);
            for i in 0..n {
                let mut pid = 0i32;
                if let Ok(p) = list.GetValueAtIndex(i) {
                    if p.ProcessId(&mut pid).is_ok() { pids.push(pid as u32); }
                }
            }
        }
        let mut total = 0usize;
        for pid in pids {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { continue };
            let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
            if GetProcessMemoryInfo(h, &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32).is_ok() {
                total += c.PrivateUsage;
            }
            let _ = CloseHandle(h);
        }
        (total / (1024 * 1024)) as u64
    }
}

/* ---------- oszczędzanie RAM ---------- */

pub fn set_visible(ctl: &ICoreWebView2Controller, view: &ICoreWebView2, visible: bool) {
    unsafe {
        let _ = ctl.SetIsVisible(visible);
        let mut audio = BOOL(0);
        if let Ok(v8) = view.cast::<ICoreWebView2_8>() { let _ = v8.IsDocumentPlayingAudio(&mut audio); }
        if let Ok(v19) = view.cast::<ICoreWebView2_19>() {
            let low = !visible && !audio.as_bool();
            let _ = v19.SetMemoryUsageTargetLevel(if low { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL });
        }
    }
}

/// Wołane co kilka sekund: usypia i zwalnia karty w tle.
pub fn save_memory(minimized: bool) {
    struct Job { id: u32, view: ICoreWebView2, age: u64, active: bool, suspended: bool }
    let (jobs, st, gaming) = app::with(|a| {
        let active = a.current().map(|t| t.id);
        let jobs: Vec<Job> = a.tabs.iter().filter_map(|t| {
            let is_active = Some(t.id) == active;
            if is_active && !minimized { return None; }
            Some(Job { id: t.id, view: t.view.clone()?, age: t.hidden_since?.elapsed().as_secs(), active: is_active, suspended: t.suspended })
        }).collect();
        (jobs, a.settings.clone(), a.gaming)
    });
    for j in jobs {
        let mut audio = BOOL(0);
        unsafe { if let Ok(v8) = j.view.cast::<ICoreWebView2_8>() { let _ = v8.IsDocumentPlayingAudio(&mut audio); } }
        if audio.as_bool() { continue; }
        let discard_after = if gaming { Some(60) } else { (st.discard_min > 0).then(|| st.discard_min * 60) };
        if !j.active && discard_after.is_some_and(|d| j.age >= d) {
            let ctl = app::with(|a| a.tab(j.id).and_then(|t| {
                t.view = None;
                t.suspended = false;
                t.can_back = false;
                t.can_forward = false;
                t.controller.take()
            }));
            if let Some(c) = ctl { unsafe { let _ = c.Close(); } }
        } else if !j.suspended && (gaming || j.age >= st.suspend_secs) {
            let Ok(v3) = j.view.cast::<ICoreWebView2_3>() else { continue };
            let id = j.id;
            let h = TrySuspendCompletedHandler::create(Box::new(move |_, ok| {
                app::with(|a| if let Some(t) = a.tab(id) { t.suspended = ok && t.hidden_since.is_some(); });
                Ok(())
            }));
            unsafe { let _ = v3.TrySuspend(&h); }
        }
    }
}
