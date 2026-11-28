// Embeds the SkySight icon (cloud with piercing eyes) into skysight.exe using the Windows SDK resource compiler, when present.
use std::{env, fs, path::PathBuf, process::Command};

fn find_rc() -> Option<PathBuf> {
    let base = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut vers: Vec<PathBuf> = fs::read_dir(&base).ok()?.flatten().map(|e| e.path()).collect();
    vers.sort();
    vers.reverse();
    vers.into_iter().map(|v| v.join("x64").join("rc.exe")).find(|p| p.is_file())
}

fn main() {
    println!("cargo:rerun-if-changed=web/skysight.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() != "windows" {
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let ico = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("web").join("skysight.ico");
    if !ico.is_file() {
        return;
    }
    let rc_file = out.join("skysight.rc");
    fs::write(&rc_file, format!("1 ICON \"{}\"\n", ico.display().to_string().replace('\\', "/"))).unwrap();
    let res = out.join("skysight.res");
    let Some(rc) = find_rc() else { return };
    let ok = Command::new(rc).args(["/nologo", "/fo"]).arg(&res).arg(&rc_file).status().map(|s| s.success()).unwrap_or(false);
    if ok {
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
}
