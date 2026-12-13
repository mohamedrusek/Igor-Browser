//! Natywny interfejs w stylu Safari rysowany Direct2D (programowo, bez zjadania VRAM).
use crate::app::{self, App};
use crate::logic::{host_of, Spring};
use std::cell::Cell;
use std::collections::HashMap;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, KillTimer, SetTimer, SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};
use windows_numerics::Vector2;

pub const TABS_H: f32 = 42.0;
pub const BAR_H: f32 = 46.0;
pub const FAV_H: f32 = 30.0;
pub const ANIM_TIMER: usize = 2;
const STRIP_X: f32 = 8.0;
const MAX_TAB: f32 = 220.0;

#[derive(Clone, Copy, Default)]
pub struct R { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl R {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> R { R { x, y, w, h } }
    pub fn has(&self, p: (f32, f32)) -> bool { p.0 >= self.x && p.0 < self.x + self.w && p.1 >= self.y && p.1 < self.y + self.h }
    fn d2d(&self) -> D2D_RECT_F { D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h } }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hit { Tab(u32), Close(u32), NewTab, Back, Forward, Reload, Star, Update, Downloads, Settings, Fav(usize), Field, Strip, None }

pub fn chrome_height(a: &App) -> f32 {
    if a.fullscreen.is_some() { 0.0 } else { TABS_H + BAR_H + if a.favorites.is_empty() { 0.0 } else { FAV_H } }
}

pub fn tab_width(a: &App, width: f32) -> f32 {
    ((width - STRIP_X - 44.0) / a.tabs.len().max(1) as f32).min(MAX_TAB)
}

pub fn strip_x() -> f32 { STRIP_X }

pub fn address_rect(width: f32) -> R {
    // wyśrodkowany pasek jak w Safari
    let w = (width - 260.0).min(720.0).max(160.0);
    let x = ((width - w) / 2.0).max(88.0);
    R::new(x, TABS_H + 7.0, w, 32.0)
}

/* ---------- animacje ---------- */

struct TabAnim { x: Spring, w: Spring, title: String }
struct Ghost { x: f32, w: Spring, full: f32, title: String }

#[derive(Default)]
pub struct Anim {
    tabs: HashMap<u32, TabAnim>,
    ghosts: Vec<Ghost>,
    pill: Option<(Spring, Spring)>,
    glow: HashMap<Hit, f32>, // płynne podświetlenia 0..1
    pub snap: bool,          // np. po zmianie rozmiaru okna
}

/// Aktualne (x, szerokość) karty — w trakcie animacji albo docelowe.
fn tab_pos(a: &App, i: usize, width: f32) -> (f32, f32) {
    let tw = tab_width(a, width);
    let id = a.tabs[i].id;
    let (mut x, w) = a.anim.tabs.get(&id).map_or((STRIP_X + i as f32 * tw, tw), |t| (t.x.pos, t.w.pos));
    // przeciągana karta trzyma się kursora bez opóźnienia
    if let Some(d) = a.drag.filter(|d| d.moved && d.id == id) {
        x = (d.x - d.grab).clamp(STRIP_X, STRIP_X + tw * (a.tabs.len() - 1) as f32);
    }
    (x, w.max(0.0))
}

/// Przesuwa animacje o `dt` sekund. Zwraca true, dopóki trwa ruch.
pub fn step(a: &mut App, width: f32, dt: f32, enabled: bool) -> bool {
    let snap = !enabled || std::mem::take(&mut a.anim.snap);
    let tw = tab_width(a, width);
    let first = a.anim.tabs.is_empty();
    let mut moving = false;

    let gone: Vec<u32> = a.anim.tabs.keys().copied().filter(|id| !a.tabs.iter().any(|t| t.id == *id)).collect();
    for id in gone {
        let t = a.anim.tabs.remove(&id).expect("anim");
        if !snap {
            a.anim.ghosts.push(Ghost { x: t.x.pos, w: Spring { target: 0.0, ..t.w }, full: t.w.pos.max(1.0), title: t.title });
        }
    }

    let dragged = a.drag.filter(|d| d.moved).map(|d| (d.id, (d.x - d.grab).clamp(STRIP_X, STRIP_X + tw * a.tabs.len().saturating_sub(1) as f32)));
    for (i, tab) in a.tabs.iter().enumerate() {
        let tx = STRIP_X + i as f32 * tw;
        let e = a.anim.tabs.entry(tab.id).or_insert_with(|| TabAnim {
            x: Spring::at(tx),
            w: Spring::at(if first { tw } else { 0.0 }), // nowa karta wyrasta
            title: String::new(),
        });
        if e.title != tab.title { e.title = tab.title.clone(); }
        e.x.target = tx;
        e.w.target = tw;
        if let Some((_, x)) = dragged.filter(|d| d.0 == tab.id) {
            e.x.pos = x; // po puszczeniu sprężyna zaczyna stąd
            e.x.vel = 0.0;
        }
        if snap { e.x.snap(); e.w.snap(); }
        moving |= e.x.step(dt) | e.w.step(dt);
    }

    a.anim.ghosts.retain_mut(|g| g.w.step(dt) && g.w.pos > 1.0 && !snap);
    moving |= !a.anim.ghosts.is_empty();

    // biała pigułka aktywnej karty płynnie przeskakuje między kartami
    if let Some(cur) = a.tabs.get(a.active) {
        let tx = STRIP_X + a.active as f32 * tw;
        let (px, pw) = a.anim.pill.get_or_insert((Spring::at(tx), Spring::at(tw)));
        px.target = tx;
        pw.target = tw;
        if let Some((_, x)) = dragged.filter(|d| d.0 == cur.id) {
            px.pos = x;
            px.vel = 0.0;
        }
        if snap { px.snap(); pw.snap(); }
        moving |= px.step(dt) | pw.step(dt);
    }

    // podświetlenia pod myszką i obwódka paska adresu
    let mut lit = Vec::new();
    if a.drag.is_none() {
        if let Some((h, _)) = items(a, width).into_iter().find(|(_, r)| r.has(a.hover)) { lit.push(h); }
    }
    if unsafe { GetFocus() } == a.edit { lit.push(Hit::Field); }
    for h in &lit { a.anim.glow.entry(*h).or_insert(0.0); }
    a.anim.glow.retain(|h, v| {
        let goal = if lit.contains(h) { 1.0 } else { 0.0 };
        *v += (goal - *v) * (dt * 18.0).min(1.0);
        if snap || (goal - *v).abs() < 0.02 { *v = goal; } else { moving = true; }
        *v > 0.0 || goal > 0.0
    });
    moving
}

fn fav_rects(a: &App, width: f32) -> Vec<R> {
    let mut x = 10.0;
    let mut out = Vec::new();
    for p in &a.favorites {
        let w = (p.title.chars().count() as f32 * 7.0 + 20.0).min(160.0);
        if x + w > width - 8.0 { break; }
        out.push(R::new(x, TABS_H + BAR_H + 1.0, w, 24.0));
        x += w + 4.0;
    }
    out
}

/// Wszystkie klikalne elementy (ta sama lista do rysowania i do myszki).
fn items(a: &App, width: f32) -> Vec<(Hit, R)> {
    let mut v = Vec::new();
    let mut end = STRIP_X;
    for (i, t) in a.tabs.iter().enumerate() {
        let (x, w) = tab_pos(a, i, width);
        end = end.max(x + w);
        let r = R::new(x, 6.0, (w - 4.0).max(0.0), TABS_H - 10.0);
        if w > 60.0 { v.push((Hit::Close(t.id), R::new(r.x + r.w - 27.0, r.y + 6.0, 20.0, 20.0))); }
        v.push((Hit::Tab(t.id), r));
    }
    v.push((Hit::NewTab, R::new(end + 2.0, 7.0, 30.0, 30.0)));
    let y = TABS_H + 8.0;
    let ad = address_rect(width);
    v.push((Hit::Back, R::new(12.0, y, 30.0, 30.0)));
    v.push((Hit::Forward, R::new(46.0, y, 30.0, 30.0)));
    v.push((Hit::Star, R::new(ad.x + ad.w - 58.0, ad.y + 4.0, 24.0, 24.0)));
    v.push((Hit::Reload, R::new(ad.x + ad.w - 30.0, ad.y + 4.0, 24.0, 24.0)));
    v.push((Hit::Settings, R::new(width - 40.0, y, 30.0, 30.0)));
    v.push((Hit::Downloads, R::new(width - 74.0, y, 30.0, 30.0)));
    if a.update_ready.is_some() { v.push((Hit::Update, R::new(width - 108.0, y, 30.0, 30.0))); }
    for (i, r) in fav_rects(a, width).into_iter().enumerate() { v.push((Hit::Fav(i), r)); }
    v
}

pub fn hit(a: &App, width: f32, p: (f32, f32)) -> Hit {
    if a.fullscreen.is_some() { return Hit::None; }
    // przeciągana karta nie zasłania samej siebie przy puszczaniu
    for (h, r) in items(a, width) {
        if r.has(p) { return h; }
    }
    if p.1 < TABS_H { Hit::Strip } else { Hit::None }
}

pub struct Theme { pub strip: u32, pub field: u32, pub chip: u32, pub tab: u32, pub edge: u32, pub hover: u32, pub fg: u32, pub mute: u32, pub line: u32 }
pub fn theme(dark: bool) -> Theme {
    if dark {
        Theme { strip: 0x1c1c1e, field: 0x2f2f32, chip: 0x262629, tab: 0x3d3d41, edge: 0x55555a, hover: 0x4a4a4f, fg: 0xf2f2f7, mute: 0x98989f, line: 0x2c2c2e }
    } else {
        Theme { strip: 0xf2f2f7, field: 0xe5e5ec, chip: 0xe9e9ef, tab: 0xffffff, edge: 0xffffff, hover: 0xd6d6de, fg: 0x1c1c1e, mute: 0x8e8e93, line: 0xdcdce2 }
    }
}

fn color(c: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: ((c >> 16) & 255) as f32 / 255.0, g: ((c >> 8) & 255) as f32 / 255.0, b: (c & 255) as f32 / 255.0, a: 1.0 }
}

pub struct Painter { rt: ID2D1DCRenderTarget, brush: ID2D1SolidColorBrush, left: IDWriteTextFormat, center: IDWriteTextFormat }

impl Painter {
    pub fn new() -> windows::core::Result<Painter> {
        unsafe {
            let f: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let rt = f.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                ..Default::default()
            })?;
            let brush = rt.CreateSolidColorBrush(&color(0), None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let make = |align| -> windows::core::Result<IDWriteTextFormat> {
                let t = dw.CreateTextFormat(w!("Segoe UI"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 12.5, w!("pl-PL"))?;
                t.SetTextAlignment(align)?;
                t.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                t.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(t)
            };
            Ok(Painter { left: make(DWRITE_TEXT_ALIGNMENT_LEADING)?, center: make(DWRITE_TEXT_ALIGNMENT_CENTER)?, rt, brush })
        }
    }

    fn fill(&self, r: R, radius: f32, c: u32) {
        self.fill_a(r, radius, c, 1.0);
    }
    fn fill_a(&self, r: R, radius: f32, c: u32, alpha: f32) {
        unsafe {
            self.brush.SetColor(&D2D1_COLOR_F { a: alpha, ..color(c) });
            self.rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &self.brush);
        }
    }
    fn stroke(&self, r: R, radius: f32, c: u32, alpha: f32, width: f32) {
        unsafe {
            self.brush.SetColor(&D2D1_COLOR_F { a: alpha, ..color(c) });
            self.rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &self.brush, width, None);
        }
    }
    /// Uniesiona „szklana” pigułka: miękki cień i jasna krawędź.
    fn raised(&self, r: R, t: &Theme) {
        for i in [3.0f32, 2.0, 1.0] {
            self.fill_a(R::new(r.x - i, r.y - i + 1.5, r.w + 2.0 * i, r.h + 2.0 * i), r.h / 2.0 + i, 0x000000, 0.025);
        }
        self.fill(r, r.h / 2.0, t.tab);
        self.stroke(r, r.h / 2.0, t.edge, 0.9, 1.0);
    }
    /// Zawartość karty: kółko z literą i tytuł.
    fn tab_label(&self, r: R, letter: &str, title: &str, asleep: bool, t: &Theme) {
        if r.w < 30.0 { return; }
        let icon = R::new(r.x + 8.0, r.y + (r.h - 18.0) / 2.0, 18.0, 18.0);
        self.fill(icon, 9.0, if asleep { t.hover } else { 0x0a84ff });
        self.text(letter, icon, if asleep { t.mute } else { 0xffffff }, true);
        if r.w > 90.0 {
            self.text(title, R::new(r.x + 33.0, r.y, r.w - 62.0, r.h), if asleep { t.mute } else { t.fg }, false);
        }
    }
    fn line(&self, a: (f32, f32), b: (f32, f32), c: u32) {
        unsafe {
            self.brush.SetColor(&color(c));
            self.rt.DrawLine(Vector2 { X: a.0, Y: a.1 }, Vector2 { X: b.0, Y: b.1 }, &self.brush, 1.6, None);
        }
    }
    fn lines(&self, pts: &[(f32, f32)], c: u32) {
        for s in pts.windows(2) { self.line(s[0], s[1], c); }
    }
    fn text(&self, s: &str, r: R, c: u32, centered: bool) {
        let wide: Vec<u16> = s.chars().take(200).collect::<String>().encode_utf16().collect();
        unsafe {
            self.brush.SetColor(&color(c));
            self.rt.DrawText(&wide, if centered { &self.center } else { &self.left }, &r.d2d(), &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// Rysuje tylko pasek na górze, do bufora w pamięci (bez migotania).
    pub fn paint(&self, hwnd: HWND, dc: HDC, scale: f32) {
        let mut rc = RECT::default();
        unsafe { let _ = GetClientRect(hwnd, &mut rc); }
        let width = rc.right as f32 / scale;
        app::with(|a| {
            step(a, width, 0.0, animations_on(a.settings.animations));
            let h = (chrome_height(a) * scale).ceil() as i32;
            if h == 0 || rc.right <= 0 { return; }
            unsafe {
                let mem = CreateCompatibleDC(Some(dc));
                let bmp = CreateCompatibleBitmap(dc, rc.right, h);
                let old = SelectObject(mem, bmp.into());
                if self.rt.BindDC(mem, &RECT { left: 0, top: 0, right: rc.right, bottom: h }).is_ok() {
                    self.rt.SetDpi(96.0 * scale, 96.0 * scale);
                    self.rt.BeginDraw();
                    self.draw(a, width);
                    let _ = self.rt.EndDraw(None, None);
                }
                let _ = BitBlt(dc, 0, 0, rc.right, h, Some(mem), 0, 0, SRCCOPY);
                SelectObject(mem, old);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem);
            }
        });
    }

    fn draw(&self, a: &App, width: f32) {
        let t = theme(a.settings.dark);
        let h = chrome_height(a);
        let glow = |k: Hit| a.anim.glow.get(&k).copied().unwrap_or(0.0);
        self.fill(R::new(0.0, 0.0, width, h), 0.0, t.strip);
        self.fill(R::new(0.0, h - 1.0, width, 1.0), 0.0, t.line);
        let ad = address_rect(width);
        self.fill(ad, ad.h / 2.0, t.field);
        let focus = glow(Hit::Field);
        if focus > 0.0 {
            let grow = 3.0 - 2.0 * focus; // obwódka „zaciska się” przy kliknięciu
            self.stroke(R::new(ad.x - grow, ad.y - grow, ad.w + 2.0 * grow, ad.h + 2.0 * grow), ad.h / 2.0 + grow, 0x0a84ff, focus, 1.8);
        }

        // zamykane karty znikają pod resztą
        for g in &a.anim.ghosts {
            let r = R::new(g.x, 6.0, (g.w.pos - 4.0).max(0.0), TABS_H - 10.0);
            let fade = (g.w.pos / g.full).clamp(0.0, 1.0);
            self.fill_a(r, r.h / 2.0, t.chip, fade);
            if fade > 0.4 { self.tab_label(r, "·", &g.title, true, &t); }
        }

        let mut list = items(a, width);
        let dragged = a.drag.filter(|d| d.moved).map(|d| d.id);
        // najpierw tła kart, potem pigułka aktywnej, na końcu napisy i przyciski
        for (what, r) in &list {
            if let Hit::Tab(id) = what {
                if a.current().map(|c| c.id) != Some(*id) {
                    self.fill(*r, r.h / 2.0, t.chip);
                    self.fill_a(*r, r.h / 2.0, t.hover, glow(*what) * 0.6);
                }
            }
        }
        if let Some((px, pw)) = &a.anim.pill {
            let r = match dragged.filter(|d| a.current().map(|c| c.id) == Some(*d)) {
                Some(_) => list.iter().find(|(h, _)| Some(*h) == a.current().map(|c| Hit::Tab(c.id))).map(|x| x.1),
                None => Some(R::new(px.pos, 6.0, (pw.pos - 4.0).max(0.0), TABS_H - 10.0)),
            };
            if let Some(r) = r { self.raised(r, &t); }
        }
        // przeciąganą kartę rysujemy na końcu, żeby była na wierzchu
        if let Some(d) = dragged {
            list.sort_by_key(|(h, _)| matches!(h, Hit::Tab(id) | Hit::Close(id) if *id == d));
        }
        // karta przed swoim krzyżykiem
        let mut i = 0;
        while i + 1 < list.len() {
            if let (Hit::Close(x), Hit::Tab(y)) = (list[i].0, list[i + 1].0) {
                if x == y { list.swap(i, i + 1); i += 1; }
            }
            i += 1;
        }
        let cur = a.current();
        for (what, r) in list {
            let hover = glow(what);
            let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            match what {
                Hit::Tab(id) => {
                    let Some(tab) = a.tabs.iter().find(|x| x.id == id) else { continue };
                    let active = cur.map(|c| c.id) == Some(id);
                    let asleep = !active && (tab.view.is_none() || tab.suspended);
                    let letter = if tab.loading { "…".into() } else {
                        host_of(&tab.url).trim_start_matches("www.").chars().next().unwrap_or('I').to_uppercase().to_string()
                    };
                    self.tab_label(r, &letter, &tab.title, asleep, &t);
                }
                Hit::Close(_) => {
                    self.fill_a(r, r.h / 2.0, t.hover, hover);
                    self.line((cx - 3.5, cy - 3.5), (cx + 3.5, cy + 3.5), t.mute);
                    self.line((cx + 3.5, cy - 3.5), (cx - 3.5, cy + 3.5), t.mute);
                }
                Hit::Fav(i) => {
                    self.fill(r, r.h / 2.0, t.chip);
                    self.fill_a(r, r.h / 2.0, t.hover, hover);
                    if let Some(p) = a.favorites.get(i) { self.text(&p.title, R::new(r.x + 10.0, r.y, r.w - 18.0, r.h), t.fg, false); }
                }
                _ => {
                    self.fill_a(r, r.h / 2.0, t.hover, hover);
                    let on = match what {
                        Hit::Back => cur.is_some_and(|c| c.can_back),
                        Hit::Forward => cur.is_some_and(|c| c.can_forward),
                        _ => true,
                    };
                    let c = if on { t.fg } else { t.mute };
                    match what {
                        Hit::NewTab => { self.line((cx - 6.0, cy), (cx + 6.0, cy), c); self.line((cx, cy - 6.0), (cx, cy + 6.0), c); }
                        Hit::Back => self.lines(&[(cx + 3.0, cy - 7.0), (cx - 4.0, cy), (cx + 3.0, cy + 7.0)], c),
                        Hit::Forward => self.lines(&[(cx - 3.0, cy - 7.0), (cx + 4.0, cy), (cx - 3.0, cy + 7.0)], c),
                        Hit::Reload => {
                            let pts: Vec<_> = (0..=10).map(|i| { let g = (-20.0 + i as f32 * 30.0).to_radians(); (cx + 6.0 * g.cos(), cy + 6.0 * g.sin()) }).collect();
                            self.lines(&pts, c);
                            self.lines(&[(cx + 7.5, cy - 7.0), (cx + 5.6, cy - 2.0), (cx + 1.0, cy - 3.5)], c);
                        }
                        Hit::Star => {
                            let fav = cur.is_some_and(|x| a.favorites.iter().any(|p| p.url == x.url));
                            let pts: Vec<_> = (0..=10).map(|i| { let g = (-90.0 + i as f32 * 36.0).to_radians(); let k = if i % 2 == 0 { 7.5 } else { 3.3 }; (cx + k * g.cos(), cy + 0.5 + k * g.sin()) }).collect();
                            self.lines(&pts, if fav { 0x0a84ff } else { t.mute });
                        }
                        Hit::Downloads => { self.line((cx, cy - 7.0), (cx, cy + 3.0), c); self.lines(&[(cx - 4.0, cy - 1.0), (cx, cy + 3.0), (cx + 4.0, cy - 1.0)], c); self.line((cx - 7.0, cy + 7.0), (cx + 7.0, cy + 7.0), c); }
                        Hit::Settings => for dx in [-6.0f32, 0.0, 6.0] { self.fill(R::new(cx + dx - 1.6, cy - 1.6, 3.2, 3.2), 1.6, c); },
                        Hit::Update => { self.fill(R::new(cx - 10.0, cy - 10.0, 20.0, 20.0), 10.0, 0x0a84ff); self.line((cx, cy + 5.0), (cx, cy - 5.0), 0xffffff); self.lines(&[(cx - 4.0, cy - 1.0), (cx, cy - 5.0), (cx + 4.0, cy - 1.0)], 0xffffff); }
                        _ => {}
                    }
                }
            }
        }
    }
}

thread_local! {
    static TICKING: Cell<bool> = const { Cell::new(false) };
}

/// Przerysuj i uruchom zegar animacji (sam się wyłącza, gdy nic się nie rusza).
pub fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
        if !hwnd.is_invalid() && !TICKING.replace(true) {
            SetTimer(Some(hwnd), ANIM_TIMER, 10, None);
        }
    }
}

pub fn stop_ticking(hwnd: HWND) {
    TICKING.set(false);
    unsafe { let _ = KillTimer(Some(hwnd), ANIM_TIMER); }
}

/// Czy animować — szanujemy też systemowy wyłącznik animacji w Windows.
pub fn animations_on(setting: bool) -> bool {
    let mut system = windows::core::BOOL(1);
    unsafe { let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut system as *mut _ as _), Default::default()); }
    setting && system.as_bool()
}

pub fn set_title(hwnd: HWND, title: &str) {
    unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowTextW(hwnd, &HSTRING::from(format!("{title} - Igor Browser"))); }
}
