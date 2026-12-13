#![windows_subsystem = "windows"]
//! Igor Browser 0.1 DEV BUILD
mod app;
mod logic;
mod store;
mod ui;
mod update;
mod web;

use app::{App, Drag};
use logic::{HOME, SETTINGS};
use std::cell::{Cell, OnceCell};
use std::time::{Duration, Instant};
use ui::Hit;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("IgorBrowserWindow");
const WM_CMD: u32 = WM_APP + 1;
const WM_SHOW_TAB: u32 = WM_APP + 2;
const WM_CLOSE_TAB: u32 = WM_APP + 3;
const WM_UPDATE_DONE: u32 = WM_APP + 4;
const WM_RESTART_ENGINE: u32 = WM_APP + 5;

#[derive(Clone, Copy)]
pub enum Cmd { NewTab, CloseTab, Reopen, Next, Prev, Select(u8), Address, Reload, Back, Forward, Favorite, Downloads, Settings, Install }

impl Cmd {
    fn pack(self) -> usize {
        use Cmd::*;
        match self { NewTab => 1, CloseTab => 2, Reopen => 3, Next => 4, Prev => 5, Address => 6, Reload => 7, Back => 8, Forward => 9, Favorite => 10, Downloads => 11, Settings => 12, Install => 13, Select(n) => 100 + n as usize }
    }
    fn unpack(v: usize) -> Option<Cmd> {
        use Cmd::*;
        let all = [NewTab, CloseTab, Reopen, Next, Prev, Address, Reload, Back, Forward, Favorite, Downloads, Settings, Install];
        if v >= 100 { Some(Select((v - 100) as u8)) } else { all.get(v.wrapping_sub(1)).copied() }
    }
}

pub fn shortcut(vk: u16, ctrl: bool, shift: bool, alt: bool) -> Option<Cmd> {
    let key = VIRTUAL_KEY(vk);
    if alt && !ctrl {
        return match key { VK_D => Some(Cmd::Address), VK_LEFT => Some(Cmd::Back), VK_RIGHT => Some(Cmd::Forward), _ => None };
    }
    if ctrl && !alt {
        // Ctrl+Alt to AltGr (polskie znaki), dlatego wykluczone wyżej
        return match key {
            VK_T if shift => Some(Cmd::Reopen),
            VK_T => Some(Cmd::NewTab),
            VK_W | VK_F4 => Some(Cmd::CloseTab),
            VK_TAB if shift => Some(Cmd::Prev),
            VK_TAB => Some(Cmd::Next),
            VK_L => Some(Cmd::Address),
            VK_R => Some(Cmd::Reload),
            VK_D => Some(Cmd::Favorite),
            VK_J => Some(Cmd::Downloads),
            VK_OEM_COMMA => Some(Cmd::Settings),
            _ if (0x31..=0x39).contains(&vk) => Some(Cmd::Select((vk - 0x31) as u8)),
            _ => None,
        };
    }
    match key { VK_F5 => Some(Cmd::Reload), VK_F6 => Some(Cmd::Address), _ => None }
}

fn main_hwnd() -> HWND { app::with(|a| a.hwnd) }
fn post(msg: u32, w: usize) {
    unsafe { let _ = PostMessageW(Some(main_hwnd()), msg, WPARAM(w), LPARAM(0)); }
}
pub fn post_command(c: Cmd) { post(WM_CMD, c.pack()) }
pub fn post_show(id: u32) { post(WM_SHOW_TAB, id as usize) }
pub fn post_close(id: u32) { post(WM_CLOSE_TAB, id as usize) }
pub fn post_restart_engine() { post(WM_RESTART_ENGINE, 0) }

fn scale_of(hwnd: HWND) -> f32 {
    let d = unsafe { GetDpiForWindow(hwnd) };
    if d == 0 { 1.0 } else { d as f32 / 96.0 }
}

fn client(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe { let _ = GetClientRect(hwnd, &mut r); }
    r
}

thread_local! {
    static FONT: Cell<HFONT> = Cell::new(HFONT::default());
    static BRUSH: Cell<HBRUSH> = Cell::new(HBRUSH::default());
    static PAINTER: OnceCell<Option<ui::Painter>> = const { OnceCell::new() };
}

/// Układa pole adresu i widok aktywnej karty.
pub fn relayout() {
    let (hwnd, edit, ch, full, ctl) = app::with(|a| (a.hwnd, a.edit, ui::chrome_height(a), a.fullscreen.is_some(), a.current().and_then(|t| t.controller.clone())));
    let s = scale_of(hwnd);
    let rc = client(hwnd);
    if rc.right == 0 { return; }
    let ad = ui::address_rect(rc.right as f32 / s);
    let px = |v: f32| (v * s).round() as i32;
    unsafe {
        let _ = ShowWindow(edit, if full { SW_HIDE } else { SW_SHOW });
        let _ = MoveWindow(edit, px(ad.x + 18.0), px(ad.y + 7.0), px(ad.w - 82.0), px(19.0), true);
        if let Some(c) = ctl {
            let _ = c.SetBounds(RECT { left: 0, top: px(ch), right: rc.right, bottom: rc.bottom });
        }
    }
    ui::invalidate(hwnd);
}

/// Przerysowuje pasek; `url` = także podmień tekst w polu adresu.
pub fn refresh(url: bool) {
    let (hwnd, edit, cur) = app::with(|a| (a.hwnd, a.edit, a.current().map(|t| (t.url.clone(), t.title.clone()))));
    if let Some((u, title)) = cur {
        ui::set_title(hwnd, &title);
        if url || unsafe { GetFocus() } != edit {
            let shown = if u == HOME || u == SETTINGS { "" } else { &u };
            unsafe { let _ = SetWindowTextW(edit, &HSTRING::from(shown)); }
        }
    }
    ui::invalidate(hwnd);
}

/// Pokazuje aktywną kartę, chowa resztę. `reset_address` przy zmianie karty.
pub fn show_active(reset_address: bool) {
    let (hwnd, id, all) = app::with(|a| {
        let id = a.current().map(|t| t.id);
        let all: Vec<_> = a.tabs.iter_mut().filter_map(|t| {
            let on = Some(t.id) == id;
            if on { t.hidden_since = None; t.suspended = false; } else if t.hidden_since.is_none() { t.hidden_since = Some(Instant::now()); }
            Some((on, t.controller.clone()?, t.view.clone()?))
        }).collect();
        (a.hwnd, id, all)
    });
    let minimized = unsafe { IsIconic(hwnd).as_bool() };
    if let Some(id) = id { web::ensure_view(id); }
    // najpierw pokaż nową, potem chowaj stare — bez mrugnięcia
    relayout();
    for (on, c, v) in all.iter().filter(|x| x.0) { web::set_visible(c, v, *on && !minimized); }
    for (_, c, v) in all.iter().filter(|x| !x.0) { web::set_visible(c, v, false); }
    refresh(reset_address);
}

fn focus_address() {
    let edit = app::with(|a| a.edit);
    unsafe {
        let _ = SetFocus(Some(edit));
        SendMessageW(edit, 0x00B1 /* EM_SETSEL */, Some(WPARAM(0)), Some(LPARAM(-1)));
    }
}

fn focus_page() {
    let (hwnd, ctl) = app::with(|a| (a.hwnd, a.current().and_then(|t| t.controller.clone())));
    unsafe {
        match ctl {
            Some(c) => { let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC); }
            None => { let _ = SetFocus(Some(hwnd)); }
        }
    }
}

fn open_tab(url: &str) {
    app::with(|a| {
        let t = a.make_tab(url, "");
        a.tabs.push(t);
        a.active = a.tabs.len() - 1;
    });
    set_fullscreen(false);
    show_active(true);
    if url == HOME { focus_address(); }
}

fn close_tab(id: u32) {
    let (ctl, popup, empty, was_active, hwnd) = app::with(|a| {
        let Some(i) = a.tabs.iter().position(|t| t.id == id) else { return (None, None, false, false, a.hwnd) };
        let was_active = i == a.active;
        let mut t = a.tabs.remove(i);
        if t.url != HOME {
            a.closed.push(store::Page { url: t.url.clone(), title: t.title.clone() });
            if a.closed.len() > 20 { a.closed.remove(0); }
        }
        if i < a.active || a.active >= a.tabs.len() { a.active = a.active.saturating_sub(1); }
        (t.controller.take(), t.popup.take(), a.tabs.is_empty(), was_active, a.hwnd)
    });
    if let Some(p) = popup { web::finish_popup(p, None); }
    if let Some(c) = ctl { unsafe { let _ = c.Close(); } }
    if empty {
        unsafe { let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
        return;
    }
    if was_active { set_fullscreen(false); }
    show_active(was_active);
    if was_active { focus_page(); }
}

fn select(i: usize) {
    if app::with(|a| { let ok = i < a.tabs.len() && i != a.active; if ok { a.active = i; } ok }) {
        set_fullscreen(false);
        show_active(true);
        focus_page();
    }
}

fn navigate(url: &str) {
    let (id, view) = app::with(|a| {
        let i = a.active;
        match a.tabs.get_mut(i) { Some(t) => {
            t.url = url.into();
            if t.view.is_none() && url != HOME { t.title = url.into(); }
            (t.id, t.view.clone())
        } None => (0, None) }
    });
    match view {
        Some(v) => web::navigate_view(&v, url),
        None => web::ensure_view(id),
    }
    refresh(true);
    focus_page();
}

fn toggle_favorite() {
    app::with(|a| {
        let Some((url, title)) = a.current().map(|t| (t.url.clone(), t.title.clone())) else { return };
        if url == HOME || url == SETTINGS { return; }
        match a.favorites.iter().position(|p| p.url == url) {
            Some(i) => { a.favorites.remove(i); }
            None => a.favorites.push(store::Page { url, title }),
        }
        store::save("favorites.json", &a.favorites);
    });
    relayout();
}

fn run(cmd: Cmd) {
    let (view, id, active, n) = app::with(|a| (a.current().and_then(|t| t.view.clone()), a.current().map(|t| t.id), a.active, a.tabs.len()));
    match cmd {
        Cmd::NewTab => open_tab(HOME),
        Cmd::CloseTab => { if let Some(id) = id { close_tab(id) } }
        Cmd::Reopen => { if let Some(p) = app::with(|a| a.closed.pop()) { open_tab(&p.url) } }
        Cmd::Next => select((active + 1) % n.max(1)),
        Cmd::Prev => select((active + n.saturating_sub(1)) % n.max(1)),
        Cmd::Select(i) => select(if i == 8 { n.saturating_sub(1) } else { i as usize }),
        Cmd::Address => focus_address(),
        Cmd::Settings => match app::with(|a| a.tabs.iter().position(|t| t.url == SETTINGS)) {
            Some(i) => select(i),
            None => open_tab(SETTINGS),
        },
        Cmd::Favorite => toggle_favorite(),
        Cmd::Install => install_update(),
        Cmd::Reload => unsafe { if let Some(v) = view { let _ = v.Reload(); } },
        Cmd::Back => unsafe { if let Some(v) = view { let _ = v.GoBack(); } },
        Cmd::Forward => unsafe { if let Some(v) = view { let _ = v.GoForward(); } },
        Cmd::Downloads => unsafe {
            if let Some(v) = view.and_then(|v| v.cast::<ICoreWebView2_9>().ok()) { let _ = v.OpenDefaultDownloadDialog(); }
        },
    }
}

pub fn set_fullscreen(on: bool) {
    let (hwnd, saved) = app::with(|a| (a.hwnd, a.fullscreen));
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        if on && saved.is_none() {
            let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetWindowPlacement(hwnd, &mut place).is_ok() && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
                app::with(|a| a.fullscreen = Some(place));
                SetWindowLongPtrW(hwnd, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW.0 as isize));
                let r = mi.rcMonitor;
                let _ = SetWindowPos(hwnd, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED);
            }
        } else if !on {
            if let Some(place) = saved {
                app::with(|a| a.fullscreen = None);
                SetWindowLongPtrW(hwnd, GWL_STYLE, style | WS_OVERLAPPEDWINDOW.0 as isize);
                let _ = SetWindowPlacement(hwnd, &place);
                let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
            }
        }
    }
    relayout();
}

/// Czy inna aplikacja (gra) zajmuje cały ekran?
fn game_running(own: HWND) -> bool {
    unsafe {
        if matches!(SHQueryUserNotificationState(), Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN) { return true; }
        let f = GetForegroundWindow();
        if f.is_invalid() || f == own || f == GetDesktopWindow() || f == GetShellWindow() { return false; }
        let mut class = [0u16; 64];
        let n = GetClassNameW(f, &mut class) as usize;
        if matches!(String::from_utf16_lossy(&class[..n]).as_str(), "WorkerW" | "Progman") { return false; }
        let mut r = RECT::default();
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetWindowRect(f, &mut r).is_err() || !GetMonitorInfoW(MonitorFromWindow(f, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() { return false; }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

pub fn start_update_check() {
    let Some(hwnd) = app::with(|a| {
        if a.updating || a.update_ready.is_some() { return None; }
        a.updating = true;
        a.last_check = Some(Instant::now());
        a.update_status = "Sprawdzam…".into();
        Some(a.hwnd.0 as isize)
    }) else { return };
    std::thread::spawn(move || {
        let result = Box::new(update::check_and_download());
        unsafe { let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_UPDATE_DONE, WPARAM(0), LPARAM(Box::into_raw(result) as isize)); }
    });
}

fn install_update() {
    let (path, hwnd) = app::with(|a| { a.save_session(); (a.update_ready.clone(), a.hwnd) });
    let Some(path) = path else { return };
    if std::process::Command::new(path).args(["/S", "/UPDATE", "/RUN"]).spawn().is_ok() {
        unsafe { let _ = DestroyWindow(hwnd); }
    }
}

fn on_timer() {
    let (hwnd, game_mode, auto, last, started) = app::with(|a| (a.hwnd, a.settings.game_mode, a.settings.auto_update, a.last_check, a.started));
    let gaming = game_mode && game_running(hwnd);
    app::with(|a| a.gaming = gaming);
    web::save_memory(unsafe { IsIconic(hwnd).as_bool() });
    app::with(|a| a.save_session());
    ui::invalidate(hwnd);
    let due = match last { Some(t) => t.elapsed() > Duration::from_secs(6 * 3600), None => started.elapsed() > Duration::from_secs(10) };
    if auto && due && !gaming && update::REPO.is_some() { start_update_check(); }
}

pub fn theme_changed() {
    let (hwnd, edit, dark) = app::with(|a| (a.hwnd, a.edit, a.settings.dark));
    unsafe {
        let old = BRUSH.replace(CreateSolidBrush(bgr(ui::theme(dark).field)));
        let _ = DeleteObject(old.into());
        let on = windows::core::BOOL(dark as i32);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
        // pasek tytułu w kolorze paska kart (Windows 11)
        let caption = bgr(ui::theme(dark).strip);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
        let _ = InvalidateRect(Some(edit), None, true);
    }
    ui::invalidate(hwnd);
}

fn bgr(c: u32) -> COLORREF { COLORREF(((c & 0xff) << 16) | (c & 0xff00) | (c >> 16)) }

fn set_font(hwnd: HWND, edit: HWND) {
    let h = (15.0 * scale_of(hwnd)).round() as i32;
    unsafe {
        let font = CreateFontW(-h, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        let old = FONT.replace(font);
        if !old.is_invalid() { let _ = DeleteObject(old.into()); }
    }
}

fn mouse(hwnd: HWND, l: LPARAM) -> (f32, f32) {
    let s = scale_of(hwnd);
    ((l.0 & 0xffff) as i16 as f32 / s, ((l.0 >> 16) & 0xffff) as i16 as f32 / s)
}

fn width_of(hwnd: HWND) -> f32 { client(hwnd).right as f32 / scale_of(hwnd) }

fn on_mouse_down(hwnd: HWND, p: (f32, f32)) {
    let width = width_of(hwnd);
    match app::with(|a| ui::hit(a, width, p)) {
        Hit::Tab(id) => {
            let index = app::with(|a| {
                let i = a.tabs.iter().position(|t| t.id == id)?;
                let left = ui::strip_x() + i as f32 * ui::tab_width(a, width);
                a.drag = Some(Drag { id, grab: p.0 - left, start: p.0, x: p.0, moved: false });
                Some(i)
            });
            unsafe { SetCapture(hwnd); }
            if let Some(i) = index { select(i); }
        }
        Hit::Close(id) => close_tab(id),
        Hit::NewTab => run(Cmd::NewTab),
        Hit::Back => run(Cmd::Back),
        Hit::Forward => run(Cmd::Forward),
        Hit::Reload => run(Cmd::Reload),
        Hit::Star => run(Cmd::Favorite),
        Hit::Downloads => run(Cmd::Downloads),
        Hit::Settings => run(Cmd::Settings),
        Hit::Update => run(Cmd::Install),
        Hit::Fav(i) => { if let Some(url) = app::with(|a| a.favorites.get(i).map(|p| p.url.clone())) { navigate(&url) } }
        Hit::Field | Hit::Strip | Hit::None => {}
    }
}

fn on_mouse_move(hwnd: HWND, p: (f32, f32)) {
    let width = width_of(hwnd);
    app::with(|a| {
        a.hover = p;
        let tw = ui::tab_width(a, width);
        let n = a.tabs.len();
        let Some(mut d) = a.drag else { return };
        d.x = p.0;
        d.moved |= (p.0 - d.start).abs() > 2.0;
        a.drag = Some(d);
        if !d.moved { return; }
        let slot = logic::drag_slot(d.x - d.grab + tw / 2.0, ui::strip_x(), tw, n);
        if let Some(i) = a.tabs.iter().position(|t| t.id == d.id) {
            if i != slot {
                let t = a.tabs.remove(i);
                a.tabs.insert(slot, t);
                a.active = slot;
            }
        }
    });
    let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
    unsafe {
        let _ = TrackMouseEvent(&mut track);
        ui::invalidate(hwnd);
        let _ = UpdateWindow(hwnd); // rysuj od razu, karta trzyma się kursora
    }
}

thread_local! {
    static FRAME: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn animate(hwnd: HWND) {
    let now = Instant::now();
    let dt = FRAME.replace(Some(now)).map_or(0.016, |t| now.duration_since(t).as_secs_f32());
    let width = width_of(hwnd);
    let moving = app::with(|a| ui::step(a, width, dt, ui::animations_on(a.settings.animations)));
    if !moving {
        ui::stop_ticking(hwnd);
        FRAME.set(None);
    }
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
        let _ = UpdateWindow(hwnd);
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                PAINTER.with(|p| if let Some(p) = p.get_or_init(|| ui::Painter::new().ok()) { p.paint(hwnd, dc, scale_of(hwnd)) });
                let _ = EndPaint(hwnd, &ps);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                app::with(|a| a.anim.snap = true); // przy zmianie rozmiaru bez gonienia
                relayout();
                // zminimalizowane okno = aktywna karta też może odpocząć
                let cur = app::with(|a| {
                    let t = a.tabs.get_mut(a.active)?;
                    t.hidden_since = (wp.0 as u32 == SIZE_MINIMIZED).then(Instant::now);
                    if wp.0 as u32 != SIZE_MINIMIZED { t.suspended = false; }
                    Some((t.controller.clone()?, t.view.clone()?))
                });
                if let Some((c, v)) = cur { web::set_visible(&c, &v, wp.0 as u32 != SIZE_MINIMIZED); }
            }
            WM_MOVE | WM_MOVING => {
                if let Some(c) = app::with(|a| a.current().and_then(|t| t.controller.clone())) { let _ = c.NotifyParentWindowPositionChanged(); }
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_GETMINMAXINFO => {
                let s = scale_of(hwnd);
                let m = &mut *(lp.0 as *mut MINMAXINFO);
                m.ptMinTrackSize = POINT { x: (500.0 * s) as i32, y: (300.0 * s) as i32 };
            }
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                set_font(hwnd, app::with(|a| a.edit));
                relayout();
            }
            WM_LBUTTONDOWN => on_mouse_down(hwnd, mouse(hwnd, lp)),
            WM_LBUTTONDBLCLK => {
                let (p, w) = (mouse(hwnd, lp), width_of(hwnd));
                match app::with(|a| ui::hit(a, w, p)) { Hit::Strip => run(Cmd::NewTab), _ => on_mouse_down(hwnd, p) }
            }
            WM_MBUTTONUP => {
                let (p, w) = (mouse(hwnd, lp), width_of(hwnd));
                if let Hit::Tab(id) | Hit::Close(id) = app::with(|a| ui::hit(a, w, p)) { close_tab(id) }
            }
            WM_RBUTTONUP => {
                let (p, w) = (mouse(hwnd, lp), width_of(hwnd));
                if let Hit::Fav(i) = app::with(|a| ui::hit(a, w, p)) {
                    let menu = CreatePopupMenu().unwrap_or_default();
                    let _ = AppendMenuW(menu, MF_STRING, 1, w!("Usuń z ulubionych"));
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let url = app::with(|a| a.favorites.get(i).map(|p| p.url.clone()));
                    if TrackPopupMenu(menu, TPM_RETURNCMD, pt.x, pt.y, None, hwnd, None).0 == 1 {
                        app::with(|a| { a.favorites.retain(|p| Some(&p.url) != url.as_ref()); store::save("favorites.json", &a.favorites); });
                        relayout();
                    }
                    let _ = DestroyMenu(menu);
                }
            }
            WM_MOUSEMOVE => on_mouse_move(hwnd, mouse(hwnd, lp)),
            0x02A3 /* WM_MOUSELEAVE */ => { app::with(|a| a.hover = (-1.0, -1.0)); ui::invalidate(hwnd); }
            WM_LBUTTONUP => {
                let dragging = app::with(|a| a.drag.is_some());
                if dragging { let _ = ReleaseCapture(); }
            }
            WM_CAPTURECHANGED => {
                app::with(|a| a.drag = None);
                ui::invalidate(hwnd);
            }
            WM_CTLCOLOREDIT => {
                let t = app::with(|a| ui::theme(a.settings.dark));
                let dc = HDC(wp.0 as *mut _);
                SetTextColor(dc, bgr(t.fg));
                SetBkColor(dc, bgr(t.field));
                return LRESULT(BRUSH.get().0 as isize);
            }
            WM_SETFOCUS => focus_page(),
            WM_TIMER if wp.0 == ui::ANIM_TIMER => animate(hwnd),
            WM_TIMER => on_timer(),
            WM_COMMAND => {
                // EN_SETFOCUS / EN_KILLFOCUS paska adresu
                if matches!((wp.0 >> 16) as u32, 0x0100 | 0x0200) { ui::invalidate(hwnd); }
            }
            WM_CMD => { if let Some(c) = Cmd::unpack(wp.0) { run(c) } }
            WM_SHOW_TAB => show_active(true),
            WM_CLOSE_TAB => close_tab(wp.0 as u32),
            WM_UPDATE_DONE => {
                let result = *Box::from_raw(lp.0 as *mut Result<Option<std::path::PathBuf>, String>);
                app::with(|a| {
                    a.updating = false;
                    a.update_status = match result {
                        Ok(Some(p)) => { a.update_ready = Some(p); "Nowa wersja gotowa do instalacji".into() }
                        Ok(None) => "Masz najnowszą wersję".into(),
                        Err(e) => format!("Nie udało się: {e}"),
                    };
                });
                ui::invalidate(hwnd);
            }
            WM_RESTART_ENGINE => {
                let ctls = app::with(|a| {
                    a.env = None;
                    a.tabs.iter_mut().filter_map(|t| { t.view = None; t.creating = false; t.controller.take() }).collect::<Vec<_>>()
                });
                for c in ctls { let _ = c.Close(); }
                web::create_environment();
            }
            WM_COPYDATA => {
                // druga instancja przekazuje adres do otwarcia
                let d = &*(lp.0 as *const COPYDATASTRUCT);
                if d.dwData == 1 && !d.lpData.is_null() && d.cbData < 65536 {
                    let url = String::from_utf8_lossy(std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize)).into_owned();
                    let url = logic::to_url(&url);
                    if !url.starts_with("file:") { open_tab(&url); }
                    if IsIconic(hwnd).as_bool() { let _ = ShowWindow(hwnd, SW_RESTORE); }
                    let _ = SetForegroundWindow(hwnd);
                }
                return LRESULT(1);
            }
            WM_CLOSE => {
                // pobrana aktualizacja instaluje się po cichu przy zamykaniu
                let pending = app::with(|a| { a.save_session(); a.update_ready.clone().filter(|_| a.settings.auto_update) });
                if let Some(path) = pending {
                    let _ = std::process::Command::new(path).args(["/S", "/UPDATE"]).spawn();
                }
                let _ = DestroyWindow(hwnd);
            }
            WM_ENDSESSION => app::with(|a| a.save_session()),
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

/// Jedna instancja: druga tylko przekazuje adres i się zamyka.
fn hand_over(url: &str) -> bool {
    unsafe {
        let _mutex = CreateMutexW(None, false, w!("Local\\IgorBrowserSingle"));
        if GetLastError() != ERROR_ALREADY_EXISTS { return false; }
        for _ in 0..20 {
            if let Ok(other) = FindWindowW(CLASS, PCWSTR::null()) {
                let d = COPYDATASTRUCT { dwData: 1, cbData: url.len() as u32, lpData: url.as_ptr() as *mut _ };
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                SendMessageW(other, WM_COPYDATA, Some(WPARAM(0)), Some(LPARAM(&d as *const _ as isize)));
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }
}

fn main() -> windows::core::Result<()> {
    let arg = std::env::args().nth(1).unwrap_or_default();
    if hand_over(&arg) { return Ok(()); }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);

        let mut a = App::new();
        let session: store::Session = if a.settings.restore { store::load("session.json") } else { Default::default() };
        for p in &session.tabs {
            let t = a.make_tab(&p.url, &p.title);
            a.tabs.push(t);
        }
        a.active = session.active.min(a.tabs.len().saturating_sub(1));
        if !arg.is_empty() {
            let url = logic::to_url(&arg);
            let t = a.make_tab(&url, "");
            a.tabs.push(t);
            a.active = a.tabs.len() - 1;
        }
        if a.tabs.is_empty() {
            let t = a.make_tab(HOME, "");
            a.tabs.push(t);
        }
        app::init(a);

        let hwnd = CreateWindowExW(Default::default(), CLASS, w!("Igor Browser"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, None, None, Some(instance), None)?;
        let edit = CreateWindowExW(Default::default(), w!("EDIT"), w!(""), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            0, 0, 10, 10, Some(hwnd), None, Some(instance), None)?;
        app::with(|a| { a.hwnd = hwnd; a.edit = edit; });
        let hint: Vec<u16> = "Szukaj lub wpisz adres\0".encode_utf16().collect();
        SendMessageW(edit, 0x1501 /* EM_SETCUEBANNER */, Some(WPARAM(1)), Some(LPARAM(hint.as_ptr() as isize)));
        set_font(hwnd, edit);
        theme_changed();

        let s = scale_of(hwnd);
        let _ = SetWindowPos(hwnd, None, 0, 0, (1200.0 * s) as i32, (780.0 * s) as i32, SWP_NOMOVE | SWP_NOZORDER);
        let _ = ShowWindow(hwnd, SW_SHOWDEFAULT);
        refresh(true);
        relayout();
        web::create_environment();
        SetTimer(Some(hwnd), 1, 5000, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
                let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
                if let Some(c) = shortcut(msg.wParam.0 as u16, down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU)) {
                    run(c);
                    continue;
                }
                if msg.hwnd == edit {
                    match VIRTUAL_KEY(msg.wParam.0 as u16) {
                        VK_RETURN => {
                            let mut buf = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
                            let n = GetWindowTextW(edit, &mut buf) as usize;
                            let text = String::from_utf16_lossy(&buf[..n]);
                            if !text.trim().is_empty() { navigate(&logic::to_url(&text)); }
                            continue;
                        }
                        VK_ESCAPE => { focus_page(); refresh(true); continue; }
                        VK_A if down(VK_CONTROL) => { SendMessageW(edit, 0x00B1, Some(WPARAM(0)), Some(LPARAM(-1))); continue; }
                        _ => {}
                    }
                }
            }
            // kliknięcie w pasek adresu zaznacza całość, jak w Safari
            let select_all = msg.message == WM_LBUTTONDOWN && msg.hwnd == edit && GetFocus() != edit;
            if select_all { focus_address(); continue; }
            let _ = TranslateMessage(&msg);
            // Enter/Escape nie mają piszczeć w polu tekstowym
            if msg.message == WM_CHAR && msg.hwnd == edit && matches!(msg.wParam.0, 13 | 27 | 1) { continue; }
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
