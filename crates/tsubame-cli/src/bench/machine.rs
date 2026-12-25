//! A one-line description of the machine a benchmark ran on.
//!
//! Only hardware and OS family are reported (CPU model, core count, OS,
//! architecture, SIMD level). Nothing that identifies the host or user.

/// CPU model name, if the platform exposes one.
fn cpu_model() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
        for key in ["model name", "Model", "Hardware", "cpu model"] {
            for line in info.lines() {
                if let Some((name, value)) = line.split_once(':')
                    && name.trim() == key
                    && !value.trim().is_empty()
                {
                    return Some(value.trim().to_string());
                }
            }
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("sysctl")
            .args(["-n", "machdep.cpu.brand_string"])
            .output()
            .ok()?;
        let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
        (!name.is_empty()).then_some(name)
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var("PROCESSOR_IDENTIFIER").ok()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

fn simd() -> &'static str {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx512f") {
            "avx512"
        } else if std::arch::is_x86_feature_detected!("avx2") {
            "avx2"
        } else if std::arch::is_x86_feature_detected!("avx") {
            "avx (no avx2)"
        } else {
            "sse2"
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        "neon"
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        "unknown"
    }
}

/// For example `Some CPU @ 3.0GHz | 8 logical cores | linux x86_64 | avx2`.
pub fn describe() -> String {
    let cores = std::thread::available_parallelism().map_or(0, usize::from);
    format!(
        "{} | {} logical cores | {} {} | {}",
        cpu_model().unwrap_or_else(|| "unknown CPU".to_string()),
        cores,
        std::env::consts::OS,
        std::env::consts::ARCH,
        simd()
    )
}

/// `release` or `debug`, from how this binary was compiled.
pub fn build_profile() -> &'static str {
    if cfg!(debug_assertions) {
        "debug (unoptimized: numbers are not meaningful)"
    } else {
        "release"
    }
}
