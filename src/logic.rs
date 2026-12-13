//! Czysta logika bez Windowsa — testowana przez `rustc --test src/logic.rs`.

pub const HOME: &str = "https://igor.internal/newtab";
pub const SETTINGS: &str = "https://igor.internal/settings";

/// Zamienia tekst z paska adresu na URL albo zapytanie do Google.
pub fn to_url(input: &str) -> String {
    let s = input.trim();
    if s.is_empty() {
        return HOME.into();
    }
    let low = s.to_ascii_lowercase();
    if ["http://", "https://", "file://"].iter().any(|p| low.starts_with(p)) || low == "about:blank" {
        return s.into();
    }
    if low == "igor:settings" {
        return SETTINGS.into();
    }
    let host = s.split(['/', '?', '#']).next().unwrap_or("");
    let name = host.split(':').next().unwrap_or("");
    let local = name == "localhost" || name.parse::<std::net::Ipv4Addr>().is_ok();
    let dotted = name.contains('.') && !name.starts_with('.') && !name.ends_with('.');
    if !s.contains(' ') && !host.contains('@') && (local || dotted) {
        return format!("{}://{}", if local { "http" } else { "https" }, s);
    }
    format!("https://www.google.com/search?q={}", encode(s))
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or("", |x| x.1);
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let auth = auth.rsplit('@').next().unwrap_or("");
    auth.split(':').next().unwrap_or("")
}

/// Najczęstsze domeny reklam i trackerów — każda zablokowana to mniej RAM-u.
pub const BLOCKED: &[&str] = &[
    "doubleclick.net", "googlesyndication.com", "googleadservices.com", "google-analytics.com",
    "adservice.google.com", "amazon-adsystem.com", "adnxs.com", "criteo.com", "criteo.net",
    "taboola.com", "outbrain.com", "scorecardresearch.com", "hotjar.com", "pubmatic.com",
    "rubiconproject.com", "openx.net", "adform.net", "smartadserver.com", "gemius.pl",
    "quantserve.com", "moatads.com", "adsafeprotected.com",
];

pub fn is_blocked(url: &str) -> bool {
    let h = host_of(url).to_ascii_lowercase();
    BLOCKED.iter().any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

/// Na którym miejscu ma być przeciągana karta (liczone od jej środka).
pub fn drag_slot(center_x: f32, strip_x: f32, tab_w: f32, count: usize) -> usize {
    let i = ((center_x - strip_x) / tab_w).floor();
    (i.max(0.0) as usize).min(count.saturating_sub(1))
}

/// "v0.1.42" -> 42
pub fn build_of(tag: &str) -> Option<u32> {
    tag.strip_prefix("v0.1.")?.parse().ok()
}

/// Sprężyna jak w iOS: szybki start, miękkie wyhamowanie z lekkim odbiciem.
#[derive(Clone, Copy, Default)]
pub struct Spring {
    pub pos: f32,
    pub vel: f32,
    pub target: f32,
}

impl Spring {
    pub fn at(v: f32) -> Spring {
        Spring { pos: v, vel: 0.0, target: v }
    }
    pub fn snap(&mut self) {
        *self = Spring::at(self.target);
    }
    /// Zwraca true, dopóki coś się jeszcze rusza.
    pub fn step(&mut self, dt: f32) -> bool {
        // małe podkroki = stabilnie także po przycięciu klatki
        let mut left = dt.min(0.05);
        while left > 0.0 {
            let h = left.min(0.004);
            self.vel += ((self.target - self.pos) * 420.0 - self.vel * 33.0) * h;
            self.pos += self.vel * h;
            left -= h;
        }
        if (self.target - self.pos).abs() < 0.3 && self.vel.abs() < 8.0 {
            self.snap();
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls() {
        assert_eq!(to_url("youtube.com"), "https://youtube.com");
        assert_eq!(to_url("localhost:3000/a"), "http://localhost:3000/a");
        assert_eq!(to_url("192.168.0.1"), "http://192.168.0.1");
        assert_eq!(to_url("jak zrobić pierogi"), "https://www.google.com/search?q=jak+zrobi%C4%87+pierogi");
        assert_eq!(to_url("javascript:alert(1)"), "https://www.google.com/search?q=javascript%3Aalert%281%29");
        assert_eq!(to_url("  "), HOME);
    }
    #[test]
    fn blocking() {
        assert!(is_blocked("https://ad.doubleclick.net/x"));
        assert!(!is_blocked("https://example.com/?u=ad.doubleclick.net/"));
        assert!(!is_blocked("https://notdoubleclick.net/"));
    }
    #[test]
    fn spring_settles() {
        let mut s = Spring::at(0.0);
        s.target = 200.0;
        let mut max: f32 = 0.0;
        let mut frames = 0;
        while s.step(0.016) {
            max = max.max(s.pos);
            frames += 1;
            assert!(frames < 120);
        }
        assert_eq!(s.pos, 200.0);
        assert!(max > 200.0 && max < 210.0); // delikatne odbicie
    }
    #[test]
    fn drag_and_version() {
        assert_eq!(drag_slot(-50.0, 0.0, 100.0, 3), 0);
        assert_eq!(drag_slot(150.0, 0.0, 100.0, 3), 1);
        assert_eq!(drag_slot(999.0, 0.0, 100.0, 3), 2);
        assert_eq!(build_of("v0.1.42"), Some(42));
        assert_eq!(build_of("v2"), None);
    }
}
