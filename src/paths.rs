use anyhow::{Context, Result, ensure};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

pub fn root() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("local profile unavailable")?)
            .join("Thumbmatic"),
    )
}

pub fn key(path: &Path, edge: u32) -> Result<PathBuf> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};
    ensure!(path.is_absolute(), "expected an absolute file path");
    let file = fs::File::open(path)?;
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "expected a regular file");
    let mut hash = DefaultHasher::new();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // Explorer can return a different casing, slash style or hard link on refresh.
    if unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.is_ok()
        && (info.nFileIndexHigh != 0 || info.nFileIndexLow != 0)
    {
        (
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        )
            .hash(&mut hash);
    } else {
        fs::canonicalize(path)?.hash(&mut hash);
    }
    (meta.len(), meta.modified()?, meta.created().ok()).hash(&mut hash);
    let cache = root()?.join("Cache");
    if !cache.is_dir() {
        fs::create_dir_all(&cache)?;
    }
    Ok(cache.join(format!("{:016x}-{edge}", hash.finish())))
}

pub const SIZES: [u32; 3] = [256, 768, 1024];

pub fn variant(base: &Path, edge: u32) -> PathBuf {
    // Only internal keys produced above are passed here.
    let name = base.file_name().unwrap().to_str().unwrap();
    base.with_file_name(format!("{}-{edge}.png", &name[..16]))
}

pub fn cached(base: &Path, edge: u32) -> Option<PathBuf> {
    SIZES
        .into_iter()
        .filter(|&s| s >= edge)
        .map(|s| variant(base, s))
        .find(|p| p.is_file())
}

pub fn free_slot() -> Result<Option<fs::File>> {
    for slot in 0..2 {
        let file = fs::File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(root()?.join(format!("worker-{slot}.slot")))?;
        if file.try_lock().is_ok() {
            return Ok(Some(file));
        }
    }
    Ok(None)
}

// Serialize job publication with the last worker's empty-queue check.
pub fn queue_guard() -> Result<fs::File> {
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(root()?.join("queue.guard"))?;
    lock.lock()?;
    Ok(lock)
}
