use super::{EMBEDDED_BYTES, embedded, publish, status};
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageFormat};
use std::{
    fs::{self, File},
    io::{BufReader, Read, Seek, SeekFrom},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Data::Pdf::*,
    Storage::{StorageFile, Streams::*},
    core::HSTRING,
};

pub fn fig(source: impl Read + Seek) -> Result<DynamicImage> {
    let mut zip = zip::ZipArchive::new(source)?;
    let mut data = Vec::new();
    zip.by_name("thumbnail.png")
        .context("missing Figma thumbnail")?
        .take(EMBEDDED_BYTES + 1)
        .read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 <= EMBEDDED_BYTES,
        "Figma thumbnail is too large"
    );
    embedded(data, ImageFormat::Png)
}

pub fn pdf(
    path: &Path,
    starter: u32,
    edge: u32,
    destination: &Path,
    started: Instant,
) -> Result<()> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
    let document = PdfDocument::LoadFromFileAsync(&file)?.join()?;
    let page = document.GetPage(0)?;
    if starter < edge {
        let small = artboard(&page, starter)?;
        publish(&small, starter, destination)?;
        status("thumbnail", started)?;
    }
    let image = artboard(&page, edge)?;
    publish(&image, edge, destination)?;
    status("preview", started)
}

fn artboard(page: &PdfPage, edge: u32) -> Result<DynamicImage> {
    let size = page.Size()?;
    ensure!(size.Width > 0. && size.Height > 0., "empty artboard");
    let scale = edge as f32 / size.Width.max(size.Height);
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(((size.Width * scale) as u32).max(1))?;
    options.SetDestinationHeight(((size.Height * scale) as u32).max(1))?;
    let output = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&output, &options)?
        .join()?;
    let len = output.Size()?;
    ensure!(len <= EMBEDDED_BYTES, "artboard exceeds buffer budget");
    let reader = DataReader::CreateDataReader(&output.GetInputStreamAt(0)?)?;
    reader.LoadAsync(len as u32)?.join()?;
    let mut data = vec![0; len as usize];
    reader.ReadBytes(&mut data)?;
    embedded(data, ImageFormat::Png)
}

fn ghostscript() -> Result<PathBuf> {
    let local = std::env::current_exe()?
        .parent()
        .context("missing worker directory")?
        .join("Ghostscript/bin/gswin64c.exe");
    if local.is_file() {
        return Ok(local);
    }
    let root = PathBuf::from(std::env::var_os("ProgramFiles").context("missing Program Files")?)
        .join("gs");
    fs::read_dir(root)?
        .flatten()
        .map(|e| e.path().join("bin/gswin64c.exe"))
        .filter(|p| p.is_file())
        .max()
        .context("Ghostscript unavailable")
}

fn postscript(path: &Path, edge: u32) -> Result<DynamicImage> {
    let exe = ghostscript()?;
    let temp = tempfile::tempdir()?;
    let output = temp.path().join("page.png");
    // EPS bounding boxes are in PostScript points. Bound the device resolution
    // before rasterization so large print layouts fit the preview budget.
    let mut prefix = Vec::new();
    File::open(path)?.take(64 * 1024).read_to_end(&mut prefix)?;
    let points = String::from_utf8_lossy(&prefix)
        .lines()
        .find_map(|line| {
            let mut values = line
                .strip_prefix("%%BoundingBox:")?
                .split_whitespace()
                .map(|v| v.parse::<f64>().ok());
            let (left, bottom, right, top) = (
                values.next()??,
                values.next()??,
                values.next()??,
                values.next()??,
            );
            let length = (right - left).max(top - bottom);
            (length.is_finite() && length > 0.).then_some(length)
        })
        .unwrap_or(612.);
    let dpi = (72. * f64::from(edge) / points).clamp(0.1, 1200.);
    let mut child = Command::new(exe)
        .current_dir(temp.path())
        .args([
            "-dSAFER",
            "-dBATCH",
            "-dNOPAUSE",
            "-dQUIET",
            "-dFirstPage=1",
            "-dLastPage=1",
            "-sDEVICE=png16m",
            "-dEPSCrop",
            "-dGraphicsAlphaBits=4",
            "-dTextAlphaBits=4",
        ])
        .arg(format!("-r{dpi:.4}"))
        .args(["-sOutputFile=page.png", "-f"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "PostScript rendering failed");
            break;
        }
        if start.elapsed() > Duration::from_secs(12)
            || output.metadata().is_ok_and(|m| m.len() > EMBEDDED_BYTES)
        {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("PostScript render exceeded budget")
        }
        thread::sleep(Duration::from_millis(12));
    }
    ensure!(
        output.metadata()?.len() <= EMBEDDED_BYTES,
        "EPS image too large"
    );
    embedded(fs::read(output)?, ImageFormat::Png)
}

// Illustrator stores a small JPEG inside XMP, including in EPS files whose
// indexed TIFF + alpha preview cannot be decoded by the TIFF library.
fn xmp_thumbnail(source: &mut BufReader<File>) -> Option<DynamicImage> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut bytes = Vec::new();
    source.rewind().ok()?;
    source.take(1024 * 1024).read_to_end(&mut bytes).ok()?;
    let tag = b"<xmpGImg:image>";
    let start = bytes.windows(tag.len()).position(|x| x == tag)? + tag.len();
    let end = bytes[start..].iter().position(|&b| b == b'<')? + start;
    let text = std::str::from_utf8(&bytes[start..end]).ok()?;
    let clean = text
        .replace("&#xA;", "")
        .replace("&#xD;", "")
        .replace("&#10;", "")
        .replace(char::is_whitespace, "");
    let image = STANDARD.decode(clean).ok()?;
    embedded(image, ImageFormat::Jpeg).ok()
}

pub fn eps(
    path: &Path,
    mut source: BufReader<File>,
    starter: u32,
    edge: u32,
    output: &Path,
    start: Instant,
) -> Result<()> {
    let mut header = [0; 28];
    source.read_exact(&mut header)?;
    let mut saved = xmp_thumbnail(&mut source);
    if saved.is_none() && header.starts_with(&[0xc5, 0xd0, 0xd3, 0xc6]) {
        let offset = u32::from_le_bytes(header[20..24].try_into()?);
        let len = u32::from_le_bytes(header[24..28].try_into()?);
        if offset > 0 && (1..=EMBEDDED_BYTES).contains(&u64::from(len)) {
            source.seek(SeekFrom::Start(offset.into()))?;
            let mut bytes = Vec::new();
            source.take(len.into()).read_to_end(&mut bytes)?;
            saved = crate::raster::tiff(std::io::Cursor::new(bytes), edge).ok();
        }
    }
    if saved.is_none() && starter < edge {
        saved = postscript(path, starter).ok();
    }
    if let Some(image) = &saved {
        publish(image, starter, output)?;
        status("thumbnail", start)?;
    }
    match postscript(path, edge) {
        Ok(image) => {
            publish(&image, edge, output)?;
            status("preview", start)
        }
        Err(error) => {
            let Some(image) = saved else {
                return Err(error);
            };
            publish(&image, edge, output)?;
            status("embedded-only", start)
        }
    }
}
