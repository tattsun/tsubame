//! What the Mac's updater asks of macOS that is Rust's to ask: Apple's
//! cryptography for the signatures and hashes ([`Apple`]: CommonCrypto in
//! the C library, RSA in the Security framework), `pkgutil` ([`tool`]),
//! Gatekeeper's assessment of installing a package ([`assess`], the
//! Security framework's), randomness ([`random`]) and the lock of the
//! state folder ([`lock`]). The network and Installer are the Swift
//! layer's (crates/tsubame-update-macos).
//!
//! No dependency: the few C functions are declared here, as `win` uses
//! Microsoft's bindings. The tests (tests/signatures.rs, on macOS) verify
//! signatures `ssh-keygen` made with this.

use crate::keys::PublicKey;
use crate::macos::{Assessment, Ran};
use crate::sshsig::Crypto;
use std::ffi::{CStr, OsStr, c_char, c_void};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

type CFTypeRef = *const c_void;
type CFIndex = isize;

/// A type no Rust code makes: the C side's structures, used by address.
#[repr(C)]
struct Opaque {
    _private: [u8; 0],
}

/// CommonCrypto's SHA-256 state (CC_SHA256_CTX: CC_LONG count[2],
/// hash[8], wbuf[16]).
#[repr(C)]
struct Sha256State {
    words: [u32; 26],
}

/// CommonCrypto's SHA-512 state (CC_SHA512_CTX: CC_LONG64 count[2],
/// hash[8], wbuf[16]).
#[repr(C)]
struct Sha512State {
    words: [u64; 26],
}

// CommonCrypto is part of the C library (libSystem), which every program
// links; flock, fsync and dlsym too.
unsafe extern "C" {
    fn CC_SHA256_Init(state: *mut Sha256State) -> i32;
    fn CC_SHA256_Update(state: *mut Sha256State, data: *const c_void, length: u32) -> i32;
    fn CC_SHA256_Final(digest: *mut u8, state: *mut Sha256State) -> i32;
    fn CC_SHA512_Init(state: *mut Sha512State) -> i32;
    fn CC_SHA512_Update(state: *mut Sha512State, data: *const c_void, length: u32) -> i32;
    fn CC_SHA512_Final(digest: *mut u8, state: *mut Sha512State) -> i32;
    fn flock(fd: i32, operation: i32) -> i32;
    fn fsync(fd: i32) -> i32;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: Opaque;
    static kCFTypeDictionaryValueCallBacks: Opaque;
    fn CFDataCreate(allocator: CFTypeRef, bytes: *const u8, length: CFIndex) -> CFTypeRef;
    fn CFDictionaryCreate(
        allocator: CFTypeRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        count: CFIndex,
        key_callbacks: *const Opaque,
        value_callbacks: *const Opaque,
    ) -> CFTypeRef;
    fn CFRelease(object: CFTypeRef);
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: CFTypeRef,
        path: *const u8,
        length: CFIndex,
        directory: u8,
    ) -> CFTypeRef;
    fn CFDictionaryGetValue(dictionary: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFGetTypeID(object: CFTypeRef) -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFBooleanGetValue(boolean: CFTypeRef) -> u8;
    fn CFStringGetLength(string: CFTypeRef) -> CFIndex;
    fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: u32) -> CFIndex;
    fn CFStringGetCString(string: CFTypeRef, buffer: *mut u8, size: CFIndex, encoding: u32) -> u8;
    fn CFErrorGetCode(error: CFTypeRef) -> CFIndex;
}

/// kCFStringEncodingUTF8.
const UTF8: u32 = 0x0800_0100;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecAttrKeyType: CFTypeRef;
    static kSecAttrKeyTypeRSA: CFTypeRef;
    static kSecAttrKeyClass: CFTypeRef;
    static kSecAttrKeyClassPublic: CFTypeRef;
    static kSecKeyAlgorithmRSASignatureDigestPKCS1v15SHA512: CFTypeRef;
    fn SecKeyCreateWithData(
        data: CFTypeRef,
        attributes: CFTypeRef,
        error: *mut CFTypeRef,
    ) -> CFTypeRef;
    fn SecKeyVerifySignature(
        key: CFTypeRef,
        algorithm: CFTypeRef,
        signed: CFTypeRef,
        signature: CFTypeRef,
        error: *mut CFTypeRef,
    ) -> u8;
}

/// `SecAssessmentCreate`: the package's URL, flags, the context, an error.
type AssessmentCreate =
    unsafe extern "C" fn(CFTypeRef, u64, CFTypeRef, *mut CFTypeRef) -> CFTypeRef;
/// `SecAssessmentCopyResult`: the assessment, flags, an error.
type AssessmentCopyResult = unsafe extern "C" fn(CFTypeRef, u64, *mut CFTypeRef) -> CFTypeRef;

/// Gatekeeper's part of the Security framework (SecAssessment.h in Apple's
/// published source, which calls the last two of these names internal). They
/// are looked up when a package is to be assessed, not linked: linked, a
/// macOS without one of them would not start the program at all, and updates
/// would end without a word. Looked up, it is an answer that could not be
/// had, and the package stays unopened. All of them are needed, also the
/// last two: without them an approval that is not Gatekeeper's own could not
/// be told from one that is. (scripts/check-macho-imports.py refuses a
/// program that links any of them.)
struct Gatekeeper {
    create: AssessmentCreate,
    copy_result: AssessmentCopyResult,
    context_operation: CFTypeRef,
    operation_install: CFTypeRef,
    verdict: CFTypeRef,
    authority: CFTypeRef,
    source: CFTypeRef,
    originator: CFTypeRef,
    authority_override: CFTypeRef,
    authority_original_verdict: CFTypeRef,
}

impl Gatekeeper {
    fn find() -> Result<Gatekeeper, String> {
        // SAFETY: the two functions as SecAssessment.h declares them, by
        // their names; a function's address is never null here.
        let (create, copy_result) = unsafe {
            (
                std::mem::transmute::<*mut c_void, AssessmentCreate>(address(
                    c"SecAssessmentCreate",
                )?),
                std::mem::transmute::<*mut c_void, AssessmentCopyResult>(address(
                    c"SecAssessmentCopyResult",
                )?),
            )
        };
        Ok(Gatekeeper {
            create,
            copy_result,
            context_operation: constant(c"kSecAssessmentContextKeyOperation")?,
            operation_install: constant(c"kSecAssessmentOperationTypeInstall")?,
            verdict: constant(c"kSecAssessmentAssessmentVerdict")?,
            authority: constant(c"kSecAssessmentAssessmentAuthority")?,
            source: constant(c"kSecAssessmentAssessmentSource")?,
            originator: constant(c"kSecAssessmentAssessmentOriginator")?,
            authority_override: constant(c"kSecAssessmentAssessmentAuthorityOverride")?,
            authority_original_verdict: constant(
                c"kSecAssessmentAssessmentAuthorityOriginalVerdict",
            )?,
        })
    }
}

/// Where the libraries this program links have `name`; an error if none of
/// them has it.
fn address(name: &CStr) -> Result<*mut c_void, String> {
    /// RTLD_DEFAULT: every library that is loaded, the linked ones with it.
    const LOADED: *mut c_void = -2isize as *mut c_void;
    // SAFETY: a NUL-terminated name; the lookup reads it and runs nothing.
    let found = unsafe { dlsym(LOADED, name.as_ptr()) };
    if found.is_null() {
        return Err(format!("this macOS has no {}", name.to_string_lossy()));
    }
    Ok(found)
}

/// The Core Foundation object that the framework's constant `name` holds.
fn constant(name: &CStr) -> Result<CFTypeRef, String> {
    let variable = address(name)?.cast::<CFTypeRef>();
    // SAFETY: a variable of the framework, which holds a pointer to a string
    // it never releases.
    let value = unsafe { *variable };
    if value.is_null() {
        return Err(format!("{} is empty", name.to_string_lossy()));
    }
    Ok(value)
}

/// kSecAssessmentFlagEnforce: assess also where assessments are switched
/// off on this Mac. macOS may still answer with its override then
/// ([`Assessment::overridden`]).
const ASSESS_ENFORCE: u64 = 1 << 26;
/// kSecAssessmentFlagRequestOrigin: name the signer.
const ASSESS_ORIGIN: u64 = 1 << 0;

/// A Core Foundation object this code made, released when dropped.
struct Owned(CFTypeRef);

impl Owned {
    /// `None` for a null object, which is never wrapped: an `Owned` made
    /// and dropped for one would release null, which stops the program.
    fn new(object: CFTypeRef) -> Option<Owned> {
        if object.is_null() {
            None
        } else {
            Some(Owned(object))
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: an object made by a Create function, released once.
        unsafe { CFRelease(self.0) };
    }
}

fn data(bytes: &[u8]) -> Option<Owned> {
    // SAFETY: the bytes are read for the length given, and copied.
    Owned::new(unsafe { CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as CFIndex) })
}

/// Releases the error a Security call may have made.
fn release_error(error: CFTypeRef) {
    if !error.is_null() {
        // SAFETY: an error the call made for us to release.
        unsafe { CFRelease(error) };
    }
}

/// Apple's cryptography, for the checks of [`crate::sshsig`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Apple;

impl Crypto for Apple {
    fn sha256(&self, bytes: &[u8]) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hasher.finish()
    }

    fn sha512(&self, bytes: &[u8]) -> [u8; 64] {
        let mut state = Sha512State { words: [0; 26] };
        let mut digest = [0u8; 64];
        // SAFETY: a state of CC_SHA512_CTX's size, updated with slices
        // read for their length, and a digest of 64 bytes.
        unsafe {
            CC_SHA512_Init(&mut state);
            for chunk in bytes.chunks(u32::MAX as usize) {
                CC_SHA512_Update(&mut state, chunk.as_ptr().cast(), chunk.len() as u32);
            }
            CC_SHA512_Final(digest.as_mut_ptr(), &mut state);
        }
        digest
    }

    fn verify_rsa_sha512(&self, key: &PublicKey, hash: &[u8; 64], signature: &[u8]) -> bool {
        verify_rsa_sha512(key, hash, signature).unwrap_or(false)
    }
}

/// PKCS #1 v1.5 with SHA-512 over a digest, by the Security framework,
/// whose RSA keys are made from PKCS #1's encoding of the public key.
fn verify_rsa_sha512(key: &PublicKey, hash: &[u8; 64], signature: &[u8]) -> Option<bool> {
    let encoded = data(&crate::keys::rsa_public_key_der(key))?;
    // SAFETY: the Security framework's constant keys and values, read
    // only; the dictionary retains what it holds.
    let attributes = unsafe {
        let keys = [kSecAttrKeyType, kSecAttrKeyClass];
        let values = [kSecAttrKeyTypeRSA, kSecAttrKeyClassPublic];
        Owned::new(CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            2,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        ))?
    };
    let mut error: CFTypeRef = std::ptr::null();
    // SAFETY: live objects; an error, if any, is ours to release.
    let made = unsafe { SecKeyCreateWithData(encoded.0, attributes.0, &mut error) };
    release_error(error);
    let key = Owned::new(made)?;
    let digest = data(hash)?;
    let signature = data(signature)?;
    let mut error: CFTypeRef = std::ptr::null();
    // SAFETY: live objects, and the framework's constant algorithm.
    let verified = unsafe {
        SecKeyVerifySignature(
            key.0,
            kSecKeyAlgorithmRSASignatureDigestPKCS1v15SHA512,
            digest.0,
            signature.0,
            &mut error,
        )
    };
    release_error(error);
    Some(verified != 0)
}

/// SHA-256 over what is fed to it.
struct Sha256 {
    state: Sha256State,
}

impl Sha256 {
    fn new() -> Sha256 {
        let mut state = Sha256State { words: [0; 26] };
        // SAFETY: a state of CC_SHA256_CTX's size.
        unsafe { CC_SHA256_Init(&mut state) };
        Sha256 { state }
    }

    fn update(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(u32::MAX as usize) {
            // SAFETY: a live state, a slice read for its length.
            unsafe { CC_SHA256_Update(&mut self.state, chunk.as_ptr().cast(), chunk.len() as u32) };
        }
    }

    fn finish(mut self) -> [u8; 32] {
        let mut digest = [0u8; 32];
        // SAFETY: a live state and a digest of 32 bytes.
        unsafe { CC_SHA256_Final(digest.as_mut_ptr(), &mut self.state) };
        digest
    }
}

/// The SHA-256 and the size of a file, read without following a link.
pub fn hash_file(path: &Path) -> Result<([u8; 32], u64), String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc_o_nofollow())
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    Ok((hasher.finish(), size))
}

/// O_NOFOLLOW on macOS.
const fn libc_o_nofollow() -> i32 {
    0x0100
}

/// How long `pkgutil` may take. ([`assess`] has no limit of its own.)
pub const TOOL_LIMIT: Duration = Duration::from_secs(120);

/// Runs one of macOS's programs by its full path, with no environment of
/// the caller's but the home folder (where the user's trust settings
/// are), and waits for it, at most `limit`: its exit, and its standard
/// output and standard error together.
pub fn tool(program: &str, args: &[&OsStr], limit: Duration) -> Result<Ran, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(home) = std::env::var_os("HOME") {
        command.env("HOME", home);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("{program}: {error}"))?;
    let readers: Vec<_> = [
        child.stdout.take().map(|mut out| {
            std::thread::spawn(move || {
                let mut text = Vec::new();
                let _ = out.read_to_end(&mut text);
                text
            })
        }),
        child.stderr.take().map(|mut out| {
            std::thread::spawn(move || {
                let mut text = Vec::new();
                let _ = out.read_to_end(&mut text);
                text
            })
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program} took longer than {} s", limit.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(error) => return Err(format!("{program}: {error}")),
        }
    };
    let mut output = Vec::new();
    for reader in readers {
        output.extend(reader.join().unwrap_or_default());
    }
    Ok(Ran {
        success: status.success(),
        output: String::from_utf8_lossy(&output).into_owned(),
    })
}

/// `pkgutil --check-signature <path>`.
pub fn pkgutil(path: &Path) -> Result<Ran, String> {
    tool(
        "/usr/sbin/pkgutil",
        &[OsStr::new("--check-signature"), path.as_os_str()],
        TOOL_LIMIT,
    )
}

/// The text of a CFString value, if `value` is one.
fn string(value: CFTypeRef) -> Option<String> {
    if value.is_null() {
        return None;
    }
    // SAFETY: a live Core Foundation object, asked its type, then read as
    // the string it is into a buffer of the size it says it needs.
    unsafe {
        if CFGetTypeID(value) != CFStringGetTypeID() {
            return None;
        }
        let size = CFStringGetMaximumSizeForEncoding(CFStringGetLength(value), UTF8) + 1;
        let mut buffer = vec![0u8; usize::try_from(size).ok()?];
        if CFStringGetCString(value, buffer.as_mut_ptr(), size, UTF8) == 0 {
            return None;
        }
        let end = buffer.iter().position(|b| *b == 0)?;
        String::from_utf8(buffer[..end].to_vec()).ok()
    }
}

/// A Core Foundation Boolean's value; `None` for null or another type.
fn boolean(value: CFTypeRef) -> Option<bool> {
    // SAFETY: a live Core Foundation object, asked its type first.
    unsafe {
        (!value.is_null() && CFGetTypeID(value) == CFBooleanGetTypeID())
            .then(|| CFBooleanGetValue(value) != 0)
    }
}

/// The value of `key` in `dictionary`, not retained (the dictionary holds
/// it).
fn value(dictionary: CFTypeRef, key: CFTypeRef) -> CFTypeRef {
    // SAFETY: a live dictionary, asked its type first.
    unsafe {
        if dictionary.is_null() || CFGetTypeID(dictionary) != CFDictionaryGetTypeID() {
            return std::ptr::null();
        }
        CFDictionaryGetValue(dictionary, key)
    }
}

/// Gatekeeper's assessment of installing the package at `path`, enforced
/// (`ASSESS_ENFORCE`) and naming its signer, through the Security
/// framework (`SecAssessmentCreate`, as `spctl --assess --type install`
/// asks): what [`crate::macos::gatekeeper_verdict`] reads. `Err` when it
/// could not judge, with the error's code, or cannot be asked on this macOS.
pub fn assess(path: &Path) -> Result<Assessment, String> {
    let gatekeeper = Gatekeeper::find()?;
    let bytes = path.as_os_str().as_encoded_bytes();
    // SAFETY: the path's bytes, read for their length and copied.
    let url = Owned::new(unsafe {
        CFURLCreateFromFileSystemRepresentation(
            std::ptr::null(),
            bytes.as_ptr(),
            bytes.len() as CFIndex,
            0,
        )
    })
    .ok_or("no URL for the package")?;
    // SAFETY: the framework's constant key and value; the dictionary
    // retains them.
    let context = unsafe {
        let keys = [gatekeeper.context_operation];
        let values = [gatekeeper.operation_install];
        Owned::new(CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        ))
        .ok_or("no context for the assessment")?
    };
    let mut error: CFTypeRef = std::ptr::null();
    // SAFETY: live objects; an error, if any, is ours to release.
    let made = unsafe {
        (gatekeeper.create)(url.0, ASSESS_ENFORCE | ASSESS_ORIGIN, context.0, &mut error)
    };
    let Some(assessment) = Owned::new(made) else {
        // SAFETY: an error the call made, read then released.
        let code = if error.is_null() {
            0
        } else {
            unsafe { CFErrorGetCode(error) }
        };
        release_error(error);
        return Err(format!("no assessment (error {code})"));
    };
    release_error(error);
    let mut error: CFTypeRef = std::ptr::null();
    // SAFETY: a live assessment.
    let result =
        Owned::new(unsafe { (gatekeeper.copy_result)(assessment.0, ASSESS_ENFORCE, &mut error) });
    release_error(error);
    let result = result.ok_or("no result of the assessment")?;
    // The result and its authority hold the values.
    let authority = value(result.0, gatekeeper.authority);
    Ok(Assessment {
        verdict: boolean(value(result.0, gatekeeper.verdict)),
        source: string(value(authority, gatekeeper.source)),
        originator: string(value(result.0, gatekeeper.originator)),
        overridden: string(value(authority, gatekeeper.authority_override)),
        own_verdict: boolean(value(authority, gatekeeper.authority_original_verdict)),
    })
}

/// A random number, from the system's generator.
pub fn random() -> u64 {
    let mut bytes = [0u8; 8];
    match File::open("/dev/urandom").and_then(|mut file| file.read_exact(&mut bytes)) {
        Ok(()) => u64::from_le_bytes(bytes),
        // No randomness: the clock's nanoseconds, which only spread the
        // checks.
        Err(_) => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::from(d.subsec_nanos()))
            .unwrap_or(0),
    }
}

/// fsync(2): what is written goes to the disk or the server, not
/// necessarily out of the drive's own memory, as `File::sync_all`'s does.
pub fn sync(file: &File) -> std::io::Result<()> {
    // SAFETY: a file descriptor the caller holds open.
    match unsafe { fsync(file.as_raw_fd()) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// Takes the lock file `path` (made if missing, never through a link):
/// held until the file is dropped; `None` if another process holds it.
pub fn lock(path: &Path) -> Result<Option<File>, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc_o_nofollow())
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;
    const EWOULDBLOCK: i32 = 35;
    // SAFETY: a file descriptor this function holds open.
    if unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) } == 0 {
        return Ok(Some(file));
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(EWOULDBLOCK) {
        Ok(None)
    } else {
        Err(format!("{}: {error}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_null_object_is_not_owned_and_nothing_is_released() {
        assert!(Owned::new(std::ptr::null()).is_none());
        assert!(data(&[1, 2, 3]).is_some());
    }

    /// Every name of Gatekeeper's is on this macOS; one that is not there is
    /// an error with its name, not the end of the program.
    #[test]
    fn gatekeepers_names_are_looked_up() {
        assert!(Gatekeeper::find().is_ok());
        for missing in [c"SecAssessmentNotThere", c"kSecAssessmentNotThere"] {
            let said = format!("this macOS has no {}", missing.to_string_lossy());
            assert_eq!(address(missing), Err(said.clone()));
            assert_eq!(constant(missing), Err(said));
        }
    }
}
