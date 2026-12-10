//! `tsubame-infer`: the inference process. Started by the engine host and
//! by nothing else; see `tsubame_infer::process`.

// Everything in the Windows package must run on a freshly installed Windows,
// which has no Visual C++ runtime DLLs: see `.cargo/config.toml`. For this
// program that includes llama.cpp, which `build.rs` has CMake compile to
// match. (rustdoc is not given the compiler's flags, so it is left out.)
#[cfg(all(
    windows,
    target_env = "msvc",
    not(target_feature = "crt-static"),
    not(doc),
    not(doctest)
))]
compile_error!(
    "tsubame's Windows binaries are linked with the static C runtime. It is switched on in \
     .cargo/config.toml; RUSTFLAGS in the environment replaces that setting, so add \
     `-C target-feature=+crt-static` to it."
);

fn main() -> std::process::ExitCode {
    tsubame_infer::process::run(std::env::args().skip(1).collect())
}
