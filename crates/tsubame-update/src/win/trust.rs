//! Authenticode: the installer's signature, checked by Windows
//! (`WinVerifyTrust`), and the name of whoever signed it.
//!
//! Required once releases are signed (crate::REQUIRE_AUTHENTICODE, or a
//! manifest's `"authenticode": true`). Revocation is not looked up: that
//! would contact the certificate authority's servers, which are not on the
//! list of hosts the updater talks to. So a revoked certificate's
//! signature still passes here; the signature on the manifest is what the
//! updater trusts first.

use std::ffi::c_void;
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Security::Cryptography::{
    CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW,
};
use windows_sys::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
    WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvCertFromChain,
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
};

use super::wide;

/// Who signed a file whose Authenticode signature Windows accepts, and
/// whether the signature is timestamped; why not, otherwise.
pub fn signer(path: &Path, handle: *mut c_void) -> Result<(String, bool), String> {
    let name = wide(&path.to_string_lossy());
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: name.as_ptr(),
        hFile: handle,
        pgKnownSubject: null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: the structures above live until the state is closed below;
    // no window (no user interface).
    let status = unsafe {
        WinVerifyTrust(
            null_mut(),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut c_void,
        )
    };
    let result = if status != 0 {
        Err(format!(
            "the installer's Authenticode signature is not valid (0x{:08x})",
            status as u32
        ))
    } else {
        // SAFETY: the state WinVerifyTrust kept; the signer and its first
        // certificate (the signer's own) belong to it.
        unsafe {
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            let signer = if provider.is_null() {
                null_mut()
            } else {
                WTHelperGetProvSignerFromChain(provider, 0, 0, 0)
            };
            let certificate = if signer.is_null() {
                null_mut()
            } else {
                WTHelperGetProvCertFromChain(signer, 0)
            };
            if certificate.is_null() || (*certificate).pCert.is_null() {
                Err("the installer's signer cannot be read".to_string())
            } else {
                let mut text = vec![0u16; 512];
                let length = CertGetNameStringW(
                    (*certificate).pCert,
                    CERT_NAME_SIMPLE_DISPLAY_TYPE,
                    0,
                    null_mut(),
                    text.as_mut_ptr(),
                    text.len() as u32,
                ) as usize;
                let name =
                    String::from_utf16_lossy(&text[..length.saturating_sub(1).min(text.len())]);
                Ok((name, (*signer).csCounterSigners > 0))
            }
        }
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: closes the state the call above kept.
    unsafe {
        WinVerifyTrust(
            null_mut(),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut c_void,
        )
    };
    result
}

/// The installer is signed by `publisher`, validly and with a timestamp.
pub fn check(path: &Path, handle: *mut c_void, publisher: &str) -> Result<(), String> {
    if publisher.is_empty() {
        return Err(
            "this updater was built without a publisher's name to check signatures against".into(),
        );
    }
    let (name, timestamped) = signer(path, handle)?;
    if name != publisher {
        return Err(format!(
            "the installer is signed by \"{name}\", not by \"{publisher}\""
        ));
    }
    if !timestamped {
        return Err("the installer's signature has no timestamp".into());
    }
    Ok(())
}
