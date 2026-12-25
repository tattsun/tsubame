//! macOS: where the system keeps an app group's container, and a value of
//! the engine host's bundle's `Info.plist`.
//!
//! A release's engine host keeps the user's data in the container of its
//! app group (`docs/user-data.md`). Apple's rule for using one without the
//! user being asked: the program claims the group in its entitlements, the
//! group id starts with the Team ID that signed it, and the program finds
//! the container through Foundation's
//! `-[NSFileManager containerURLForSecurityApplicationGroupIdentifier:]`,
//! which also has the system create it, as the system's own (macOS 15 and
//! later protect group containers from programs that are not in the
//! group). A path put together by hand would not have the system create
//! it, and Apple says its place may change.
//!
//! The host also reads the hash of the inference program's code that its
//! bundle pins ([`info_string`]), through Foundation too, which reads a
//! property list in whichever format it was written.
//!
//! Foundation is an Objective-C framework. The calls are made through the
//! Objective-C runtime's C functions, with no dependency; only the engine
//! host links Foundation and `libobjc` (`crates/tsubame-host/build.rs`),
//! so this is for the host alone: in any other program the class is not
//! there and the answer is `None`.
//!
//! The `unsafe` is the calls into the runtime; each says why it is sound.

use std::ffi::{CStr, CString, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// An Objective-C object.
type Id = *mut c_void;
/// A selector.
type Sel = *const c_void;

// libobjc. `objc_msgSend` has no type of its own: it is called through the
// type of each method it is used for.
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

/// `objc_msgSend` for a method that takes no argument and returns an
/// object.
type SendNone = unsafe extern "C" fn(Id, Sel) -> Id;
/// For a method that takes one object and returns an object.
type SendObject = unsafe extern "C" fn(Id, Sel, Id) -> Id;
/// For a method that takes a C string and returns an object.
type SendString = unsafe extern "C" fn(Id, Sel, *const c_char) -> Id;
/// For a method that takes no argument and returns a C string.
type SendForString = unsafe extern "C" fn(Id, Sel) -> *const c_char;
/// For a method that takes one object and returns a `BOOL` (a signed char
/// on Intel, a `bool` on Apple silicon: one byte either way).
type SendForBool = unsafe extern "C" fn(Id, Sel, Id) -> i8;

/// The selector named `name`.
fn selector(name: &CStr) -> Sel {
    // SAFETY: `name` is NUL-terminated; the runtime registers it and keeps
    // the selector for ever.
    unsafe { sel_registerName(name.as_ptr()) }
}

/// The directory of the app group `group`'s container, as the system names
/// it: `~/Library/Group Containers/<group>` on the macOS versions there
/// are. The system creates it for a program that the group's team signed
/// and that claims the group in its entitlements; for any other program it
/// may not exist, and creating it may be refused. `None` if Foundation is
/// not in this program, or the answer is not an absolute path ending in
/// the group's id.
pub fn group_container(group: &str) -> Option<PathBuf> {
    let group = CString::new(group).ok()?;
    // SAFETY: each call is the documented method of the class or object it
    // is sent to, called through the type of that method: `defaultManager`
    // (no argument, an object), `stringWithUTF8String:` (a NUL-terminated
    // UTF-8 string, an object), `containerURLForSecurityApplicationGroupIdentifier:`
    // (an NSString, an NSURL or nil) and `fileSystemRepresentation` (no
    // argument, a C string that lives as long as the URL, or NULL). Every
    // object is checked for nil before a message is sent to it, and the
    // objects returned are autoreleased: they live until the pool is
    // popped, after the path has been copied out.
    unsafe {
        let manager_class = objc_getClass(c"NSFileManager".as_ptr());
        let string_class = objc_getClass(c"NSString".as_ptr());
        if manager_class.is_null() || string_class.is_null() {
            return None;
        }
        let send = objc_msgSend as unsafe extern "C" fn();
        let send_none: SendNone = std::mem::transmute(send);
        let send_object: SendObject = std::mem::transmute(send);
        let send_string: SendString = std::mem::transmute(send);
        let send_for_string: SendForString = std::mem::transmute(send);

        let pool = objc_autoreleasePoolPush();
        let path = (|| {
            let manager = send_none(manager_class, selector(c"defaultManager"));
            let id = send_string(
                string_class,
                selector(c"stringWithUTF8String:"),
                group.as_ptr(),
            );
            if manager.is_null() || id.is_null() {
                return None;
            }
            let url = send_object(
                manager,
                selector(c"containerURLForSecurityApplicationGroupIdentifier:"),
                id,
            );
            if url.is_null() {
                return None;
            }
            let path = send_for_string(url, selector(c"fileSystemRepresentation"));
            if path.is_null() {
                return None;
            }
            let bytes = CStr::from_ptr(path).to_bytes();
            Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
        })();
        objc_autoreleasePoolPop(pool);
        let path = path?;
        let named = path
            .file_name()
            .is_some_and(|name| name.as_bytes() == group.as_bytes());
        (path.is_absolute() && named).then_some(path)
    }
}

/// The string under `key` in the property list `plist` (an `Info.plist`),
/// if it is there and is a string of UTF-8. `None` too if Foundation is not
/// in this program, or the file cannot be read as a property list.
pub fn info_string(plist: &Path, key: &str) -> Option<String> {
    let path = CString::new(plist.as_os_str().as_bytes()).ok()?;
    let key = CString::new(key).ok()?;
    // SAFETY: each call is the documented method of the class or object it
    // is sent to, called through the type of that method:
    // `stringWithUTF8String:` (a NUL-terminated UTF-8 string, an object or
    // nil), `dictionaryWithContentsOfFile:` (an NSString, an NSDictionary
    // or nil), `objectForKey:` (an object, an object or nil),
    // `isKindOfClass:` (a class, a BOOL) and `UTF8String` (no argument, a
    // C string that lives as long as the string, or NULL). Every object is
    // checked for nil before a message is sent to it, and the objects
    // returned are autoreleased: they live until the pool is popped, after
    // the value has been copied out.
    unsafe {
        let dictionary_class = objc_getClass(c"NSDictionary".as_ptr());
        let string_class = objc_getClass(c"NSString".as_ptr());
        if dictionary_class.is_null() || string_class.is_null() {
            return None;
        }
        let send = objc_msgSend as unsafe extern "C" fn();
        let send_object: SendObject = std::mem::transmute(send);
        let send_string: SendString = std::mem::transmute(send);
        let send_for_string: SendForString = std::mem::transmute(send);
        let send_for_bool: SendForBool = std::mem::transmute(send);

        let pool = objc_autoreleasePoolPush();
        let value = (|| {
            let utf8 = selector(c"stringWithUTF8String:");
            let path = send_string(string_class, utf8, path.as_ptr());
            let key = send_string(string_class, utf8, key.as_ptr());
            if path.is_null() || key.is_null() {
                return None;
            }
            let dictionary = send_object(
                dictionary_class,
                selector(c"dictionaryWithContentsOfFile:"),
                path,
            );
            if dictionary.is_null() {
                return None;
            }
            let value = send_object(dictionary, selector(c"objectForKey:"), key);
            if value.is_null()
                || send_for_bool(value, selector(c"isKindOfClass:"), string_class) == 0
            {
                return None;
            }
            let text = send_for_string(value, selector(c"UTF8String"));
            if text.is_null() {
                return None;
            }
            CStr::from_ptr(text).to_str().ok().map(str::to_string)
        })();
        objc_autoreleasePoolPop(pool);
        value
    }
}
