//! macOS: the parts of XPC that tsubame's programs use, and the blocks
//! they hand it.
//!
//! XPC takes its event handlers as blocks. Without a dependency for them,
//! the handlers here are written out as *global* blocks, which the block
//! runtime never copies or frees: a fixed header (clang's "Block
//! Implementation Specification") followed by data of the caller's own,
//! which only the handler reads ([`leak_block`]). Each lives as long as
//! the process.
//!
//! Used by the host's Mach service (`service.rs` beside this) and by the
//! inference service that launchd starts for the host
//! (`crate::worker`). The `unsafe` here is the calls into XPC and the
//! block layout; each call says why it is sound.

use std::ffi::{CString, c_int, c_void};

/// The parts of `<xpc/xpc.h>` and `<Block.h>` that are used.
#[allow(non_upper_case_globals, non_camel_case_types)]
pub(crate) mod ffi {
    use std::ffi::{c_char, c_int, c_void};

    pub type xpc_object_t = *mut c_void;
    pub type xpc_type_t = *const c_void;

    /// Something only ever used by its address.
    #[repr(C)]
    pub struct Opaque {
        _private: [u8; 0],
    }

    /// `XPC_CONNECTION_MACH_SERVICE_LISTENER`.
    pub const MACH_SERVICE_LISTENER: u64 = 1;

    // Part of libSystem, which every program links.
    unsafe extern "C" {
        /// `XPC_TYPE_CONNECTION` is its address.
        pub static _xpc_type_connection: Opaque;
        /// `XPC_TYPE_DICTIONARY` is its address.
        pub static _xpc_type_dictionary: Opaque;
        /// `XPC_ERROR_CONNECTION_INVALID` is its address.
        pub static _xpc_error_connection_invalid: Opaque;
        /// `XPC_ERROR_PEER_CODE_SIGNING_REQUIREMENT` is its address: a peer
        /// does not meet the connection's code signing requirement.
        pub static _xpc_error_peer_code_signing_requirement: Opaque;
        /// The class of blocks that are never copied or freed.
        pub static _NSConcreteGlobalBlock: Opaque;

        pub fn xpc_connection_create_mach_service(
            name: *const c_char,
            targetq: *mut c_void,
            flags: u64,
        ) -> xpc_object_t;
        pub fn xpc_connection_set_event_handler(connection: xpc_object_t, handler: *const c_void);
        /// Has XPC check every message of the connection's peer against a
        /// code requirement (Apple's requirement language). 0 if it is
        /// set; an error at once if the requirement does not parse. At
        /// most once per connection, before it is resumed.
        pub fn xpc_connection_set_peer_code_signing_requirement(
            connection: xpc_object_t,
            requirement: *const c_char,
        ) -> c_int;
        pub fn xpc_connection_resume(connection: xpc_object_t);
        pub fn xpc_connection_cancel(connection: xpc_object_t);
        pub fn xpc_connection_send_message(connection: xpc_object_t, message: xpc_object_t);
        pub fn xpc_connection_send_message_with_reply_sync(
            connection: xpc_object_t,
            message: xpc_object_t,
        ) -> xpc_object_t;
        pub fn xpc_connection_get_euid(connection: xpc_object_t) -> u32;
        pub fn xpc_connection_get_asid(connection: xpc_object_t) -> i32;
        pub fn xpc_connection_get_pid(connection: xpc_object_t) -> i32;
        pub fn xpc_get_type(object: xpc_object_t) -> xpc_type_t;
        pub fn xpc_dictionary_create(
            keys: *const *const c_char,
            values: *const xpc_object_t,
            count: usize,
        ) -> xpc_object_t;
        pub fn xpc_dictionary_create_reply(original: xpc_object_t) -> xpc_object_t;
        pub fn xpc_dictionary_get_remote_connection(dictionary: xpc_object_t) -> xpc_object_t;
        pub fn xpc_dictionary_set_uint64(dictionary: xpc_object_t, key: *const c_char, value: u64);
        pub fn xpc_dictionary_get_uint64(dictionary: xpc_object_t, key: *const c_char) -> u64;
        pub fn xpc_dictionary_set_string(
            dictionary: xpc_object_t,
            key: *const c_char,
            string: *const c_char,
        );
        pub fn xpc_dictionary_get_string(
            dictionary: xpc_object_t,
            key: *const c_char,
        ) -> *const c_char;
        pub fn xpc_dictionary_set_fd(dictionary: xpc_object_t, key: *const c_char, fd: c_int);
        pub fn xpc_dictionary_dup_fd(dictionary: xpc_object_t, key: *const c_char) -> c_int;
        pub fn xpc_dictionary_set_value(
            dictionary: xpc_object_t,
            key: *const c_char,
            value: xpc_object_t,
        );
        /// The value under `key`, borrowed from the dictionary, or null.
        pub fn xpc_dictionary_get_value(
            dictionary: xpc_object_t,
            key: *const c_char,
        ) -> xpc_object_t;
        pub fn xpc_array_create(objects: *const xpc_object_t, count: usize) -> xpc_object_t;
        pub fn xpc_array_append_value(array: xpc_object_t, value: xpc_object_t);
        pub fn xpc_array_get_count(array: xpc_object_t) -> usize;
        /// The string at `index`, borrowed from the array, or null if that
        /// is not a string.
        pub fn xpc_array_get_string(array: xpc_object_t, index: usize) -> *const c_char;
        pub fn xpc_string_create(string: *const c_char) -> xpc_object_t;
        pub fn xpc_retain(object: xpc_object_t) -> xpc_object_t;
        pub fn xpc_release(object: xpc_object_t);
    }

    // The inference service's side (`crate::transport::inference`).
    unsafe extern "C" {
        /// `XPC_TYPE_ARRAY` is its address.
        pub static _xpc_type_array: Opaque;
        /// Runs a bundled XPC service: checks in with launchd, calls
        /// `handler` with each new connection (on a queue of XPC's), and
        /// never returns.
        pub fn xpc_main(handler: unsafe extern "C" fn(connection: xpc_object_t)) -> !;
        /// Tells launchd that the process is busy, and is not to be ended
        /// for being idle.
        pub fn xpc_transaction_begin();
    }

    unsafe extern "C" {
        pub fn xpc_connection_create(name: *const c_char, targetq: *mut c_void) -> xpc_object_t;
    }

    #[cfg(test)]
    unsafe extern "C" {
        pub fn xpc_endpoint_create(connection: xpc_object_t) -> xpc_object_t;
        pub fn xpc_connection_create_from_endpoint(endpoint: xpc_object_t) -> xpc_object_t;
    }
}

pub(crate) use ffi::xpc_object_t;

/// `BLOCK_IS_GLOBAL`: the runtime neither copies nor frees the block.
const BLOCK_IS_GLOBAL: c_int = 1 << 28;

/// The descriptor of a block: its size. Global blocks have no helpers.
#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
}

/// A block of the type `void (^)(xpc_object_t)`, with `T` after the
/// header, where the handler finds it.
#[repr(C)]
pub(crate) struct Block<T> {
    isa: *const c_void,
    flags: c_int,
    reserved: c_int,
    invoke: unsafe extern "C" fn(*const Block<T>, xpc_object_t),
    descriptor: *const BlockDescriptor,
    /// What the handler is given.
    pub(crate) context: T,
}

/// Makes a global block that calls `invoke` with `context`, for the rest
/// of the process's life. The pointer is what XPC takes as a handler.
pub(crate) fn leak_block<T: 'static>(
    invoke: unsafe extern "C" fn(*const Block<T>, xpc_object_t),
    context: T,
) -> *const c_void {
    let descriptor = Box::leak(Box::new(BlockDescriptor {
        reserved: 0,
        size: size_of::<Block<T>>(),
    }));
    let block = Box::leak(Box::new(Block {
        isa: (&raw const ffi::_NSConcreteGlobalBlock).cast(),
        flags: BLOCK_IS_GLOBAL,
        reserved: 0,
        invoke,
        descriptor,
        context,
    }));
    (block as *const Block<T>).cast()
}

/// An XPC object handed between threads. XPC objects may be used from any
/// thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Xpc(pub(crate) xpc_object_t);

// SAFETY: XPC objects are reference-counted and thread-safe; this is a
// pointer to one, used under the rules of the code that holds it.
unsafe impl Send for Xpc {}

/// Whether `object` is of the XPC type at `kind`.
pub(crate) fn is_type(object: xpc_object_t, kind: *const ffi::Opaque) -> bool {
    // SAFETY: `object` is a live XPC object handed to this module by XPC.
    let actual = unsafe { ffi::xpc_get_type(object) };
    std::ptr::eq(actual, kind.cast())
}

/// Whether `object` is `XPC_ERROR_CONNECTION_INVALID`.
pub(crate) fn is_invalid(object: xpc_object_t) -> bool {
    std::ptr::eq(
        object.cast_const(),
        (&raw const ffi::_xpc_error_connection_invalid).cast(),
    )
}

/// Whether `object` is `XPC_ERROR_PEER_CODE_SIGNING_REQUIREMENT`.
pub(crate) fn is_unsigned_peer(object: xpc_object_t) -> bool {
    std::ptr::eq(
        object.cast_const(),
        (&raw const ffi::_xpc_error_peer_code_signing_requirement).cast(),
    )
}

/// Why a code requirement cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequirementError {
    /// XPC does not parse it (or it has a NUL in it).
    DoesNotParse,
    /// XPC could not make the connection to try it on.
    NoConnection,
}

/// `requirement` as XPC takes it, if XPC can parse it: tried on a
/// connection of its own, which is then cancelled.
pub(crate) fn checked_requirement(requirement: &str) -> Result<CString, RequirementError> {
    let requirement = CString::new(requirement).map_err(|_| RequirementError::DoesNotParse)?;
    // SAFETY: null name and queue: a new anonymous listener of this
    // function's, on XPC's default queue.
    let connection = unsafe { ffi::xpc_connection_create(std::ptr::null(), std::ptr::null_mut()) };
    if connection.is_null() {
        return Err(RequirementError::NoConnection);
    }
    // SAFETY: `connection` is live and not resumed, and the requirement is
    // set on it once; it is resumed (a suspended connection may not be
    // released), cancelled and released, and not used after that.
    let set = unsafe {
        let set =
            ffi::xpc_connection_set_peer_code_signing_requirement(connection, requirement.as_ptr());
        ffi::xpc_connection_set_event_handler(connection, ignore_handler());
        ffi::xpc_connection_resume(connection);
        ffi::xpc_connection_cancel(connection);
        ffi::xpc_release(connection);
        set
    };
    if set == 0 {
        Ok(requirement)
    } else {
        Err(RequirementError::DoesNotParse)
    }
}

/// A handler that does nothing with the events it gets: for a client's
/// connection whose replies are waited for where the request is sent.
pub(crate) fn ignore_handler() -> *const c_void {
    unsafe extern "C" fn ignore(_block: *const Block<()>, _event: xpc_object_t) {}
    static HANDLER: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *HANDLER.get_or_init(|| leak_block(ignore, ()) as usize) as *const c_void
}
