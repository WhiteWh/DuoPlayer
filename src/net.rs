//! HTTPS GET through WinHTTP: the system's TLS, certificates and proxy settings, no extra
//! crates. Redirects (release downloads go to another host) are followed by WinHTTP.

use std::ffi::c_void;

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn check(h: *mut c_void) -> Result<Handle, String> {
    if h.is_null() { Err(windows::core::Error::from_thread().message()) } else { Ok(Handle(h)) }
}

fn query_number(req: &Handle, what: u32) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4u32;
    let mut index = 0u32;
    unsafe {
        WinHttpQueryHeaders(
            req.0,
            what | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut v as *mut u32 as *mut c_void),
            &mut len,
            &mut index,
        )
    }
    .ok()
    .map(|_| v)
}

/// Downloads `url` (https only). `progress(received, total)` returns false to cancel.
pub fn get(url: &str, accept: &str, mut progress: impl FnMut(u64, Option<u64>) -> bool) -> Result<Vec<u8>, String> {
    // Debug builds: local files, to try updates without a network.
    #[cfg(debug_assertions)]
    if let Some(p) = url.strip_prefix("file:///") {
        let b = std::fs::read(p).map_err(|e| e.to_string())?;
        progress(b.len() as u64, Some(b.len() as u64));
        return Ok(b);
    }
    let rest = url.strip_prefix("https://").ok_or("not an https address")?;
    let (host, path) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (rest, "/".to_owned()),
    };
    let fail = |e: windows::core::Error| e.message();
    unsafe {
        let agent = HSTRING::from(format!("DuoPlayer/{}", env!("CARGO_PKG_VERSION")));
        let session = check(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 20_000, 30_000);
        let conn = check(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT as u16, 0))?;
        let req = check(WinHttpOpenRequest(
            conn.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let headers: Vec<u16> = format!("Accept: {accept}\r\n").encode_utf16().collect();
        WinHttpAddRequestHeaders(req.0, &headers, WINHTTP_ADDREQ_FLAG_ADD).map_err(fail)?;
        WinHttpSendRequest(req.0, None, None, 0, 0, 0).map_err(fail)?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(fail)?;
        let status = query_number(&req, WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        if status != 200 {
            return Err(format!("HTTP {status}"));
        }
        let total = query_number(&req, WINHTTP_QUERY_CONTENT_LENGTH).map(u64::from);
        let mut out = Vec::with_capacity(total.unwrap_or(64 * 1024) as usize);
        loop {
            let mut n = 0u32;
            WinHttpQueryDataAvailable(req.0, &mut n).map_err(fail)?;
            if n == 0 {
                break;
            }
            let start = out.len();
            out.resize(start + n as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(req.0, out[start..].as_mut_ptr() as *mut c_void, n, &mut read).map_err(fail)?;
            out.truncate(start + read as usize);
            if !progress(out.len() as u64, total) {
                return Err("cancelled".into());
            }
        }
        Ok(out)
    }
}
