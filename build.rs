use std::{env, fs, path::{Path, PathBuf}, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/logos/ra-app.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let ico = Path::new("assets/logos/ra-app.ico").canonicalize().unwrap();
    let rc = out.join("app.rc");
    let res = out.join("app.res");
    fs::write(&rc, format!("1 ICON \"{}\"\n", ico.display().to_string().replace("\\", "\\\\"))).unwrap();
    let sdk = env::var_os("ProgramFiles(x86)").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"))
        .join("Windows Kits/10/bin");
    let mut versions: Vec<_> = fs::read_dir(sdk).into_iter().flatten().flatten().map(|e| e.path()).collect();
    versions.sort();
    let compiler = env::var_os("RC").map(PathBuf::from).or_else(|| versions.into_iter().rev()
        .map(|p| p.join("x64/rc.exe")).find(|p| p.is_file())).unwrap_or_else(|| PathBuf::from("rc.exe"));
    let status = Command::new(compiler).arg("/nologo").arg("/fo").arg(&res).arg(&rc).status()
        .expect("Windows SDK resource compiler rc.exe is required");
    assert!(status.success(), "Windows logo resource compilation failed");
    println!("cargo:rustc-link-arg-bins={}", res.display());
}
