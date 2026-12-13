//! Auto-update z GitHub Releases. Repo wpisuje się samo przy budowaniu na GitHub Actions.
use crate::logic::build_of;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

pub const REPO: Option<&str> = match option_env!("IGOR_UPDATE_REPO") {
    Some(r) => Some(r),
    None => Some("mohamedrusek/Igor-Browser"),
};
pub const ASSET: &str = "IgorBrowser-Setup.exe";

pub fn current_build() -> u32 {
    option_env!("IGOR_BUILD").and_then(|s| s.parse().ok()).unwrap_or(0)
}

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { let _ = WinHttpCloseHandle(self.0); }
        }
    }
}

fn get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("https://").ok_or("tylko https")?;
    let (host, path) = rest.split_once('/').ok_or("zły adres")?;
    let e = |e: windows::core::Error| e.message();
    unsafe {
        let ses = Handle(WinHttpOpen(w!("IgorBrowser"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if ses.0.is_null() { return Err("brak sieci".into()); }
        let con = Handle(WinHttpConnect(ses.0, &HSTRING::from(host), 443, 0));
        if con.0.is_null() { return Err("brak połączenia".into()); }
        let req = Handle(WinHttpOpenRequest(con.0, w!("GET"), &HSTRING::from(format!("/{path}")), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if req.0.is_null() { return Err("błąd zapytania".into()); }
        WinHttpSendRequest(req.0, None, None, 0, 0, 0).map_err(e)?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(e)?;
        let (mut status, mut len, mut idx) = (0u32, 4u32, 0u32);
        WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut _ as _), &mut len, &mut idx).map_err(e)?;
        if status != 200 { return Err(format!("serwer odpowiedział {status}")); }
        let mut out = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(req.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut read).map_err(e)?;
            if read == 0 { return Ok(out); }
            out.extend_from_slice(&buf[..read as usize]);
            if out.len() > limit { return Err("plik za duży".into()); }
        }
    }
}

/// Ok(None) = masz najnowszą wersję; Ok(Some) = pobrany i sprawdzony instalator.
pub fn check_and_download() -> Result<Option<PathBuf>, String> {
    let repo = REPO.ok_or("ta kompilacja nie ma ustawionego źródła aktualizacji (patrz README)")?;
    let json = get(&format!("https://api.github.com/repos/{repo}/releases/latest"), 2 << 20)?;
    let rel: serde_json::Value = serde_json::from_slice(&json).map_err(|e| e.to_string())?;
    let build = rel["tag_name"].as_str().and_then(build_of).ok_or("nieznany numer wersji")?;
    if build <= current_build() { return Ok(None); }
    let asset = rel["assets"].as_array()
        .and_then(|a| a.iter().find(|x| x["name"] == ASSET))
        .ok_or("w wydaniu nie ma instalatora")?;
    let url = asset["browser_download_url"].as_str().ok_or("brak adresu")?;
    if !url.starts_with(&format!("https://github.com/{repo}/releases/download/")) {
        return Err("podejrzany adres pobierania".into());
    }
    let want = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).ok_or("brak sumy kontrolnej")?;
    let data = get(url, 50 << 20)?;
    let got: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if !got.eq_ignore_ascii_case(want) { return Err("suma kontrolna się nie zgadza".into()); }
    let dir = crate::store::dir("LOCALAPPDATA").join("update");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(ASSET);
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    Ok(Some(path))
}
