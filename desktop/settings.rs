use crate::shared::*;
use anyhow::{Context, Result, ensure};
use std::{
    env, fs, io,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};
use windows::{
    Win32::{System::Com::*, UI::Shell::*},
    core::{HSTRING, Interface},
};
use winreg::{RegKey, enums::*};

pub const GROUPS: [&[&str]; 6] = [
    &[".psd", ".psb"],
    &[".ai"],
    &[".cdr"],
    &[".fig"],
    &[".eps"],
    &[".tif", ".tiff"],
];
const ID: &str = "{1ABA5061-731E-45F8-9ACF-E4E1981BCA86}";
const SETTINGS: &str = r"Software\Thumbmatic";
const REMOVE: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Thumbmatic";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
fn user() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}
fn read(key: &str, name: &str) -> Option<String> {
    user().open_subkey(key).ok()?.get_value(name).ok()
}
fn set(key: &str, name: &str, value: &str) -> Result<()> {
    user().create_subkey(key)?.0.set_value(name, &value)?;
    Ok(())
}
fn delete(key: &str, name: &str) {
    if let Ok(k) = user().open_subkey_with_flags(key, KEY_SET_VALUE) {
        let _ = k.delete_value(name);
    }
}
fn class() -> String {
    format!(r"Software\Classes\CLSID\{ID}")
}
fn server() -> String {
    format!(r"{}\InprocServer32", class())
}
fn handler(ext: &str) -> String {
    format!(r"Software\Classes\{ext}\ShellEx\{{E357FCCD-A995-4576-B01F-234630154E96}}")
}
fn enabled(ext: &str) -> bool {
    read(&handler(ext), "").as_deref() == Some(ID)
}
pub fn current() -> [bool; 6] {
    GROUPS.map(|group| group.iter().any(|ext| enabled(ext)))
}
pub fn healthy() -> bool {
    let Ok(exe) = env::current_exe() else {
        return false;
    };
    let dll = exe.with_file_name(FILES[1]);
    dll.exists()
        && exe.with_file_name(FILES[2]).exists()
        && read(&server(), "").map(PathBuf::from).as_ref() == Some(&dll)
}
fn configure(ext: &str, on: bool) -> Result<()> {
    if enabled(ext) == on {
        return Ok(());
    }
    let key = handler(ext);
    if on {
        set(SETTINGS, ext, &read(&key, "").unwrap_or_default())?;
        set(&key, "", ID)?;
    } else {
        let old = read(SETTINGS, ext).unwrap_or_default();
        if old.is_empty() {
            user()
                .open_subkey_with_flags(key, KEY_SET_VALUE)?
                .delete_value("")?;
        } else {
            set(&key, "", &old)?;
        }
    }
    Ok(())
}
fn notify() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) }
}
pub fn apply(values: [bool; 6]) -> Result<()> {
    for (group, value) in GROUPS.iter().zip(values) {
        for ext in *group {
            configure(ext, value)?;
        }
    }
    notify();
    Ok(())
}
fn plain(dir: &Path) -> bool {
    dir.symlink_metadata()
        .is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
}
pub fn cache(clear: bool, legacy: bool) -> Result<u64> {
    let dir = root()?.join("Cache");
    if !plain(&dir) {
        return Ok(0);
    }
    let mut total = 0;
    for entry in fs::read_dir(dir)?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(stem) = name.strip_suffix(".png") else {
            continue;
        };
        if stem.ends_with(".draft") {
            continue;
        }
        if clear || (legacy && stem.len() == 16 && stem.chars().all(|c| c.is_ascii_hexdigit())) {
            match fs::remove_file(entry.path()) {
                Ok(()) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            }
        }
        if let Ok(meta) = entry.metadata() {
            total += meta.len();
        }
    }
    Ok(total)
}
fn build(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("build-"))
        .is_some_and(|id| id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit()))
}
fn retire(dir: &Path) -> io::Result<()> {
    if !build(dir) || !plain(dir) {
        return Ok(());
    }
    for name in &FILES[1..3] {
        let path = dir.join(name);
        if path.exists() {
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(path)?;
        }
    }
    for name in FILES.into_iter().chain(["QuickFolio.exe"]) {
        let file = dir.join(name);
        if name.contains('/')
            && (!plain(&dir.join("Ghostscript")) || !plain(file.parent().unwrap()))
        {
            continue;
        }
        if file.is_file() {
            fs::remove_file(file)?;
        }
    }
    if plain(&dir.join("Ghostscript")) {
        for name in ["Ghostscript/bin", "Ghostscript/doc", "Ghostscript"] {
            let _ = fs::remove_dir(dir.join(name));
        }
    }
    let _ = fs::remove_dir(dir);
    Ok(())
}
fn cleanup(app: &Path, remove: bool) -> Result<()> {
    let root = root()?;
    let mut retry = false;
    for parent in [root.clone(), root.with_file_name("QuickFolio")] {
        if !plain(&parent) {
            continue;
        }
        for entry in fs::read_dir(parent)?.flatten() {
            if !remove && Some(entry.path().as_path()) == app.parent() {
                continue;
            }
            if retire(&entry.path()).is_err() {
                retry = true;
            }
        }
    }
    if retry && !remove {
        set(
            RUN,
            "ThumbmaticCleanup",
            &format!("\"{}\" /cleanup", app.display()),
        )?;
    } else {
        delete(RUN, "ThumbmaticCleanup");
    }
    Ok(())
}
fn shortcut(app: &Path, remove: bool) -> Result<()> {
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None)?;
        let dir = PathBuf::from(std::ffi::OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0.cast()));
        let target = dir.join("Thumbmatic.lnk");
        if remove {
            if target.exists() {
                fs::remove_file(target)?;
            }
        } else {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let path = HSTRING::from(app.as_os_str());
            link.SetPath(&path)?;
            link.SetIconLocation(&path, 0)?;
            link.SetWorkingDirectory(&HSTRING::from(app.parent().unwrap().as_os_str()))?;
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(target.as_os_str()), true)?;
            let _ = fs::remove_file(dir.join("QuickFolio.lnk"));
        }
    }
    Ok(())
}
pub fn prepare(mode: &str) -> Result<bool> {
    let app = env::current_exe()?;
    let dir = app.parent().context("Missing installation folder")?;
    let version = dir.file_name().unwrap().to_string_lossy();
    let root = root()?;
    ensure!(
        build(dir) && dir.parent() == Some(&root),
        "Run Thumbmatic.exe to install the app."
    );
    if mode == "/register" {
        for file in FILES {
            ensure!(dir.join(file).is_file(), "Missing {file}");
        }
        let legacy = r"Software\QuickFolio";
        let upgrade = read(legacy, "Installed").is_some();
        let first = !upgrade && read(SETTINGS, "Installed").is_none();
        if upgrade {
            let old = root.with_file_name("QuickFolio").join("Cache");
            if plain(&old) && !root.join("Cache").exists() {
                let _ = fs::rename(old, root.join("Cache"));
            }
        }
        shortcut(&app, false)?;
        set(&server(), "ThreadingModel", "Apartment")?;
        user()
            .create_subkey(class())?
            .0
            .set_value("DisableProcessIsolation", &1u32)?;
        for ext in GROUPS.iter().flat_map(|group| group.iter()) {
            if upgrade && read(SETTINGS, ext).is_none() {
                set(SETTINGS, ext, &read(legacy, ext).unwrap_or_default())?;
            }
            if first || read(SETTINGS, ext).is_none() {
                configure(ext, true)?;
            }
        }
        set(REMOVE, "DisplayName", "Thumbmatic")?;
        set(REMOVE, "DisplayVersion", "1.5")?;
        set(REMOVE, "DisplayIcon", &app.to_string_lossy())?;
        set(
            REMOVE,
            "UninstallString",
            &format!("\"{}\" /uninstall", app.display()),
        )?;
        set(&server(), "", &dir.join(FILES[1]).to_string_lossy())?;
        set(SETTINGS, "Installed", &version)?;
        notify();
        if upgrade {
            let _ = user().delete_subkey_all(legacy);
            let _ = user().delete_subkey_all(REMOVE.replace("Thumbmatic", "QuickFolio"));
            delete(RUN, "QuickFolioCleanup");
        }
        let _ = cache(false, true);
        cleanup(&app, false)?;
        return Ok(false);
    }
    if read(SETTINGS, "Installed").as_deref() != Some(version.as_ref()) {
        return Ok(false);
    }
    if mode == "/uninstall" {
        apply([false; 6])?;
        shortcut(&app, true)?;
        for key in [class(), REMOVE.into(), SETTINGS.into()] {
            let _ = user().delete_subkey_all(key);
        }
        let _ = cache(true, false);
        for file in ["activity.txt", "window.png"] {
            let _ = fs::remove_file(root.join(file));
        }
        cleanup(&app, true)?;
        return Ok(false);
    }
    if mode == "/cleanup" || read(RUN, "ThumbmaticCleanup").is_some() {
        cleanup(&app, false)?;
    }
    Ok(mode != "/cleanup")
}
