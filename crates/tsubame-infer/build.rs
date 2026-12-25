//! Builds the pinned llama.cpp and tsubame's shim over it when the `llama`
//! feature is on. Without the feature this script does nothing and the crate
//! has no native code.
//!
//! The script never downloads anything. The llama.cpp source must already be
//! on disk, put there and verified by `scripts/fetch-llama.sh`; the build
//! refuses a checkout that the script did not verify against
//! `llama.cpp.lock`. CMake does the compiling (it is llama.cpp's own build
//! system), driven by `native/CMakeLists.txt`.
//!
//! Environment:
//!
//! * `TSUBAME_LLAMA_SRC`: the llama.cpp checkout
//!   (default `third_party/llama.cpp` in the workspace).
//! * `TSUBAME_LLAMA_BUILD_DIR`: where CMake builds (default: a directory
//!   under Cargo's target directory, shared by debug and release builds).
//! * `TSUBAME_LLAMA_CPU`: `native` (default: whatever the build machine has),
//!   `x86-64-v3` (AVX2, portable between recent x86 machines) or `baseline`
//!   (SSE4.2 only).
//! * `CMAKE`: the cmake executable (default `cmake`).
//! * `MACOSX_DEPLOYMENT_TARGET` (macOS): the oldest macOS the program is
//!   for, as for the Rust code; passed on to CMake, so that llama.cpp's
//!   objects are compiled for it too, and not for the SDK's own version.
//!
//! With or without the feature, on Windows the program gets tsubame's icon
//! (`packaging/windows/icon/resource.rs`), which Task Manager shows.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "../../packaging/windows/icon/resource.rs"]
mod resource;

// Refuses a Windows build without Control Flow Guard, /CETCOMPAT and
// /DEPENDENTLOADFLAG (see .cargo/config.toml).
#[path = "../../packaging/windows/hardening.rs"]
mod hardening;

fn main() {
    hardening::require();
    println!("cargo:rerun-if-changed=build.rs");
    resource::embed(
        "rustc-link-arg-bin=tsubame-infer",
        &resource::Program {
            file: "tsubame-infer.exe",
            description: "tsubame の AI による変換",
            dll: false,
        },
    );
    if env::var_os("CARGO_FEATURE_LLAMA").is_none() {
        return;
    }
    if let Err(message) = build() {
        // Cargo shows this text when the build script fails.
        eprintln!("\nerror: cannot build tsubame-infer with the `llama` feature\n\n{message}\n");
        std::process::exit(1);
    }
}

fn build() -> Result<(), String> {
    let manifest_dir = PathBuf::from(env_var("CARGO_MANIFEST_DIR")?);
    let workspace = manifest_dir
        .parent()
        .and_then(Path::parent)
        .ok_or("the crate is not inside the tsubame workspace")?
        .to_path_buf();
    let native = manifest_dir.join("native");
    let lock_path = manifest_dir.join("llama.cpp.lock");

    for name in [
        "TSUBAME_LLAMA_SRC",
        "TSUBAME_LLAMA_BUILD_DIR",
        "TSUBAME_LLAMA_CPU",
        "CMAKE",
        "MACOSX_DEPLOYMENT_TARGET",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    println!("cargo:rerun-if-changed={}", lock_path.display());
    for file in ["CMakeLists.txt", "tsubame_llama.cpp", "tsubame_llama.h"] {
        println!("cargo:rerun-if-changed={}", native.join(file).display());
    }

    let lock = parse_lock(&lock_path)?;
    let commit = lock
        .get("commit")
        .ok_or("llama.cpp.lock has no `commit`")?
        .clone();
    let archive_sha256 = lock
        .get("archive_sha256")
        .ok_or("llama.cpp.lock has no `archive_sha256`")?
        .clone();

    let source = match env::var_os("TSUBAME_LLAMA_SRC") {
        Some(path) => PathBuf::from(path),
        None => workspace.join("third_party").join("llama.cpp"),
    };
    let source = fs::canonicalize(&source).map_err(|_| {
        format!(
            "the llama.cpp source is not at {}.\nRun scripts/fetch-llama.sh, which downloads \
             the pinned commit and verifies it.",
            source.display()
        )
    })?;

    // The fetch script records what it verified next to the checkout.
    let stamp_path = stamp_path(&source);
    println!("cargo:rerun-if-changed={}", stamp_path.display());
    let stamp = fs::read_to_string(&stamp_path).unwrap_or_default();
    let expected = format!("{commit} {archive_sha256}");
    if stamp.trim() != expected {
        return Err(format!(
            "the llama.cpp checkout at {} was not verified against llama.cpp.lock\n\
             (expected `{expected}` in {}).\nRun scripts/fetch-llama.sh.",
            source.display(),
            stamp_path.display()
        ));
    }

    let cpu = env::var("TSUBAME_LLAMA_CPU").unwrap_or_else(|_| "native".to_string());
    if !["native", "x86-64-v3", "baseline"].contains(&cpu.as_str()) {
        return Err(format!(
            "TSUBAME_LLAMA_CPU must be native, x86-64-v3 or baseline, not `{cpu}`"
        ));
    }
    // The program checks, before it loads anything, that the processor it
    // runs on has what the runtime was compiled to use (`process.rs`).
    println!("cargo:rustc-env=TSUBAME_LLAMA_CPU_BUILT={cpu}");
    // With MSVC, the C++ objects must use the C runtime the Rust ones use:
    // the DLLs by default, or, with `-C target-feature=+crt-static`, the
    // static libraries (a program that then needs no Visual C++ runtime to
    // be installed; `.cargo/config.toml` switches it on for this workspace).
    let msvc = env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|e| e == "msvc");
    let crt_static = env::var("CARGO_CFG_TARGET_FEATURE")
        .is_ok_and(|features| features.split(',').any(|f| f == "crt-static"));
    let variant = if msvc && crt_static {
        format!("{cpu}-static-crt")
    } else {
        cpu.clone()
    };
    let build_dir = match env::var_os("TSUBAME_LLAMA_BUILD_DIR") {
        Some(path) => PathBuf::from(path),
        None => default_build_dir(&variant)?,
    };
    fs::create_dir_all(&build_dir).map_err(|e| format!("creating {}: {e}", build_dir.display()))?;

    let cmake = env::var("CMAKE").unwrap_or_else(|_| "cmake".to_string());
    let mut configure = Command::new(&cmake);
    configure
        .arg("-S")
        .arg(&native)
        .arg("-B")
        .arg(&build_dir)
        .arg("-DCMAKE_BUILD_TYPE=Release")
        .arg(format!("-DTSUBAME_LLAMA_SRC={}", cmake_path(&source)))
        .arg(format!("-DTSUBAME_LLAMA_COMMIT={commit}"))
        .arg(format!("-DTSUBAME_LLAMA_CPU={cpu}"));
    // CMake reads the variable only when it configures a build directory
    // for the first time; given explicitly, a changed one reaches a
    // directory configured before.
    let macos = env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos");
    if let (true, Ok(minimum)) = (macos, env::var("MACOSX_DEPLOYMENT_TARGET")) {
        configure.arg(format!("-DCMAKE_OSX_DEPLOYMENT_TARGET={minimum}"));
    }
    if msvc {
        configure.arg(format!(
            "-DCMAKE_MSVC_RUNTIME_LIBRARY={}",
            if crt_static {
                "MultiThreaded"
            } else {
                "MultiThreadedDLL"
            }
        ));
        // Control Flow Guard for llama.cpp's code too, when the Rust side
        // has it (`.cargo/config.toml`; the check above refuses a Windows
        // build without it). Code compiled without it would still link
        // into a program marked as guarded, and its indirect calls would
        // simply go unchecked: nothing would say so.
        configure.arg(format!(
            "-DTSUBAME_LLAMA_GUARD={}",
            if hardening::control_flow_guard() {
                "ON"
            } else {
                "OFF"
            }
        ));
    }
    run(&mut configure, "cmake (configure)")?;

    let jobs = env::var("NUM_JOBS").unwrap_or_else(|_| "1".to_string());
    let mut compile = Command::new(&cmake);
    compile
        .arg("--build")
        .arg(&build_dir)
        .args(["--config", "Release", "--target", "tsubame_llama"])
        .args(["--parallel", &jobs]);
    run(&mut compile, "cmake (build)")?;

    let link_path = build_dir.join("tsubame-link.txt");
    let link = fs::read_to_string(&link_path)
        .map_err(|e| format!("reading {}: {e}", link_path.display()))?;
    println!(
        "cargo:rustc-link-search=native={}",
        build_dir.join("lib").display()
    );
    for line in link.lines().filter(|l| !l.trim().is_empty()) {
        println!("cargo:rustc-link-lib={}", line.trim());
    }
    Ok(())
}

fn env_var(name: &str) -> Result<String, String> {
    env::var(name).map_err(|_| format!("{name} is not set"))
}

/// `key = value` lines; `#` starts a comment.
fn parse_lock(path: &Path) -> Result<HashMap<String, String>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    Ok(text
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
        .collect())
}

/// `<checkout>.verified`, next to the checkout so that the checkout itself
/// stays exactly the upstream tree.
fn stamp_path(source: &Path) -> PathBuf {
    let mut name = source
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".verified");
    source.with_file_name(name)
}

/// A build directory under Cargo's target directory that debug, release and
/// test builds share, so llama.cpp is compiled once.
fn default_build_dir(cpu: &str) -> Result<PathBuf, String> {
    // OUT_DIR is <target>[/<triple>]/<profile>/build/.../out; how many
    // directories lie between `build` and `out` depends on Cargo's version.
    let out_dir = PathBuf::from(env_var("OUT_DIR")?);
    let base = out_dir
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
        .and_then(Path::parent)
        .ok_or("unexpected OUT_DIR layout; set TSUBAME_LLAMA_BUILD_DIR")?;
    Ok(base.join("tsubame-llama").join(cpu))
}

/// CMake wants forward slashes, and no `\\?\` prefix, on Windows.
fn cmake_path(path: &Path) -> String {
    let text = path.display().to_string();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.replace('\\', "/")
}

fn run(command: &mut Command, what: &str) -> Result<(), String> {
    let status = command.status().map_err(|e| {
        format!(
            "could not run {what}: {e}\nThe `llama` feature needs CMake 3.16 or newer and a \
             C++17 compiler."
        )
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{what} failed: {status}"))
    }
}
