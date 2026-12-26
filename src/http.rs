//! Safe WinHTTP client used by the in-app updater.
//!
//! The app crate forbids unsafe code, so the Win32 calls live here in the
//! framework-free native layer. WinHTTP avoids shipping a TLS stack
//! (ureq/rustls/aws-lc-sys/cmake) just to check GitHub releases.

#[cfg(not(windows))]
use std::path::Path;
#[cfg(windows)]
use std::{ffi::c_void, fs::File, io::Write, path::Path};

#[cfg(windows)]
use windows::{
    Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_DEFAULT,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
        WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    },
    core::PCWSTR,
};

#[cfg(windows)]
struct HttpUrl {
    host: String,
    path: String,
    port: u16,
    secure: bool,
}

#[cfg(windows)]
struct Handle(*mut c_void);

#[cfg(windows)]
impl Handle {
    fn new(ptr: *mut c_void, what: &str) -> Result<Self, String> {
        if ptr.is_null() {
            return Err(format!(
                "{what} failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Self(ptr))
    }

    fn raw(&self) -> *mut c_void {
        self.0
    }
}

#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn parse_url(url: &str) -> Result<HttpUrl, String> {
    let (secure, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err(format!("Unsupported URL: {url}"));
    };
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err("URL is missing a host".into());
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (
            host,
            port.parse::<u16>()
                .map_err(|_| "Invalid URL port".to_string())?,
        ),
        None => (authority, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err("URL is missing a host".into());
    }
    Ok(HttpUrl {
        host: host.to_string(),
        path: path.to_string(),
        port,
        secure,
    })
}

#[cfg(windows)]
fn open_request(url: &str, accept: Option<&str>) -> Result<(Handle, Handle, Handle), String> {
    let parsed = parse_url(url)?;
    let agent = wide("Honcha-Updater");
    let session = Handle::new(
        unsafe {
            WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        },
        "WinHttpOpen",
    )?;
    unsafe {
        let _ = WinHttpSetTimeouts(session.raw(), 15_000, 15_000, 30_000, 120_000);
    }
    let host = wide(&parsed.host);
    let connect = Handle::new(
        unsafe { WinHttpConnect(session.raw(), PCWSTR(host.as_ptr()), parsed.port, 0) },
        "WinHttpConnect",
    )?;
    let verb = wide("GET");
    let path = wide(&parsed.path);
    let flags = if parsed.secure {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let request = Handle::new(
        unsafe {
            WinHttpOpenRequest(
                connect.raw(),
                PCWSTR(verb.as_ptr()),
                PCWSTR(path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            )
        },
        "WinHttpOpenRequest",
    )?;
    let policy = WINHTTP_OPTION_REDIRECT_POLICY_DEFAULT.to_ne_bytes();
    unsafe {
        let _ = WinHttpSetOption(
            Some(request.raw() as *const c_void),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(policy.as_slice()),
        );
    }
    // WinHttpOpen already sets the session User-Agent; send only Accept.
    let headers: Vec<u16> = accept
        .map(|accept| format!("Accept: {accept}\r\n"))
        .unwrap_or_default()
        .encode_utf16()
        .collect();
    let headers = if headers.is_empty() {
        None
    } else {
        Some(headers.as_slice())
    };
    unsafe {
        WinHttpSendRequest(request.raw(), headers, None, 0, 0, 0)
            .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;
        WinHttpReceiveResponse(request.raw(), std::ptr::null_mut())
            .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;
    }
    let mut status = 0u32;
    let mut len = std::mem::size_of::<u32>() as u32;
    let queried = unsafe {
        WinHttpQueryHeaders(
            request.raw(),
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if queried.is_err() || !(200..300).contains(&status) {
        return Err(format!("Request failed (HTTP {status})"));
    }
    Ok((session, connect, request))
}

#[cfg(windows)]
pub fn get(url: &str, accept: Option<&str>) -> Result<Vec<u8>, String> {
    let (_session, _connect, request) = open_request(url, accept)?;
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let mut read = 0u32;
        unsafe {
            WinHttpReadData(
                request.raw(),
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
            )
            .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
        }
        if read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
        if out.len() > 8 * 1024 * 1024 {
            return Err("Updater response is too large".into());
        }
    }
    Ok(out)
}

#[cfg(windows)]
pub fn download(url: &str, dest: &Path) -> Result<(), String> {
    let (_session, _connect, request) = open_request(url, None)?;
    let mut file =
        File::create(dest).map_err(|e| format!("Could not create {}: {e}", dest.display()))?;
    let mut buf = vec![0u8; 64 * 1024];
    let result = (|| -> Result<(), String> {
        loop {
            let mut read = 0u32;
            unsafe {
                WinHttpReadData(
                    request.raw(),
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut read,
                )
                .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
            }
            if read == 0 {
                break;
            }
            file.write_all(&buf[..read as usize])
                .map_err(|e| format!("Could not write updater download: {e}"))?;
        }
        file.flush()
            .map_err(|e| format!("Could not flush updater download: {e}"))?;
        Ok(())
    })();
    if result.is_err() {
        drop(file);
        let _ = std::fs::remove_file(dest);
    }
    result
}

#[cfg(not(windows))]
pub fn get(_url: &str, _accept: Option<&str>) -> Result<Vec<u8>, String> {
    Err("The updater requires Windows WinHTTP".into())
}

#[cfg(not(windows))]
pub fn download(_url: &str, _dest: &Path) -> Result<(), String> {
    Err("The updater requires Windows WinHTTP".into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn parses_https_urls_with_ports_and_queries() {
        let url = parse_url("https://api.github.com/repos/x/y/releases/latest?page=1").unwrap();
        assert_eq!(url.host, "api.github.com");
        assert_eq!(url.path, "/repos/x/y/releases/latest?page=1");
        assert_eq!(url.port, 443);
        assert!(url.secure);
        let local = parse_url("http://localhost:8080/a/b").unwrap();
        assert_eq!(local.host, "localhost");
        assert_eq!(local.path, "/a/b");
        assert_eq!(local.port, 8080);
        assert!(!local.secure);
        assert!(parse_url("ftp://example.com").is_err());
        assert!(parse_url("https:///missing-host").is_err());
    }
}
