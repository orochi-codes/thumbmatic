use anyhow::{Context, Result, bail, ensure};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use std::{
    fs::{self, File},
    io::{self, BufReader, Cursor, Read, Seek, Write},
    path::{Path, PathBuf},
    time::Instant,
};

mod cache;
mod design;
mod paths;
mod psd;
mod raster;

const EMBEDDED_BYTES: u64 = 32 * 1024 * 1024;

fn embedded(bytes: Vec<u8>, format: ImageFormat) -> Result<DynamicImage> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?)
}

fn fit(w: u32, h: u32, edge: u32) -> (u32, u32) {
    let longest = w.max(h).max(edge);
    let scale = |n| ((u64::from(n) * u64::from(edge) / u64::from(longest)) as u32).max(1);
    (scale(w), scale(h))
}

fn sample(i: u32, source: u32, target: u32) -> u32 {
    ((2 * u64::from(i) + 1) * u64::from(source) / (2 * u64::from(target))) as u32
}

fn placeholder() -> DynamicImage {
    DynamicImage::ImageRgba8(RgbaImage::from_fn(64, 64, |x, y| {
        if (15..49).contains(&x) && (7..57).contains(&y) && (y >= 21 || x <= 35 + y - 7) {
            if (23..41).contains(&x) && (y == 30 || y == 38 || y == 46) {
                Rgba([99, 116, 140, 255])
            } else {
                Rgba([224, 232, 244, 255])
            }
        } else {
            Rgba([43, 54, 72, 255])
        }
    }))
}

fn publish(image: &DynamicImage, edge: u32, output: &Path) -> Result<()> {
    let (w, h) = image::GenericImageView::dimensions(image);
    let (w, h) = fit(w, h, edge);
    let mut temp =
        tempfile::NamedTempFile::new_in(output.parent().context("missing output parent")?)?;
    if (w, h) == image::GenericImageView::dimensions(image) {
        image.write_to(temp.as_file_mut(), ImageFormat::Png)?;
    } else {
        image
            .resize_exact(w, h, image::imageops::FilterType::Triangle)
            .write_to(temp.as_file_mut(), ImageFormat::Png)?;
    }
    // Explorer or a scanner can briefly hold the previous draft on Windows.
    for delay in [10, 30, 90, 180, 0] {
        match temp.persist(output) {
            Ok(_) => break,
            Err(error) if delay > 0 && matches!(error.error.raw_os_error(), Some(5 | 32 | 33)) => {
                temp = error.file;
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn status(stage: &str, started: Instant) -> Result<()> {
    if WORKER.get().is_some() {
        return Ok(());
    }
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{stage} {} ms", started.elapsed().as_millis())?;
    stdout.flush()?;
    Ok(())
}

static WORKER: std::sync::OnceLock<()> = std::sync::OnceLock::new();

fn run() -> Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--explorer-worker")) {
        let _ = WORKER.set(());
        return cache::worker();
    }
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(
        args.next()
            .context("usage: rust-document-preview INPUT OUTPUT.png [MAX_EDGE=768]")?,
    );
    let output = PathBuf::from(args.next().context("missing output PNG path")?);
    let edge: u32 = args
        .next()
        .map(|value| value.to_string_lossy().parse())
        .transpose()?
        .unwrap_or(768);
    ensure!(
        args.next().is_none() && (32..=2048).contains(&edge),
        "MAX_EDGE must be between 32 and 2048"
    );
    ensure!(
        output
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("png")),
        "output must be a .png path"
    );
    let parent = fs::canonicalize(
        output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?;
    let output = parent.join(output.file_name().context("missing output filename")?);
    ensure!(
        fs::canonicalize(&input)? != output,
        "input and output must be different files"
    );
    render(input, output, edge)
}

fn render(input: PathBuf, output: PathBuf, edge: u32) -> Result<()> {
    let started = Instant::now();
    let mut source = BufReader::new(File::open(&input)?);
    ensure!(
        source.get_ref().metadata()?.is_file(),
        "input must be a regular file"
    );
    let mut magic = [0; 4];
    source.read_exact(&mut magic)?;
    source.rewind()?;
    let starter_edge = edge.min(if WORKER.get().is_some() { 80 } else { 128 });
    let ext = input
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match &magic {
        b"PK\x03\x04" if ext == "fig" => {
            let image = design::fig(source)?;
            publish(&image, starter_edge, &output)?;
            status("thumbnail", started)?;
            publish(&image, edge, &output)?;
            return status("embedded-only", started);
        }
        b"%PDF" if ext == "ai" => {
            return design::pdf(
                &std::path::absolute(&input)?,
                starter_edge,
                edge,
                &output,
                started,
            );
        }
        b"%!PS" | b"\xc5\xd0\xd3\xc6" if matches!(ext.as_str(), "eps" | "ai") => {
            return design::eps(
                &std::path::absolute(&input)?,
                source,
                starter_edge,
                edge,
                &output,
                started,
            );
        }
        b"8BPS" => {
            let header = psd::Header::read(&mut source)?;
            let thumbnail = psd::thumbnail(&mut source, &header).ok().flatten();
            if let Some(image) = &thumbnail {
                let (w, h) = fit(header.width, header.height, edge);
                if image.width() >= w && image.height() >= h {
                    publish(image, edge, &output)?;
                    return status("preview", started);
                }
                publish(image, starter_edge, &output)?;
                status("thumbnail", started)?;
            } else {
                if WORKER.get().is_none() {
                    publish(&placeholder(), starter_edge, &output)?;
                }
                status("placeholder", started)?;
                if header.width.max(header.height) > edge
                    && edge > starter_edge
                    && let Ok(image) = psd::composite(&mut source, &header, starter_edge, false)
                {
                    publish(&image, starter_edge, &output)?;
                    status("thumbnail", started)?;
                }
            }
            match psd::composite(&mut source, &header, edge, true) {
                Ok(image) => publish(&image, edge, &output)?,
                Err(error) => {
                    let Some(image) = thumbnail else {
                        return Err(error);
                    };
                    eprintln!("PSD composite unavailable: {error:#}");
                    publish(&image, edge, &output)?;
                    return status("embedded-only", started);
                }
            }
        }
        b"II*\x00" | b"MM\x00*" | b"II+\x00" | b"MM\x00+" => {
            if WORKER.get().is_none() {
                publish(&placeholder(), starter_edge, &output)?;
            }
            status("placeholder", started)?;
            let image = raster::tiff(&mut source, starter_edge)?;
            publish(&image, starter_edge, &output)?;
            if edge == starter_edge || image.width().max(image.height()) < starter_edge {
                return status("preview", started);
            }
            status("thumbnail", started)?;
            source.rewind()?;
            let image = raster::tiff(&mut source, edge)?;
            publish(&image, edge, &output)?;
        }
        b"PK\x03\x04" => {
            ensure!(
                input
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("cdr")),
                "expected a CDR archive"
            );
            raster::cdr(source, starter_edge, edge, &output, started)?;
            return Ok(());
        }
        b"RIFF" => {
            let image = raster::riff_cdr(source)?;
            publish(&image, edge, &output)?;
            return status("embedded-only", started);
        }
        _ => bail!("unsupported file signature"),
    }
    status("preview", started)
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
