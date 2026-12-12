//! HTTPS through WinHTTP: Windows' TLS, certificate checks and proxy
//! settings. GET only, no cookies, redirects followed by hand: each hop
//! must be `https` to one of GitHub's two hosts (crate::url), at most five
//! hops, and a body may not exceed the limit the caller gives.

use crate::url::{self, Url};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError};
use windows_sys::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
    WINHTTP_DISABLE_COOKIES, WINHTTP_FLAG_REFRESH, WINHTTP_FLAG_SECURE,
    WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
    WINHTTP_OPTION_AUTOLOGON_POLICY, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts,
};
use windows_sys::core::w;

use super::wide;

/// A WinHTTP handle, closed when dropped.
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a handle WinHTTP returned, closed once.
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn last_error(what: &str) -> String {
    // SAFETY: no arguments.
    let code = unsafe { GetLastError() };
    format!("{what} failed (error {code})")
}

fn set_u32(handle: *mut c_void, option: u32, value: u32) -> bool {
    // SAFETY: a live handle; the option takes a u32, passed by address.
    unsafe {
        WinHttpSetOption(
            handle,
            option,
            &value as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        ) != 0
    }
}

/// What a GET ended with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Got {
    /// The body, of this many bytes, went to the sink.
    Body(u64),
    /// 404: not there.
    NotFound,
}

/// A WinHTTP session.
pub struct Session(Handle);

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session")
    }
}

impl Session {
    pub fn new() -> Result<Session, String> {
        let agent = wide(&format!("tsubame-update/{}", crate::INSTALLED_VERSION));
        // The system's proxy settings (automatic where Windows has them).
        let mut session = Handle(null_mut());
        for access in [
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
        ] {
            // SAFETY: the agent is NUL-terminated; no proxy names given.
            session = Handle(unsafe { WinHttpOpen(agent.as_ptr(), access, null(), null(), 0) });
            if !session.0.is_null() {
                break;
            }
        }
        if session.0.is_null() {
            return Err(last_error("WinHttpOpen"));
        }
        // TLS 1.2 or 1.3; 1.2 alone where WinHTTP has no 1.3.
        if !set_u32(
            session.0,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
        ) && !set_u32(
            session.0,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
        ) {
            return Err(last_error("setting TLS 1.2"));
        }
        // SAFETY: a live session; timeouts in milliseconds.
        unsafe { WinHttpSetTimeouts(session.0, 30_000, 30_000, 30_000, 60_000) };
        Ok(Session(session))
    }

    /// GETs `address`, following redirects as above; the body goes to
    /// `sink` in pieces, and more than `limit` bytes is an error.
    pub fn get(
        &self,
        address: &str,
        limit: u64,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<Got, String> {
        let mut target = url::parse(address, None).map_err(|refused| refused.0)?;
        for _ in 0..=url::REDIRECTS {
            match self.one(&target, limit, sink)? {
                Hop::Done(got) => return Ok(got),
                Hop::Redirect(location) => {
                    target = url::parse(&location, Some(&target))
                        .map_err(|refused| format!("a redirect refused ({})", refused.0))?;
                }
            }
        }
        Err("too many redirects".into())
    }

    fn one(
        &self,
        target: &Url,
        limit: u64,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<Hop, String> {
        let host = wide(&target.host);
        let path = wide(&target.path);
        // SAFETY: a live session; the host is NUL-terminated.
        let connection = Handle(unsafe {
            WinHttpConnect(self.0.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0)
        });
        if connection.0.is_null() {
            return Err(last_error("WinHttpConnect"));
        }
        // SAFETY: a live connection; verb and path NUL-terminated; no
        // referrer, no accept types; TLS; past any cache.
        let request = Handle(unsafe {
            WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
            )
        });
        if request.0.is_null() {
            return Err(last_error("WinHttpOpenRequest"));
        }
        if !set_u32(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        ) || !set_u32(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_COOKIES,
        ) || !set_u32(
            // Never the machine account's Windows logon, to any server or
            // proxy (a proxy found by WPAD could relay it).
            request.0,
            WINHTTP_OPTION_AUTOLOGON_POLICY,
            WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
        ) {
            return Err(last_error("setting up the request"));
        }
        // SAFETY: a live request; no extra headers, no body.
        if unsafe { WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) } == 0 {
            return Err(last_error(&format!("connecting to {}", target.host)));
        }
        // SAFETY: a request sent above.
        if unsafe { WinHttpReceiveResponse(request.0, null_mut()) } == 0 {
            return Err(last_error(&format!("the answer of {}", target.host)));
        }
        let mut status: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: a number into a u32 of the size given.
        let ok = unsafe {
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                &mut status as *mut u32 as *mut c_void,
                &mut size,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(last_error("reading the status"));
        }
        match status {
            200 => {}
            301 | 302 | 303 | 307 | 308 => return Ok(Hop::Redirect(location(request.0)?)),
            404 => return Ok(Hop::Done(Got::NotFound)),
            other => return Err(format!("{} answered HTTP {other}", target.host)),
        }
        let mut buffer = vec![0u8; 64 * 1024];
        let mut total: u64 = 0;
        loop {
            let mut read: u32 = 0;
            // SAFETY: the buffer is valid for its length.
            let ok = unsafe {
                WinHttpReadData(
                    request.0,
                    buffer.as_mut_ptr() as *mut c_void,
                    buffer.len() as u32,
                    &mut read,
                )
            };
            if ok == 0 {
                return Err(last_error("reading the answer"));
            }
            if read == 0 {
                return Ok(Hop::Done(Got::Body(total)));
            }
            total += u64::from(read);
            if total > limit {
                return Err(format!(
                    "the answer is longer than the {limit} bytes allowed"
                ));
            }
            sink(&buffer[..read as usize])?;
        }
    }
}

enum Hop {
    Done(Got),
    Redirect(String),
}

fn location(request: *mut c_void) -> Result<String, String> {
    let mut size: u32 = 0;
    // SAFETY: asking for the size first, with no buffer.
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_LOCATION,
            null(),
            null_mut(),
            &mut size,
            null_mut(),
        )
    };
    // SAFETY: no arguments.
    if ok != 0
        || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER
        || size == 0
        || size > 16 * 1024
    {
        return Err("a redirect without a usable address".into());
    }
    let mut text = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: a buffer of the size WinHTTP asked for, in bytes.
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_LOCATION,
            null(),
            text.as_mut_ptr() as *mut c_void,
            &mut size,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(last_error("reading a redirect"));
    }
    text.truncate(size as usize / 2);
    String::from_utf16(&text).map_err(|_| "a redirect's address is not text".into())
}
