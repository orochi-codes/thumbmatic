use std::{env, fs, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=Thumbmatic.ico");
    println!("cargo:rerun-if-changed=desktop/app.rc");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("app.res");
    let kits = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap()).join("Windows Kits/10/bin");
    let rc = fs::read_dir(kits)
        .unwrap()
        .flatten()
        .map(|e| e.path().join("x64/rc.exe"))
        .filter(|p| p.exists())
        .max()
        .expect("Windows SDK rc.exe");
    assert!(
        Command::new(rc)
            .args(["/nologo", "/fo"])
            .arg(&out)
            .arg("desktop/app.rc")
            .status()
            .unwrap()
            .success()
    );
    for target in ["thumbmatic-setup", "thumbmatic-settings"] {
        println!("cargo:rustc-link-arg-bin={target}={}", out.display());
    }
}
