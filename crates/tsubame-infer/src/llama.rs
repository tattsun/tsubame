//! llama.cpp, through tsubame's C shim (`native/tsubame_llama.h`).
//!
//! This module is the only place in the crate with `unsafe` code. It wraps
//! the shim's opaque handles in owning Rust types and nothing more; what to
//! evaluate and what to make of the logits is decided in safe code
//! ([`crate::LlamaScorer`]).

#![allow(unsafe_code)]

use std::ffi::{CString, c_char};
use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use tsubame_neural::model::{ModelError, ModelSpec};
use tsubame_neural::sha256::{Sha256, to_hex};

mod ffi {
    use std::ffi::c_char;

    /// Must equal `TSU_LLAMA_ABI` in `native/tsubame_llama.h`.
    pub const ABI: i32 = 3;

    pub const EVAL_OK: i32 = 0;
    pub const EVAL_CANCELLED: i32 = 1;
    pub const EVAL_NO_ROOM: i32 = 2;

    #[repr(C)]
    pub struct File {
        _opaque: [u8; 0],
    }
    #[repr(C)]
    pub struct Model {
        _opaque: [u8; 0],
    }
    #[repr(C)]
    pub struct Context {
        _opaque: [u8; 0],
    }

    unsafe extern "C" {
        pub fn tsu_llama_abi() -> i32;
        pub fn tsu_llama_commit() -> *const c_char;
        pub fn tsu_llama_system_info(out: *mut c_char, cap: i32) -> i32;

        pub fn tsu_file_open(path: *const c_char) -> *mut File;
        pub fn tsu_file_adopt(os_handle: isize) -> *mut File;
        pub fn tsu_file_read(file: *mut File, buf: *mut u8, cap: usize) -> i64;
        pub fn tsu_file_close(file: *mut File);

        pub fn tsu_model_load(
            file: *mut File,
            gpu_layers: i32,
            pre_tokenizer: *const c_char,
            err: *mut c_char,
            err_cap: usize,
        ) -> *mut Model;
        pub fn tsu_model_free(model: *mut Model);
        pub fn tsu_model_vocab_size(model: *const Model) -> i32;
        pub fn tsu_model_context_length(model: *const Model) -> i32;
        pub fn tsu_model_bos(model: *const Model) -> i32;
        pub fn tsu_model_eos(model: *const Model) -> i32;
        pub fn tsu_model_tokenize(
            model: *const Model,
            text: *const c_char,
            text_len: i32,
            out: *mut i32,
            cap: i32,
        ) -> i32;
        pub fn tsu_model_token_bytes(
            model: *const Model,
            token: i32,
            out: *mut c_char,
            cap: i32,
        ) -> i32;

        pub fn tsu_context_new(
            model: *mut Model,
            n_ctx: i32,
            n_threads: i32,
            cancel: *const i32,
            err: *mut c_char,
            err_cap: usize,
        ) -> *mut Context;
        pub fn tsu_context_free(ctx: *mut Context);
        pub fn tsu_context_set_threads(ctx: *mut Context, n_threads: i32);
        pub fn tsu_context_eval(
            ctx: *mut Context,
            keep: i32,
            tokens: *const i32,
            n: i32,
            logits_from: i32,
            logits_out: *mut f32,
        ) -> i32;
    }
}

fn check_abi() -> Result<(), ModelError> {
    // SAFETY: no arguments; returns a constant.
    let found = unsafe { ffi::tsu_llama_abi() };
    if found == ffi::ABI {
        Ok(())
    } else {
        Err(ModelError::Backend(format!(
            "the native library has ABI {found}, this crate expects {}",
            ffi::ABI
        )))
    }
}

fn error_text(buffer: &[u8]) -> String {
    let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..end]).into_owned()
}

#[cfg(unix)]
fn path_to_c(path: &Path) -> Option<CString> {
    use std::os::unix::ffi::OsStrExt;
    CString::new(path.as_os_str().as_bytes()).ok()
}

#[cfg(not(unix))]
fn path_to_c(path: &Path) -> Option<CString> {
    // The shim converts UTF-8 to the platform's wide form.
    CString::new(path.to_str()?).ok()
}

/// The llama.cpp commit the native library was built from.
pub fn llama_commit() -> String {
    // SAFETY: returns a pointer to a NUL-terminated string constant.
    let text = unsafe { std::ffi::CStr::from_ptr(ffi::tsu_llama_commit()) };
    text.to_string_lossy().into_owned()
}

/// llama.cpp's description of the instruction sets it was compiled with.
pub fn system_info() -> String {
    let mut buffer = vec![0u8; 1024];
    // SAFETY: the buffer is valid for `cap` bytes; the function writes at
    // most `cap` bytes and returns the full length.
    let len =
        unsafe { ffi::tsu_llama_system_info(buffer.as_mut_ptr().cast(), buffer.len() as i32) };
    buffer.truncate((len.max(0) as usize).min(buffer.len()));
    String::from_utf8_lossy(&buffer).trim().to_string()
}

/// A loaded model: weights and vocabulary, shared by contexts.
#[derive(Debug)]
pub struct Model {
    ptr: NonNull<ffi::Model>,
    vocab_size: usize,
    context_length: usize,
    bos: Option<i32>,
    eos: Option<i32>,
    times: LoadTimes,
}

/// What loading a model took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LoadTimes {
    /// Reading the whole file and computing its SHA-256.
    pub hash: Duration,
    /// llama.cpp's own loading, after the hash matched.
    pub load: Duration,
}

// SAFETY: llama.cpp does not mutate a model after loading; tokenization and
// context creation only read it (llama.h documents the tokenization API as
// thread-safe).
unsafe impl Send for Model {}
// SAFETY: as above.
unsafe impl Sync for Model {}

impl Model {
    /// Opens `path`, checks its size and SHA-256 against `spec`, and loads it
    /// only if they match. The file is hashed and loaded through the same
    /// open handle.
    ///
    /// `gpu_layers`: layers to offload if a GPU backend was compiled in;
    /// negative for all, 0 for CPU only.
    pub fn load(path: &Path, spec: &ModelSpec, gpu_layers: i32) -> Result<Model, ModelError> {
        check_abi()?;
        let c_path = path_to_c(path)
            .ok_or_else(|| ModelError::Open(format!("{}: unusable path", path.display())))?;
        // SAFETY: `c_path` is a valid NUL-terminated string.
        let file = unsafe { ffi::tsu_file_open(c_path.as_ptr()) };
        if file.is_null() {
            return Err(ModelError::Open(format!(
                "{}: cannot open the file",
                path.display()
            )));
        }
        Self::load_opened(file, &path.display().to_string(), spec, gpu_layers)
    }

    /// [`Model::load`] for a file somebody else opened: the inference
    /// process gets the model this way from the engine host, because it may
    /// not open files itself.
    pub fn load_file(
        file: std::fs::File,
        spec: &ModelSpec,
        gpu_layers: i32,
    ) -> Result<Model, ModelError> {
        check_abi()?;
        #[cfg(unix)]
        let handle = std::os::fd::IntoRawFd::into_raw_fd(file) as isize;
        #[cfg(windows)]
        let handle = std::os::windows::io::IntoRawHandle::into_raw_handle(file) as isize;
        // SAFETY: `handle` is an open file that this function owns (it was
        // just taken out of `file`) and hands over: the shim closes it,
        // also when it fails.
        let file = unsafe { ffi::tsu_file_adopt(handle) };
        if file.is_null() {
            return Err(ModelError::Open(
                "the inherited model file is not readable".to_string(),
            ));
        }
        Self::load_opened(file, "the inherited model file", spec, gpu_layers)
    }

    /// Hashes and loads `file`, which this function takes over.
    fn load_opened(
        file: *mut ffi::File,
        label: &str,
        spec: &ModelSpec,
        gpu_layers: i32,
    ) -> Result<Model, ModelError> {
        let started = Instant::now();
        let mut hasher = Sha256::new();
        let mut size: u64 = 0;
        let mut buffer = vec![0u8; 1 << 20];
        loop {
            // SAFETY: `file` is open and `buffer` is valid for its length.
            let n = unsafe { ffi::tsu_file_read(file, buffer.as_mut_ptr(), buffer.len()) };
            if n < 0 {
                // SAFETY: `file` is open and not used again.
                unsafe { ffi::tsu_file_close(file) };
                return Err(ModelError::Open(format!("{label}: read error")));
            }
            if n == 0 {
                break;
            }
            hasher.update(&buffer[..n as usize]);
            size += n as u64;
        }
        let digest = hasher.finish();
        if spec.size.is_some_and(|expected| expected != size) || digest != spec.sha256 {
            // SAFETY: `file` is open and not used again.
            unsafe { ffi::tsu_file_close(file) };
            return Err(ModelError::HashMismatch {
                model: spec.name.clone(),
                expected: to_hex(&spec.sha256),
                actual: to_hex(&digest),
            });
        }

        let hashed = Instant::now();
        let mut err = vec![0u8; 2048];
        // SAFETY (for the call below): `file` is open and the call takes
        // ownership of it; `pre_tokenizer` is NULL or a NUL-terminated string
        // that outlives the call; `err` is valid for its length.
        let pre_tokenizer = spec
            .format
            .pre_tokenizer_override()
            .map(|name| CString::new(name).expect("no NUL in a constant"));
        let ptr = unsafe {
            ffi::tsu_model_load(
                file,
                gpu_layers,
                pre_tokenizer
                    .as_ref()
                    .map_or(std::ptr::null(), |s| s.as_ptr()),
                err.as_mut_ptr().cast(),
                err.len(),
            )
        };
        let ptr = NonNull::new(ptr).ok_or_else(|| ModelError::Backend(error_text(&err)))?;
        // SAFETY: `ptr` is a live model for all four calls.
        let (vocab_size, context_length, bos, eos) = unsafe {
            (
                ffi::tsu_model_vocab_size(ptr.as_ptr()),
                ffi::tsu_model_context_length(ptr.as_ptr()),
                ffi::tsu_model_bos(ptr.as_ptr()),
                ffi::tsu_model_eos(ptr.as_ptr()),
            )
        };
        let model = Model {
            ptr,
            vocab_size: vocab_size.max(0) as usize,
            context_length: context_length.max(0) as usize,
            bos: (bos >= 0).then_some(bos),
            eos: (eos >= 0).then_some(eos),
            times: LoadTimes {
                hash: hashed - started,
                load: hashed.elapsed(),
            },
        };
        if model.vocab_size == 0 {
            return Err(ModelError::Backend("the model has no vocabulary".into()));
        }
        Ok(model)
    }

    pub fn vocab_size(&self) -> usize {
        self.vocab_size
    }

    /// What loading took.
    pub fn load_times(&self) -> LoadTimes {
        self.times
    }

    /// The context length the model was trained with.
    pub fn context_length(&self) -> usize {
        self.context_length
    }

    pub fn bos(&self) -> Option<i32> {
        self.bos
    }

    pub fn eos(&self) -> Option<i32> {
        self.eos
    }

    /// Tokenizes `text` as plain text: no special tokens are added, and none
    /// are recognised inside it.
    pub fn tokenize(&self, text: &str) -> Vec<i32> {
        if text.is_empty() {
            return Vec::new();
        }
        let Ok(text_len) = i32::try_from(text.len()) else {
            return Vec::new();
        };
        let mut tokens = vec![0i32; text.len() + 8];
        for _ in 0..2 {
            // SAFETY: `text` is valid for `text_len` bytes and `tokens` for
            // its length; the model is live.
            let n = unsafe {
                ffi::tsu_model_tokenize(
                    self.ptr.as_ptr(),
                    text.as_ptr().cast::<c_char>(),
                    text_len,
                    tokens.as_mut_ptr(),
                    tokens.len() as i32,
                )
            };
            if n >= 0 {
                tokens.truncate(n as usize);
                return tokens;
            }
            if n == i32::MIN {
                break;
            }
            tokens.resize(n.unsigned_abs() as usize, 0);
        }
        Vec::new()
    }

    /// The bytes a token stands for. Not necessarily whole characters.
    pub fn token_bytes(&self, token: i32) -> Vec<u8> {
        let mut bytes = vec![0u8; 32];
        for _ in 0..2 {
            // SAFETY: `bytes` is valid for its length; the model is live.
            let n = unsafe {
                ffi::tsu_model_token_bytes(
                    self.ptr.as_ptr(),
                    token,
                    bytes.as_mut_ptr().cast::<c_char>(),
                    bytes.len() as i32,
                )
            };
            if n >= 0 {
                bytes.truncate(n as usize);
                return bytes;
            }
            bytes.resize(n.unsigned_abs() as usize, 0);
        }
        Vec::new()
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        // SAFETY: the pointer came from `tsu_model_load` and is freed once.
        // Contexts hold an `Arc<Model>`, so none outlives it.
        unsafe { ffi::tsu_model_free(self.ptr.as_ptr()) };
    }
}

/// Why an evaluation did not produce logits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalError {
    /// The cancel flag was raised while evaluating.
    Cancelled,
    /// The tokens do not fit in the context.
    NoRoom,
    Failed,
}

/// One inference context: a key-value cache over a single token sequence.
#[derive(Debug)]
pub struct Context {
    ptr: NonNull<ffi::Context>,
    model: Arc<Model>,
    /// Read by llama.cpp's abort callback through a raw pointer.
    cancel: Arc<AtomicI32>,
    capacity: usize,
}

// SAFETY: a context is tied to no thread; it must only not be used by two
// threads at once, which `&mut self` on `eval` guarantees.
unsafe impl Send for Context {}

impl Context {
    /// A context for up to `capacity` tokens on `threads` threads. Raising
    /// `cancel` to a non-zero value makes a running evaluation stop early.
    pub fn new(
        model: Arc<Model>,
        capacity: usize,
        threads: usize,
        cancel: Arc<AtomicI32>,
    ) -> Result<Context, ModelError> {
        let mut err = vec![0u8; 512];
        let n_ctx = i32::try_from(capacity).unwrap_or(i32::MAX);
        let n_threads = i32::try_from(threads.max(1)).unwrap_or(1);
        // SAFETY: the model is live and kept alive by the `Arc` stored below;
        // `cancel` points into an `Arc` that this context also keeps, so it
        // outlives the native context; `err` is valid for its length.
        let ptr = unsafe {
            ffi::tsu_context_new(
                model.ptr.as_ptr(),
                n_ctx,
                n_threads,
                cancel.as_ptr().cast_const(),
                err.as_mut_ptr().cast(),
                err.len(),
            )
        };
        let ptr = NonNull::new(ptr).ok_or_else(|| ModelError::Backend(error_text(&err)))?;
        Ok(Context {
            ptr,
            model,
            cancel,
            capacity,
        })
    }

    pub fn model(&self) -> &Arc<Model> {
        &self.model
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Evaluations from now on run on `threads` threads (at least one).
    pub fn set_threads(&mut self, threads: usize) {
        let n = i32::try_from(threads.max(1)).unwrap_or(i32::MAX);
        // SAFETY: the context is live and exclusively borrowed.
        unsafe { ffi::tsu_context_set_threads(self.ptr.as_ptr(), n) };
    }

    /// Keeps the first `keep` cached positions, evaluates `tokens` after
    /// them, and returns the logits that follow each token from index
    /// `logits_from` on: `(tokens.len() - logits_from) * vocab_size` values,
    /// row by row.
    ///
    /// After [`EvalError::Cancelled`] the cache holds the first `keep`
    /// positions; after any other error it is empty.
    pub fn eval(
        &mut self,
        keep: usize,
        tokens: &[i32],
        logits_from: usize,
    ) -> Result<Vec<f32>, EvalError> {
        if tokens.is_empty() || logits_from > tokens.len() {
            return Err(EvalError::Failed);
        }
        if keep + tokens.len() > self.capacity {
            return Err(EvalError::NoRoom);
        }
        let rows = tokens.len() - logits_from;
        let mut logits = vec![0f32; rows * self.model.vocab_size];
        // SAFETY: the context is live and exclusively borrowed; `tokens` is
        // valid for `n` values; `logits` has room for the rows the shim
        // writes (it uses the same vocabulary size, taken from the same
        // model).
        let status = unsafe {
            ffi::tsu_context_eval(
                self.ptr.as_ptr(),
                keep as i32,
                tokens.as_ptr(),
                tokens.len() as i32,
                logits_from as i32,
                logits.as_mut_ptr(),
            )
        };
        match status {
            ffi::EVAL_OK => Ok(logits),
            ffi::EVAL_CANCELLED => Err(EvalError::Cancelled),
            ffi::EVAL_NO_ROOM => Err(EvalError::NoRoom),
            _ => Err(EvalError::Failed),
        }
    }

    /// The flag that cancels a running evaluation.
    pub fn cancel_flag(&self) -> &Arc<AtomicI32> {
        &self.cancel
    }

    /// Lowers the cancel flag.
    pub fn reset_cancel(&self) {
        self.cancel.store(0, Ordering::Relaxed);
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: the pointer came from `tsu_context_new` and is freed once,
        // before the model and the cancel flag it refers to.
        unsafe { ffi::tsu_context_free(self.ptr.as_ptr()) };
    }
}
