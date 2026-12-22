//! Embeds the canonical Logo A2 multi-size ICO and VERSIONINFO metadata into Windows
//! `ag-crawl-rune.exe` binaries without adding any third-party build dependency.
//! No-op on Linux and macOS targets.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app-icon.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // Raw `.res` files are linked directly only by MSVC link.exe / lld-link.
    // On `windows-gnu` (MinGW), GNU `ld` rejects raw `.res` files without COFF conversion.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        println!(
            "cargo:warning=Skipping MSVC .res icon embed for non-MSVC Windows target"
        );
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let ico_path = manifest_dir.join("assets").join("app-icon.ico");
    if !ico_path.is_file() {
        println!(
            "cargo:warning=Windows icon not found at {}; skipping exe icon embed",
            ico_path.display()
        );
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
    let rc_path = out_dir.join("ag_crawl_icon.rc");
    let res_path = out_dir.join("ag_crawl_icon.res");

    let pkg_version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_owned());
    let rc_content = build_windows_rc_content(&ico_path, &pkg_version);
    if let Err(err) = fs::write(&rc_path, rc_content) {
        println!("cargo:warning=Failed to write Windows resource script: {err}");
        return;
    }

    let Some(rc_bin) = find_rc_compiler() else {
        println!(
            "cargo:warning=Windows resource compiler (rc.exe / llvm-rc) not found; skipping exe icon embed"
        );
        return;
    };

    let status = Command::new(&rc_bin)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status();

    match status {
        Ok(st) if st.success() && res_path.is_file() => {
            println!(
                "cargo:rustc-link-arg-bin=ag-crawl-rune={}",
                res_path.display()
            );
        }
        Ok(st) => {
            println!(
                "cargo:warning=Windows resource compiler {} exited with {st}; skipping exe icon embed",
                rc_bin.display()
            );
        }
        Err(err) => {
            println!(
                "cargo:warning=Failed to execute {}: {err}; skipping exe icon embed",
                rc_bin.display()
            );
        }
    }
}

fn find_rc_compiler() -> Option<PathBuf> {
    if cfg!(windows) {
        for candidate in ["rc.exe", "llvm-rc.exe", "llvm-rc"] {
            if let Ok(out) = Command::new(candidate).arg("/?").output()
                && (out.status.success()
                    || String::from_utf8_lossy(&out.stdout).contains("Resource Compiler")
                    || String::from_utf8_lossy(&out.stderr).contains("Resource Compiler"))
            {
                return Some(PathBuf::from(candidate));
            }
        }

        let kits_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
        if let Ok(entries) = fs::read_dir(kits_root) {
            let mut versions: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            versions.sort();
            versions.reverse();

            // Pick the Windows SDK rc.exe matching the *host* architecture (with x64/x86 fallbacks)
            // so cross-compiling arm64 binaries on an x64 host executes a host-runnable rc.exe.
            let host_arches: &[&str] = if cfg!(target_arch = "aarch64") {
                &["arm64", "x64", "x86"]
            } else if cfg!(target_arch = "x86") {
                &["x86", "x64"]
            } else {
                &["x64", "x86"]
            };

            for ver_dir in versions {
                for arch_dir in host_arches {
                    let candidate = ver_dir.join(arch_dir).join("rc.exe");
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
        return None;
    }

    // On non-Windows hosts cross-compiling for Windows MSVC, only probe `llvm-rc` (never bare
    // Unix `rc` which may be the Plan 9 shell or another unrelated tool).
    if let Ok(out) = Command::new("llvm-rc").arg("/?").output()
        && out.status.success()
    {
        return Some(PathBuf::from("llvm-rc"));
    }
    None
}

fn parse_numeric_version_quad(version: &str) -> (u16, u16, u16, u16) {
    let base = version
        .split(['-', '+'])
        .next()
        .unwrap_or("0.0.0");
    let mut parts = base.split('.').map(|p| p.parse::<u16>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn build_windows_rc_content(ico_path: &Path, version: &str) -> String {
    let escaped_ico = ico_path
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\"\"");
    let safe_version = version.replace(['"', '\\', '\r', '\n'], "");
    let (maj, min, pat, rev) = parse_numeric_version_quad(&safe_version);
    format!(
        "1 ICON \"{escaped_ico}\"\n\
\n\
1 VERSIONINFO\n\
FILEVERSION {maj},{min},{pat},{rev}\n\
PRODUCTVERSION {maj},{min},{pat},{rev}\n\
FILEFLAGSMASK 0x3fL\n\
FILEFLAGS 0x0L\n\
FILEOS 0x40004L\n\
FILETYPE 0x1L\n\
FILESUBTYPE 0x0L\n\
BEGIN\n\
  BLOCK \"StringFileInfo\"\n\
  BEGIN\n\
    BLOCK \"040904B0\"\n\
    BEGIN\n\
      VALUE \"CompanyName\", \"AnchorGenius\\0\"\n\
      VALUE \"FileDescription\", \"AnchorGenius Crawl - Local-First SEO Crawler\\0\"\n\
      VALUE \"FileVersion\", \"{safe_version}\\0\"\n\
      VALUE \"InternalName\", \"ag-crawl-rune\\0\"\n\
      VALUE \"LegalCopyright\", \"Copyright (c) 2026 AnchorGenius\\0\"\n\
      VALUE \"OriginalFilename\", \"ag-crawl-rune.exe\\0\"\n\
      VALUE \"ProductName\", \"AnchorGenius Crawl\\0\"\n\
      VALUE \"ProductVersion\", \"{safe_version}\\0\"\n\
    END\n\
  END\n\
  BLOCK \"VarFileInfo\"\n\
  BEGIN\n\
    VALUE \"Translation\", 0x0409, 1200\n\
  END\n\
END\n"
    )
}
