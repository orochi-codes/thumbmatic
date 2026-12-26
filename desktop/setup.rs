#![windows_subsystem = "windows"]
mod shared;
use anyhow::{Context, Result, ensure};
use shared::*;
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    process::Command,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

fn pack() -> Result<()> {
    let dir = Path::new("target/release");
    let mut archive = ZipWriter::new(File::create(dir.join("payload.zip"))?);
    for name in FILES {
        let path = match name {
            "Thumbmatic.exe" => dir.join("thumbmatic-settings.exe"),
            _ if name.starts_with("Ghostscript/") => {
                Path::new("target/ghostscript").join(&name[12..])
            }
            _ => dir.join(name),
        };
        let mut input = File::open(&path).with_context(|| path.display().to_string())?;
        archive.start_file(name, SimpleFileOptions::default())?;
        io::copy(&mut input, &mut archive)?;
    }
    drop(archive.finish()?);
    let mut output = tempfile::NamedTempFile::new_in(dir)?;
    io::copy(&mut File::open(env::current_exe()?)?, &mut output)?;
    let mut payload = File::open(dir.join("payload.zip"))?;
    io::copy(&mut payload, &mut output)?;
    output.write_all(&payload.metadata()?.len().to_le_bytes())?;
    output.persist(dir.join("Thumbmatic.exe"))?;
    drop(payload);
    fs::remove_file(dir.join("payload.zip"))?;
    Ok(())
}

fn install(quiet: bool) -> Result<()> {
    use std::io::{Seek, SeekFrom};
    let root = root()?;
    fs::create_dir_all(&root)?;
    let lock = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(root.join("setup.lock"))?;
    lock.try_lock().context("An update is already running")?;
    let mut exe = File::open(env::current_exe()?)?;
    let end = exe.seek(SeekFrom::End(-8))?;
    let mut size = [0; 8];
    exe.read_exact(&mut size)?;
    let len = u64::from_le_bytes(size);
    ensure!(len < end && len < 100_000_000, "Invalid installer length");
    exe.seek(SeekFrom::Start(end - len))?;
    let mut data = vec![0; len as usize];
    exe.read_exact(&mut data)?;
    let mut zip = ZipArchive::new(io::Cursor::new(data))?;
    let stage = tempfile::Builder::new()
        .prefix("stage-")
        .tempdir_in(&root)?;
    for name in FILES {
        let mut entry = zip.by_name(name)?;
        let target = stage.path().join(name);
        fs::create_dir_all(target.parent().unwrap())?;
        let bytes = io::copy(&mut entry, &mut File::create(target)?)?;
        ensure!(bytes == entry.size() && bytes > 0, "Incomplete {name}");
    }
    drop(zip);
    let id = unsafe { windows::Win32::System::Com::CoCreateGuid()? };
    let folder = root.join(format!("build-{:032x}", id.to_u128()));
    fs::rename(stage.path(), &folder)?;
    let app = folder.join("Thumbmatic.exe");
    ensure!(
        Command::new(&app).arg("/register").status()?.success(),
        "Registration failed"
    );
    if !quiet {
        Command::new(app).spawn()?;
    }
    Ok(())
}
fn main() {
    let mode = env::args().nth(1).unwrap_or_default();
    let result = if mode == "--pack" {
        pack()
    } else {
        install(mode == "/quiet")
    };
    if let Err(e) = result {
        if mode == "--pack" {
            let _ = fs::write("target/pack-error.txt", format!("{e:#}"));
        } else {
            error(e)
        }
        std::process::exit(1);
    }
}
