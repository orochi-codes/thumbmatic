use anyhow::{Context, Result};
use std::{env, path::PathBuf};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const FILES: [&str; 6] = [
    "Thumbmatic.exe",
    "preview_provider.dll",
    "rust-document-preview.exe",
    "Ghostscript/bin/gswin64c.exe",
    "Ghostscript/bin/gsdll64.dll",
    "Ghostscript/doc/COPYING",
];
pub fn root() -> Result<PathBuf> {
    Ok(
        PathBuf::from(env::var_os("LOCALAPPDATA").context("Missing local profile")?)
            .join("Thumbmatic"),
    )
}
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn error(e: anyhow::Error) {
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(&format!("{e:#}")).as_ptr(),
            wide("Thumbmatic").as_ptr(),
            MB_ICONERROR,
        );
    }
}
