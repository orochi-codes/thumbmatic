use crate::paths::{key, root};
use anyhow::{Result, ensure};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};
use windows::{
    Win32::{System::Com::*, UI::Shell::*},
    core::HSTRING,
};

fn refresh(path: &Path, edge: u32) -> windows::core::Result<()> {
    let name = HSTRING::from(path.as_os_str());
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| {
            let item: IShellItem = SHCreateItemFromParsingName(&name, None)?;
            let cache: IThumbnailCache =
                CoCreateInstance(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER)?;
            let mut bitmap = None;
            cache.GetThumbnail(
                &item,
                edge,
                WTS_FORCEEXTRACTION,
                Some(&mut bitmap),
                None,
                None,
            )
        })();
        SHChangeNotify(
            SHCNE_UPDATEITEM,
            SHCNF_PATHW,
            Some(name.as_ptr().cast()),
            None,
        );
        CoUninitialize();
        result
    }
}

fn trim(dir: &Path) -> Result<()> {
    let mut items = Vec::new();
    let mut size = 0;
    for file in fs::read_dir(dir)?.flatten() {
        let path = file.path();
        if path.extension().is_some_and(|e| e == "png")
            && !path.to_string_lossy().ends_with(".draft.png")
        {
            let Ok(meta) = file.metadata() else { continue };
            let time = meta.modified()?;
            size += meta.len();
            items.push((time, path, meta.len()));
        }
    }
    items.sort_by_key(|entry| entry.0);
    for (time, path, len) in items {
        let age = SystemTime::now()
            .duration_since(time)
            .unwrap_or_default()
            .as_secs();
        if age > 604800 || (size > 256 * 1024 * 1024 && age > 60) {
            if fs::remove_file(path).is_ok() {
                size -= len;
            }
        } else {
            break;
        }
    }
    Ok(())
}

fn process(job: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStringExt;
    ensure!(job.metadata()?.len() <= 65540, "invalid preview request");
    let bytes = fs::read(job)?;
    ensure!(
        bytes.len() >= 6 && bytes.len() % 2 == 0,
        "invalid preview request"
    );
    let edge = u32::from_le_bytes(bytes[..4].try_into()?);
    ensure!((32..=1024).contains(&edge), "invalid edge");
    let name: Vec<_> = bytes[4..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&bytes| u16::from_le_bytes(bytes))
        .collect();
    let path = PathBuf::from(std::ffi::OsString::from_wide(&name));
    let base = key(&path, edge)?;
    ensure!(base.with_extension("job") == job, "document changed");
    let done = base.with_extension("png");
    let draft = base.with_extension("draft.png");
    let lock_path = base.with_extension("lock");
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)?;
    if lock.try_lock().is_err() {
        let _ = fs::remove_file(job);
        return Ok(());
    }
    let _ = fs::remove_file(job);
    let result = (|| -> Result<()> {
        if crate::paths::cached(&base, edge).is_some() {
            return Ok(());
        }
        let _ = fs::remove_file(&draft);
        let label = path.file_name().unwrap_or_default().to_string_lossy();
        let activity = root()?.join("activity.txt");
        let _ = fs::write(&activity, format!("Rendering   {label}"));
        let rendered = crate::render(path.clone(), draft.clone(), edge);
        if let Err(error) = rendered {
            let _ = fs::write(
                &activity,
                format!("Preview unavailable   {label}   {error}"),
            );
            let _ = fs::remove_file(&draft);
            return Err(error);
        }
        ensure!(key(&path, edge)? == base, "file changed during rendering");
        // A larger request may have completed while we were decoding.
        let guard = crate::paths::queue_guard()?;
        if crate::paths::cached(&base, edge).is_some() {
            let _ = fs::remove_file(&draft);
        } else {
            for delay in [15, 45, 120, 0] {
                match fs::rename(&draft, &done) {
                    Ok(()) => break,
                    Err(e) if delay > 0 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                        thread::sleep(Duration::from_millis(delay));
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            for smaller in crate::paths::SIZES.into_iter().filter(|s| *s < edge) {
                let _ = fs::remove_file(crate::paths::variant(&base, smaller));
            }
        }
        drop(guard);
        let _ = fs::write(&activity, format!("Ready   {label}"));
        if base.with_extension("shown").exists() {
            thread::sleep(Duration::from_millis(120));
            let update = refresh(&path, edge);
            if let Err(e) = update {
                let _ = fs::write(
                    &activity,
                    format!("Ready   {label}   Refresh pending ({:x})", e.code().0),
                );
            }
        }

        Ok(())
    })();
    drop(lock);
    let _ = fs::remove_file(lock_path);
    let _ = fs::remove_file(base.with_extension("shown"));
    result
}

pub fn worker() -> Result<()> {
    let dir = root()?.join("Cache");
    let Some(slot) = crate::paths::free_slot()? else {
        return Ok(());
    };
    loop {
        let guard = crate::paths::queue_guard()?;
        let mut jobs = Vec::new();
        for entry in fs::read_dir(&dir)?.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "job") {
                jobs.push(path);
            }
        }
        if jobs.is_empty() {
            drop(slot);
            break;
        }
        drop(guard);
        for job in jobs {
            if !job.exists() {
                continue;
            }
            if process(&job).is_err() {
                let _ = fs::remove_file(&job);
                let _ = fs::remove_file(job.with_extension("shown"));
            }
        }
    }
    // Avoid sorting the whole cache after each individual thumbnail.
    let stamp = root()?.join("last-trim");
    if !stamp
        .metadata()
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|age| age.as_secs() < 300))
        && trim(&dir).is_ok()
    {
        let _ = fs::write(stamp, []);
    }
    Ok(())
}
