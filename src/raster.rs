use super::{EMBEDDED_BYTES, embedded, fit, publish, sample, status};
use anyhow::{Context, Result, bail, ensure};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use std::{
    io::{Read, Seek},
    path::Path,
    time::Instant,
};
use tiff::{
    ColorType,
    decoder::{Decoder, DecodingResult},
    tags::Tag,
};

pub fn tiff(source: impl Read + Seek, edge: u32) -> Result<DynamicImage> {
    let mut decoder = Decoder::new(source)?;
    let (w, h) = decoder.dimensions()?;
    ensure!(w > 0 && h > 0, "empty TIFF image");
    let planar = decoder
        .find_tag_unsigned::<u16>(Tag::PlanarConfiguration)?
        .unwrap_or(1);
    ensure!(planar == 1, "separate-plane TIFF is unsupported");
    let orientation = decoder
        .find_tag_unsigned::<u16>(Tag::Orientation)?
        .unwrap_or(1);
    let color = decoder.colortype()?;
    let samples = match color {
        ColorType::Gray(1 | 2 | 4 | 8 | 16) => 1,
        ColorType::GrayA(8 | 16) => 2,
        ColorType::RGB(8 | 16) | ColorType::YCbCr(8) => 3,
        ColorType::RGBA(8 | 16) | ColorType::CMYK(8 | 16) => 4,
        _ => bail!("unsupported TIFF color type {color:?}"),
    };
    let (tw, th) = decoder.chunk_dimensions();
    ensure!(tw > 0 && th > 0, "invalid TIFF chunk size");
    let columns = w.div_ceil(tw);
    let (ow, oh) = fit(w, h, edge * 2);
    let xs: Vec<_> = (0..ow).map(|x| sample(x, w, ow)).collect();
    let ys: Vec<_> = (0..oh).map(|y| sample(y, h, oh)).collect();
    let mut pixels = RgbaImage::new(ow, oh);

    let mut y = 0;
    while y < ys.len() {
        let tile_y = ys[y] / th;
        let end_y = y + ys[y..].partition_point(|v| v / th == tile_y);
        let mut x = 0;
        while x < xs.len() {
            let tile_x = xs[x] / tw;
            let end_x = x + xs[x..].partition_point(|v| v / tw == tile_x);
            let index = tile_y
                .checked_mul(columns)
                .and_then(|v| v.checked_add(tile_x))
                .context("TIFF chunk index overflow")?;
            let raw = decoder.read_chunk(index)?;
            let (width, height) = decoder.chunk_data_dimensions(index);
            let packed = match color {
                ColorType::Gray(bits @ (1 | 2 | 4)) => Some(usize::from(bits)),
                _ => None,
            };
            let stride = if let Some(bits) = packed {
                (width as usize * bits).div_ceil(8)
            } else {
                width as usize * samples
            };
            let len = match &raw {
                DecodingResult::U8(data) => data.len(),
                DecodingResult::U16(data) => data.len(),
                _ => bail!("unsupported TIFF sample representation"),
            };
            ensure!(
                stride.checked_mul(height as usize) == Some(len),
                "unexpected TIFF chunk layout"
            );
            for (dy, &sy) in ys[y..end_y].iter().enumerate() {
                for (dx, &sx) in xs[x..end_x].iter().enumerate() {
                    let column = (sx % tw) as usize;
                    let row = (sy % th) as usize * stride;
                    let offset = row + column * samples;
                    let value = |i: usize| match &raw {
                        DecodingResult::U8(data) => {
                            if let Some(bits) = packed {
                                let bit = column * bits;
                                let mask = (1 << bits) - 1;
                                let gray = (data[row + bit / 8] >> (8 - bits - bit % 8)) & mask;
                                (u16::from(gray) * 255 / u16::from(mask)) as u8
                            } else {
                                data[offset + i]
                            }
                        }
                        DecodingResult::U16(data) => (data[offset + i] >> 8) as u8,
                        _ => unreachable!(),
                    };
                    let rgba = match color {
                        ColorType::Gray(_) => [value(0), value(0), value(0), 255],
                        ColorType::GrayA(_) => [value(0), value(0), value(0), value(1)],
                        ColorType::RGB(_) => [value(0), value(1), value(2), 255],
                        ColorType::RGBA(_) => [value(0), value(1), value(2), value(3)],
                        ColorType::YCbCr(_) => {
                            let y = f32::from(value(0));
                            let cb = f32::from(value(1)) - 128.0;
                            let cr = f32::from(value(2)) - 128.0;
                            let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
                            [
                                byte(y + 1.402 * cr),
                                byte(y - 0.344136 * cb - 0.714136 * cr),
                                byte(y + 1.772 * cb),
                                255,
                            ]
                        }
                        ColorType::CMYK(_) => {
                            let ink = |i| {
                                ((255 - u16::from(value(i))) * (255 - u16::from(value(3))) / 255)
                                    as u8
                            };
                            [ink(0), ink(1), ink(2), 255]
                        }
                        _ => unreachable!(),
                    };
                    pixels.put_pixel((x + dx) as u32, (y + dy) as u32, Rgba(rgba));
                }
            }
            x = end_x;
        }
        y = end_y;
    }
    let image = DynamicImage::ImageRgba8(pixels);
    Ok(match orientation {
        2 => image.fliph(),
        3 => image.rotate180(),
        4 => image.flipv(),
        5 => image.rotate90().fliph(),
        6 => image.rotate90(),
        7 => image.rotate90().flipv(),
        8 => image.rotate270(),
        _ => image,
    })
}

pub fn cdr(
    source: impl Read + Seek,
    starter: u32,
    edge: u32,
    output: &Path,
    started: Instant,
) -> Result<()> {
    let mut archive = zip::ZipArchive::new(source)?;
    let mut matches = Vec::new();
    for path in archive.file_names().flatten() {
        let name = path.to_ascii_lowercase();
        let Some(base) = name
            .strip_prefix("previews/")
            .or_else(|| name.strip_prefix("metadata/thumbnails/"))
        else {
            continue;
        };
        let Some((stem, extension)) = base.rsplit_once('.') else {
            continue;
        };
        let priority = match stem {
            "thumbnail" | "thumb" => 0,
            "preview" | "page1" | "page01" | "page001" => 1,
            _ => continue,
        };
        let format = match extension {
            "png" => ImageFormat::Png,
            "jpg" | "jpeg" => ImageFormat::Jpeg,
            "bmp" => ImageFormat::Bmp,
            _ => continue,
        };
        matches.push((priority, path.into_owned(), format));
    }
    matches.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let mut best = None;
    for (_, path, format) in matches {
        let mut entry = archive.by_name(&path)?.take(EMBEDDED_BYTES + 1);
        let mut data = Vec::new();
        if entry.read_to_end(&mut data).is_err() || data.len() as u64 > EMBEDDED_BYTES {
            continue;
        }
        let Ok(image) = embedded(data, format) else {
            continue;
        };
        let score = image.width().max(image.height());
        if best.is_none() && score < edge {
            publish(&image, starter, output)?;
            status("thumbnail", started)?;
        }
        if best.as_ref().is_none_or(|(current, _)| score > *current) {
            best = Some((score, image));
        }
        if score >= edge {
            break;
        }
    }
    let (score, image) = best
        .context("CDR has no supported saved preview; enable previews when saving in CorelDRAW")?;
    publish(&image, edge, output)?;
    status(
        if score < edge {
            "embedded-only"
        } else {
            "preview"
        },
        started,
    )
}
pub fn riff_cdr(mut source: impl Read + Seek) -> Result<DynamicImage> {
    use std::io::SeekFrom;

    fn number(source: &mut impl Read) -> Result<u32> {
        let mut bytes = [0; 4];
        source.read_exact(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }

    source.seek(SeekFrom::Start(4))?;
    let end = 8 + u64::from(number(&mut source)?);
    let mut kind = [0; 4];
    source.read_exact(&mut kind)?;
    ensure!(
        &kind[..3] == b"CDR",
        "RIFF input is not a CorelDRAW document"
    );
    ensure!(
        end <= source.seek(SeekFrom::End(0))?,
        "truncated CorelDRAW RIFF"
    );
    let mut offset = 12;
    while offset + 8 <= end {
        source.seek(SeekFrom::Start(offset))?;
        source.read_exact(&mut kind)?;
        let size = u64::from(number(&mut source)?);
        offset += 8 + ((size + 1) & !1);
        ensure!(offset <= end, "invalid CorelDRAW chunk length");
        if &kind != b"DISP" || !(44..=EMBEDDED_BYTES).contains(&size) {
            continue;
        }
        ensure!(
            number(&mut source)? == 8,
            "unsupported CorelDRAW DISP preview format"
        );
        let mut dib = vec![0; size as usize - 4];
        source.read_exact(&mut dib)?;
        let read_u32 = |i| u32::from_le_bytes(dib[i..i + 4].try_into().unwrap());
        let bpp = u16::from_le_bytes([dib[14], dib[15]]);
        let compression = read_u32(16);
        ensure!(
            read_u32(0) == 40
                && matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32)
                && (compression == 0 || (compression == 3 && matches!(bpp, 16 | 32))),
            "unsupported CorelDRAW preview bitmap"
        );
        let colors = match (read_u32(32), bpp) {
            (0, 1 | 4 | 8) => 1 << bpp,
            (count, _) => count,
        };
        let masks = if compression == 3 { 12 } else { 0 };
        let pixel_offset = 54 + masks + u64::from(colors) * 4;
        ensure!(
            pixel_offset < dib.len() as u64 + 14,
            "truncated CorelDRAW preview bitmap"
        );
        let mut bmp = Vec::with_capacity(dib.len() + 14);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&((dib.len() + 14) as u32).to_le_bytes());
        bmp.extend_from_slice(&[0; 4]);
        bmp.extend_from_slice(&(pixel_offset as u32).to_le_bytes());
        bmp.extend_from_slice(&dib);
        return embedded(bmp, ImageFormat::Bmp);
    }
    bail!("legacy CDR has no supported saved DISP preview")
}
