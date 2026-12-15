//! Registration: what `regsvr32` asks the DLL to do.
//!
//! Three things make a text service known to Windows, and all three are
//! written to the machine-wide part of the registry, which is why
//! installing needs an administrator:
//!
//! * the COM class, so that the framework can find this file from the class
//!   identifier;
//! * the language profile, which is what appears in the input method
//!   switcher under Japanese, with tsubame's icon, the swallow (the
//!   *branding icon* of Microsoft's requirements for input methods: an icon
//!   resource of this DLL, put there by `build.rs`);
//! * the categories, which say what the service is and can do.
//!
//! # Categories
//!
//! tsubame registers as a keyboard text service that
//!
//! * provides display attributes;
//! * can be loaded without COM being initialized (some applications never
//!   initialize it);
//! * keeps its input mode in the framework's compartments (*input mode
//!   compartment*), so that the system and applications can read and set
//!   Japanese or direct input the standard way;
//! * shows its mode in the taskbar's input indicator (*system tray
//!   support*; the icon comes from `modebar`);
//! * works in applications in an AppContainer sandbox (*immersive
//!   support*): Store applications, the Start menu's search box, Settings.
//!   Without it Windows does not offer tsubame there at all. The DLL
//!   reaches the host from there through the sandboxed endpoint, where it
//!   may only type (see `docs/ipc-security.md`), and its files are readable
//!   by AppContainers (`packaging/windows/install.ps1`).
//!
//! It does **not** claim the following yet, and Windows therefore does not
//! load it there:
//!
//! * *secure mode*: the sign-in screen and other secure desktops. An input
//!   method that misbehaves there can lock the user out;
//! * *UI-less mode*: applications that want to draw the candidate list
//!   themselves (full-screen games). tsubame only has its own window yet.
//!
//! A 64-bit and a 32-bit Windows program see different registry views, so
//! each of the two DLLs is registered by the `regsvr32` of its own kind.

use std::os::windows::ffi::OsStrExt;

use windows_sys::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, REG_SZ, RegDeleteTreeW, RegSetKeyValueW,
};
use windows_sys::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, CLSID_TF_InputProcessorProfiles, GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
    GUID_TFCAT_TIP_KEYBOARD, GUID_TFCAT_TIPCAP_COMLESS, GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT, GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
    GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
};

use crate::com::{
    E_FAIL, GUID, HRESULT, ITfCategoryMgr, ITfInputProcessorProfileMgr, S_OK, check,
    create_instance, succeeded, wide,
};
use crate::guids::{
    CLSID_TSUBAME, CLSID_TSUBAME_TEXT, DISPLAY_NAME, LANGID_JAPANESE, PROFILE_TSUBAME,
};
use crate::host::module_path;

/// The profile's icon: the icon group `build.rs` puts into this DLL
/// (`packaging/windows/icon/resource.rs`, `ICON_ID`). Negative, because
/// Windows' functions for icons in a file read a negative index as a
/// resource identifier and a positive one as a position; Microsoft's sample
/// input method registers its icon the same way.
const ICON_INDEX: i32 = -101;

/// What the text service is registered as.
const CATEGORIES: [GUID; 7] = [
    GUID_TFCAT_TIP_KEYBOARD,
    GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
    GUID_TFCAT_TIPCAP_COMLESS,
    GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT,
    GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
    GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    // The lists are announced as UI elements, which an application that
    // draws them itself hides (UI-less mode, src/elements.rs). A thread
    // that takes only such text services asks for this.
    GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
];

fn class_key() -> String {
    format!("Software\\Classes\\CLSID\\{CLSID_TSUBAME_TEXT}")
}

/// Sets a string value under `HKEY_LOCAL_MACHINE`, creating the key.
fn set_string(key: &str, name: Option<&str>, value: &[u16]) -> Result<(), HRESULT> {
    let key = wide(key);
    let name = name.map(wide);
    let mut data = value.to_vec();
    data.push(0);
    // SAFETY: all strings are NUL-terminated and outlive the call; the
    // size passed is the size of `data` in bytes.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ref()
                .map_or(core::ptr::null(), |name| name.as_ptr()),
            REG_SZ,
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        )
    };
    // HRESULT_FROM_WIN32.
    if status == 0 {
        Ok(())
    } else {
        Err(((status & 0xFFFF) | 0x8007_0000) as HRESULT)
    }
}

/// Runs `body` with COM initialized on this thread.
fn with_com(body: impl FnOnce() -> Result<(), HRESULT>) -> Result<(), HRESULT> {
    // SAFETY: no preconditions; balanced below when it succeeded.
    let hr = unsafe { CoInitializeEx(core::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    if !succeeded(hr) && hr != RPC_E_CHANGED_MODE {
        return Err(hr);
    }
    let result = body();
    if succeeded(hr) {
        // SAFETY: balances the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    result
}

/// `DllRegisterServer`.
pub fn register() -> HRESULT {
    let result = (|| {
        let path = module_path().ok_or(E_FAIL)?;
        let path: Vec<u16> = path.as_os_str().encode_wide().collect();
        let class = class_key();
        let server = format!("{class}\\InprocServer32");
        set_string(&class, None, &wide(DISPLAY_NAME)[..DISPLAY_NAME.len()])?;
        set_string(&server, None, &path)?;
        let model: Vec<u16> = "Apartment".encode_utf16().collect();
        set_string(&server, Some("ThreadingModel"), &model)?;

        with_com(|| {
            let profiles: ITfInputProcessorProfileMgr =
                create_instance(&CLSID_TF_InputProcessorProfiles)?;
            let name: Vec<u16> = DISPLAY_NAME.encode_utf16().collect();
            // Not enabled by default: registering makes tsubame available,
            // and each user who wants it adds it to their keyboards. A
            // test build that misbehaves then only reaches the accounts
            // that chose it.
            let enabled_by_default = 0;
            // SAFETY: the pointers are valid for the call and the lengths
            // are those of the buffers. The icon is in this DLL itself.
            check(unsafe {
                profiles.RegisterProfile(
                    &CLSID_TSUBAME,
                    LANGID_JAPANESE,
                    &PROFILE_TSUBAME,
                    name.as_ptr(),
                    name.len() as u32,
                    path.as_ptr(),
                    path.len() as u32,
                    ICON_INDEX as u32,
                    core::ptr::null_mut(),
                    0,
                    enabled_by_default,
                    0,
                )
            })?;
            let categories: ITfCategoryMgr = create_instance(&CLSID_TF_CategoryMgr)?;
            for category in &CATEGORIES {
                // SAFETY: the three pointers are to identifiers that
                // outlive the call.
                check(unsafe {
                    categories.RegisterCategory(&CLSID_TSUBAME, category, &CLSID_TSUBAME)
                })?;
            }
            Ok(())
        })
    })();
    match result {
        Ok(()) => S_OK,
        Err(hr) => {
            // Leave nothing half-registered behind.
            let _ = unregister();
            hr
        }
    }
}

/// `DllUnregisterServer`. Removing what is not there is not an error.
pub fn unregister() -> HRESULT {
    let _ = with_com(|| {
        if let Ok(categories) = create_instance::<ITfCategoryMgr>(&CLSID_TF_CategoryMgr) {
            for category in &CATEGORIES {
                // SAFETY: as in `register`.
                unsafe {
                    categories.UnregisterCategory(&CLSID_TSUBAME, category, &CLSID_TSUBAME);
                }
            }
        }
        if let Ok(profiles) =
            create_instance::<ITfInputProcessorProfileMgr>(&CLSID_TF_InputProcessorProfiles)
        {
            // SAFETY: the pointers are to identifiers that outlive the
            // call.
            unsafe {
                profiles.UnregisterProfile(&CLSID_TSUBAME, LANGID_JAPANESE, &PROFILE_TSUBAME, 0);
            }
        }
        Ok(())
    });
    let class = wide(&class_key());
    // SAFETY: the key name is NUL-terminated and outlives the call.
    unsafe {
        RegDeleteTreeW(HKEY_LOCAL_MACHINE, class.as_ptr());
    }
    S_OK
}
