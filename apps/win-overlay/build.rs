use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=resources/tlpack.rc");
    println!("cargo:rerun-if-changed=../../installer/tlpack.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = manifest_dir.join("resources").join("tlpack.rc");
    let ico_dir = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .join("installer");

    if !rc_path.is_file() || !ico_dir.join("tlpack.ico").is_file() {
        println!(
            "cargo:warning=Skipping Windows icon/version resource embedding (missing {} or tlpack.ico).",
            rc_path.display()
        );
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    match target_env.as_str() {
        "gnu" => compile_gnu_resource(&rc_path, &ico_dir, &out_dir),
        "msvc" => compile_msvc_resource(&rc_path, &ico_dir, &out_dir),
        other => {
            println!("cargo:warning=Unsupported Windows target env '{other}' for resource embedding.");
        }
    }
}

fn compile_gnu_resource(rc_path: &Path, ico_dir: &Path, out_dir: &Path) {
    let out_obj = out_dir.join("tlpack_res.o");
    let candidates = ["windres", "x86_64-w64-mingw32-windres"];

    for tool in candidates {
        let status = Command::new(tool)
            .arg("-I")
            .arg(ico_dir)
            .arg("-i")
            .arg(rc_path)
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&out_obj)
            .status();

        if let Ok(st) = status
            && st.success()
        {
            println!("cargo:rustc-link-arg-bin=win-overlay={}", out_obj.display());
            return;
        }
    }

    println!("cargo:warning=windres not found on PATH; TLPack.exe will build without embedded ICO resource.");
}

fn compile_msvc_resource(rc_path: &Path, ico_dir: &Path, out_dir: &Path) {
    let out_res = out_dir.join("tlpack.res");
    let rc_exe = find_msvc_rc_exe().unwrap_or_else(|| PathBuf::from("rc.exe"));

    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/I")
        .arg(ico_dir)
        .arg("/fo")
        .arg(&out_res)
        .arg(rc_path)
        .status();

    match status {
        Ok(st) if st.success() => {
            println!("cargo:rustc-link-arg-bin=win-overlay={}", out_res.display());
        }
        Ok(st) => {
            println!(
                "cargo:warning=rc.exe ({}) exited with {st}; TLPack.exe will build without embedded ICO resource.",
                rc_exe.display()
            );
        }
        Err(err) => {
            println!(
                "cargo:warning=rc.exe ({}) unavailable ({err}); TLPack.exe will build without embedded ICO resource.",
                rc_exe.display()
            );
        }
    }
}

fn find_msvc_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }

    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(kits_bin).ok()?;
    let mut versions: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path().join("x64").join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    versions.sort();
    versions.pop()
}
