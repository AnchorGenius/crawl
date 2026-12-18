//! Embeds the canonical Logo A2 multi-size ICO into Windows `ag-crawl-rune.exe` binaries
//! without adding any third-party build dependency. No-op on Linux and macOS targets.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app-icon.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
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

    let escaped_ico = ico_path.display().to_string().replace('\\', "\\\\");
    let rc_content = format!("1 ICON \"{escaped_ico}\"\n");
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
            println!("cargo:rustc-link-arg-bin=ag-crawl-rune={}", res_path.display());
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
    for candidate in ["rc.exe", "rc", "llvm-rc", "llvm-rc.exe"] {
        if Command::new(candidate)
            .arg("/?")
            .output()
            .is_ok()
        {
            return Some(PathBuf::from(candidate));
        }
    }

    let kits_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let Ok(entries) = fs::read_dir(kits_root) else {
        return None;
    };

    let mut versions: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    versions.sort();
    versions.reverse();

    let arch_dir = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };

    for ver_dir in versions {
        let candidate = ver_dir.join(arch_dir).join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}
