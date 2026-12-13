//! Stan aplikacji. Zasada: borrow tylko na czytanie/zmianę danych,
//! wywołania WinAPI/COM robimy już po jego oddaniu (bo potrafią wejść z powrotem).
use crate::logic::HOME;
use crate::store::{self, Page, Session, Settings};
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Instant;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::Foundation::HWND;

pub struct Popup {
    pub args: ICoreWebView2NewWindowRequestedEventArgs,
    pub deferral: ICoreWebView2Deferral,
}

pub struct Tab {
    pub id: u32,
    pub url: String,
    pub title: String,
    pub controller: Option<ICoreWebView2Controller>,
    pub view: Option<ICoreWebView2>,
    pub creating: bool,
    pub popup: Option<Popup>,
    pub hidden_since: Option<Instant>,
    pub suspended: bool,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
}

#[derive(Clone, Copy)]
pub struct Drag {
    pub id: u32,
    pub grab: f32,  // gdzie w karcie złapano
    pub start: f32, // x myszy przy wciśnięciu
    pub x: f32,
    pub moved: bool,
}

pub struct App {
    pub hwnd: HWND,
    pub edit: HWND,
    pub env: Option<ICoreWebView2Environment>,
    pub env_failed: bool,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub next_id: u32,
    pub closed: Vec<Page>,
    pub settings: Settings,
    pub favorites: Vec<Page>,
    pub drag: Option<Drag>,
    pub anim: crate::ui::Anim,
    pub hover: (f32, f32),
    pub fullscreen: Option<windows::Win32::UI::WindowsAndMessaging::WINDOWPLACEMENT>,
    pub gaming: bool,
    pub update_ready: Option<PathBuf>,
    pub update_status: String,
    pub updating: bool,
    pub last_check: Option<Instant>,
    pub started: Instant,
    saved: RefCell<String>,
}

impl App {
    pub fn new() -> App {
        App {
            hwnd: HWND::default(), edit: HWND::default(), env: None, env_failed: false,
            tabs: Vec::new(), active: 0, next_id: 1, closed: Vec::new(),
            settings: store::load("settings.json"), favorites: store::load("favorites.json"),
            drag: None, anim: Default::default(), hover: (-1.0, -1.0), fullscreen: None, gaming: false,
            update_ready: None, update_status: String::new(), updating: false,
            last_check: None, started: Instant::now(), saved: RefCell::default(),
        }
    }

    pub fn make_tab(&mut self, url: &str, title: &str) -> Tab {
        let id = self.next_id;
        self.next_id += 1;
        let title = if title.is_empty() { if url == HOME { "Nowa karta" } else { url } } else { title };
        Tab {
            id, url: url.into(), title: title.into(), controller: None, view: None, creating: false,
            popup: None, hidden_since: Some(Instant::now()), suspended: false, loading: false,
            can_back: false, can_forward: false,
        }
    }

    pub fn tab(&mut self, id: u32) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn current(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn save_session(&self) {
        let tabs = self.tabs.iter().map(|t| Page { url: t.url.clone(), title: t.title.clone() }).collect();
        let session = Session { tabs, active: self.active };
        // na dysk tylko, gdy coś się zmieniło
        let now = serde_json::to_string(&session).unwrap_or_default();
        if *self.saved.borrow() != now {
            store::save("session.json", &session);
            *self.saved.borrow_mut() = now;
        }
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn init(a: App) {
    APP.with(|c| *c.borrow_mut() = Some(a));
}

pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|c| f(c.borrow_mut().as_mut().expect("app")))
}
