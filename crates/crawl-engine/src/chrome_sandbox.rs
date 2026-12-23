//! Shared Chrome sandbox policy for every headless Chrome launch (JS rendering and PDF export).
//!
//! The Chrome sandbox stays on by default. It is only turned off when this process already runs as
//! root or inside a container, or after Chrome itself reports that the operating system blocks it.

/// Chrome flag that turns the sandbox off.
pub const NO_SANDBOX_ARG: &str = "--no-sandbox";

/// Lowercase phrases Chrome prints when the operating system or container blocks its sandbox.
///
/// Every phrase contains a space, so a percent-encoded URL in the log can never match one.
const SANDBOX_ERROR_PHRASES: &[&str] = &[
    "no usable sandbox",
    "running as root without --no-sandbox is not supported",
    "suid sandbox helper binary was found, but is not configured correctly",
    "setuid sandbox is not running as root",
    "failed to move to new namespace",
    "check failed: sandbox::credentials::",
];

/// Return true when Chrome cannot use its sandbox in this process at all (root or container).
#[must_use]
pub fn should_disable_sandbox_initially() -> bool {
    is_running_as_root() || is_running_in_container()
}

/// Return true when Chrome stderr shows that the operating system blocked the sandbox at launch.
///
/// Chrome checks its sandbox before it opens any page. Output after the first page console message
/// is ignored, so a crawled page cannot fake this error with `console.log`.
#[must_use]
pub fn is_sandbox_launch_error(stderr: &str) -> bool {
    stderr
        .lines()
        .take_while(|line| !line.contains(":CONSOLE"))
        .any(|line| {
            let lower = line.to_ascii_lowercase();
            SANDBOX_ERROR_PHRASES
                .iter()
                .any(|phrase| lower.contains(phrase))
        })
}

#[cfg(unix)]
fn is_running_as_root() -> bool {
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    // SAFETY: POSIX `geteuid()` takes no arguments, is thread-safe, and has no failure modes.
    unsafe { geteuid() == 0 }
}

#[cfg(not(unix))]
fn is_running_as_root() -> bool {
    false
}

fn is_running_in_container() -> bool {
    #[cfg(unix)]
    if std::path::Path::new("/.dockerenv").exists() {
        return true;
    }
    for key in ["KUBERNETES_SERVICE_HOST", "container"] {
        if std::env::var_os(key).is_some_and(|v| !v.is_empty()) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_real_chrome_sandbox_launch_errors() {
        for stderr in [
            "[1:1:0101/000000.000:FATAL:zygote_host_impl_linux.cc(128)] No usable sandbox! If you are running on Ubuntu 23.10+ see docs.",
            "[1:1:0101/000000.000:ERROR:zygote_host_impl_linux.cc(100)] Running as root without --no-sandbox is not supported. See https://crbug.com/638180.",
            "[1:1:0101/000000.000:FATAL:setuid_sandbox_host.cc(163)] The SUID sandbox helper binary was found, but is not configured correctly. Rather than run without sandboxing I'm aborting now.",
            "Failed to move to new namespace: PID namespaces supported, Network namespace supported, but failed: errno = Operation not permitted",
            "[1:1:0101/000000.000:FATAL:zygote_main_linux.cc(162)] Check failed: sandbox::Credentials::MoveToNewUserNS().",
        ] {
            assert!(is_sandbox_launch_error(stderr), "must detect: {stderr}");
        }
    }

    #[test]
    fn ignores_other_chrome_failures() {
        for stderr in [
            "",
            "[1:1:0101/000000.000:ERROR:gpu_process_host.cc(991)] GPU process launch failed",
            "[1:1:0101/000000.000:ERROR:bus.cc(407)] Failed to connect to the bus",
            "error while loading shared libraries: libnss3.so",
            "handshake failed for https://evil.example/no%20usable%20sandbox",
        ] {
            assert!(!is_sandbox_launch_error(stderr), "must ignore: {stderr}");
        }
    }

    #[test]
    fn page_console_output_cannot_fake_a_sandbox_error() {
        for stderr in [
            "[1:1:0101/000000.000:INFO:CONSOLE(1)] \"No usable sandbox!\", source: https://evil.example/ (1)",
            "[1:1:0101/000000.000:INFO:CONSOLE:1] \"first line\nNo usable sandbox!\", source: https://evil.example/ (1)",
        ] {
            assert!(!is_sandbox_launch_error(stderr), "must ignore: {stderr}");
        }
    }
}
