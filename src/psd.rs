use super::{EMBEDDED_BYTES, embedded, fit, sample};
use anyhow::{Result, bail, ensure};
use flate2::read::ZlibDecoder;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use std::io::{Read, Seek, SeekFrom};

pub struct Header {
    version: u16,
    channels: u16,
    pub width: u32,
    pub height: u32,
    depth: u16,
    mode: u16,
    palette: Option<[[u8; 3]; 256]>,
    start: u64,
    end: u64,
}

fn word(r: &mut impl Read) -> Result<u16> {
    let mut bytes = [0; 2];
    r.read_exact(&mut bytes)?;
    Ok(u16::from_be_bytes(bytes))
}

fn dword(r: &mut impl Read) -> Result<u32> {
    let mut bytes = [0; 4];
    r.read_exact(&mut bytes)?;
    Ok(u32::from_be_bytes(bytes))
}

impl Header {
    pub fn read(r: &mut (impl Read + Seek)) -> Result<Self> {
        r.seek(SeekFrom::Start(4))?;
        let version = word(r)?;
        ensure!(
            matches!(version, 1 | 2),
            "unsupported Photoshop version {version}"
        );
        r.seek_relative(6)?;
        let channels = word(r)?;
        let height = dword(r)?;
        let width = dword(r)?;
        let depth = word(r)?;
        let mode = word(r)?;
        ensure!(
            (1..=56).contains(&channels)
                && (1..=300_000).contains(&width)
                && (1..=300_000).contains(&height),
            "invalid Photoshop dimensions or channel count"
        );
        let color_bytes = dword(r)?;
        let palette = if mode == 2 && color_bytes == 768 {
            let mut data = [0; 768];
            r.read_exact(&mut data)?;
            Some(std::array::from_fn(|i| {
                [data[i], data[256 + i], data[512 + i]]
            }))
        } else {
            r.seek_relative(i64::from(color_bytes))?;
            None
        };
        let resources = dword(r)?;
        let start = r.stream_position()?;
        let end = start + u64::from(resources);
        ensure!(
            end <= r.seek(SeekFrom::End(0))?,
            "truncated Photoshop resources"
        );
        Ok(Self {
            version,
            channels,
            width,
            height,
            depth,
            mode,
            palette,
            start,
            end,
        })
    }
}

pub fn thumbnail(r: &mut (impl Read + Seek), h: &Header) -> Result<Option<DynamicImage>> {
    let mut offset = h.start;
    let mut legacy = None;
    while h.end - offset >= 12 {
        r.seek(SeekFrom::Start(offset))?;
        let mut signature = [0; 4];
        r.read_exact(&mut signature)?;
        ensure!(
            &signature == b"8BIM",
            "unknown Photoshop resource signature"
        );
        let id = word(r)?;
        let mut len = [0];
        r.read_exact(&mut len)?;
        let name_bytes = (u64::from(len[0]) + 2) & !1;
        ensure!(
            offset + 10 + name_bytes <= h.end,
            "invalid Photoshop resource name"
        );
        r.seek(SeekFrom::Start(offset + 6 + name_bytes))?;
        let size = u64::from(dword(r)?);
        offset = r.stream_position()? + ((size + 1) & !1);
        ensure!(offset <= h.end, "invalid Photoshop resource length");
        if matches!(id, 1033 | 1036) && (29..=EMBEDDED_BYTES).contains(&size) && dword(r)? == 1 {
            r.seek_relative(16)?;
            let jpeg_len = u64::from(dword(r)?);
            if jpeg_len == 0 || jpeg_len > size - 28 {
                continue;
            }
            r.seek_relative(4)?;
            let mut bytes = vec![0; jpeg_len as usize];
            r.read_exact(&mut bytes)?;
            if let Ok(image) = embedded(bytes, ImageFormat::Jpeg) {
                if id == 1036 {
                    return Ok(Some(image));
                }
                let mut pixels = image.into_rgb8();
                for pixel in pixels.pixels_mut() {
                    pixel.0.swap(0, 2);
                }
                legacy = Some(DynamicImage::ImageRgb8(pixels));
            }
        }
    }
    Ok(legacy)
}

fn packbits(mut input: &[u8], mut output: &mut [u8]) -> Result<()> {
    while let Some((&byte, rest)) = input.split_first() {
        input = rest;
        match byte as i8 {
            -128 => (),
            n if n < 0 => {
                let count = (1 - i16::from(n)) as usize;
                ensure!(
                    !input.is_empty() && output.len() >= count,
                    "invalid PackBits run"
                );
                output[..count].fill(input[0]);
                input = &input[1..];
                output = &mut output[count..];
            }
            n => {
                let count = n as usize + 1;
                ensure!(
                    input.len() >= count && output.len() >= count,
                    "invalid PackBits literal"
                );
                output[..count].copy_from_slice(&input[..count]);
                input = &input[count..];
                output = &mut output[count..];
            }
        }
    }
    ensure!(output.is_empty(), "short PackBits row");
    Ok(())
}

pub fn composite(
    r: &mut (impl Read + Seek),
    h: &Header,
    edge: u32,
    allow_zip: bool,
) -> Result<DynamicImage> {
    let planes = match h.mode {
        0 if h.depth == 1 => 1,
        1 if matches!(h.depth, 8 | 16) => 1,
        2 if h.depth == 8 && h.palette.is_some() => 1,
        3 if matches!(h.depth, 8 | 16) => 3,
        _ => bail!("PSD composite supports bitmap, indexed, grayscale and RGB modes"),
    };
    ensure!(
        usize::from(h.channels) >= planes,
        "unsupported Photoshop composite channels or depth"
    );
    r.seek(SeekFrom::Start(h.end))?;
    let layer_bytes = if h.version == 1 {
        u64::from(dword(r)?)
    } else {
        let mut bytes = [0; 8];
        r.read_exact(&mut bytes)?;
        u64::from_be_bytes(bytes)
    };
    let layer_start = r.stream_position()?;
    let file_end = r.seek(SeekFrom::End(0))?;
    ensure!(
        layer_bytes <= file_end - layer_start,
        "invalid Photoshop layer length"
    );
    r.seek(SeekFrom::Start(layer_start + layer_bytes))?;
    let compression = word(r)?;
    let start = r.stream_position()?;
    let bytes_per_sample = usize::from(h.depth / 8).max(1);
    let stride = if h.depth == 1 {
        h.width.div_ceil(8) as usize
    } else {
        h.width as usize * bytes_per_sample
    };
    let (w, height) = fit(h.width, h.height, edge * 2);
    let xs: Vec<_> = (0..w)
        .map(|x| sample(x, h.width, w) as usize * bytes_per_sample)
        .collect();
    let mut image = RgbaImage::from_pixel(w, height, Rgba([0, 0, 0, 255]));
    let mut row = vec![0; stride];
    let mut assign = |channel: usize, y: u32, row: &[u8]| {
        for (x, &offset) in xs.iter().enumerate() {
            let pixel = &mut image.get_pixel_mut(x as u32, y).0;
            if h.depth == 1 {
                let bit = (row[offset / 8] >> (7 - offset % 8)) & 1;
                pixel[..3].fill(if bit == 0 { 255 } else { 0 });
            } else if let Some(palette) = &h.palette {
                pixel[..3].copy_from_slice(&palette[row[offset] as usize]);
            } else if planes == 1 {
                pixel[..3].fill(row[offset]);
            } else {
                pixel[channel] = row[offset];
            }
        }
    };

    match compression {
        0 | 1 => {
            let mut offsets = Vec::new();
            if compression == 1 {
                let size_width = if h.version == 1 { 2 } else { 4 };
                let rows = u64::from(h.channels) * u64::from(h.height);
                let mut position = start + rows * size_width;
                ensure!(position <= file_end, "truncated PackBits row table");
                let max_row = stride as u64 * 2 + 4096;
                for _ in 0..(u64::from(h.height) * planes as u64) {
                    let size = if size_width == 2 {
                        u64::from(word(r)?)
                    } else {
                        u64::from(dword(r)?)
                    };
                    ensure!(
                        size <= max_row && size <= file_end - position,
                        "invalid compressed row size"
                    );
                    offsets.push((position, size as usize));
                    position += size;
                }
            }
            let mut compressed = Vec::new();
            for channel in 0..planes {
                for y in 0..height {
                    let index = channel * h.height as usize + sample(y, h.height, height) as usize;
                    if compression == 0 {
                        r.seek(SeekFrom::Start(start + index as u64 * stride as u64))?;
                        r.read_exact(&mut row)?;
                    } else {
                        let (position, len) = offsets[index];
                        r.seek(SeekFrom::Start(position))?;
                        compressed.resize(len, 0);
                        r.read_exact(&mut compressed)?;
                        packbits(&compressed, &mut row)?;
                    }
                    assign(channel, y, &row);
                }
            }
        }
        2 | 3 => {
            ensure!(allow_zip, "ZIP composite needs sequential decoding");
            ensure!(
                compression == 2 || h.depth == 8,
                "unsupported 16-bit ZIP prediction"
            );
            ensure!(
                stride as u64 * u64::from(h.height) * planes as u64 <= 2 * 1024 * 1024 * 1024,
                "PSD ZIP composite exceeds the 2 GiB decode budget"
            );
            let mut zip = ZlibDecoder::new(r);
            for channel in 0..planes {
                let mut y = 0;
                for source_y in 0..h.height {
                    zip.read_exact(&mut row)?;
                    if y < height && sample(y, h.height, height) == source_y {
                        if compression == 3 {
                            for i in 1..stride {
                                row[i] = row[i].wrapping_add(row[i - 1]);
                            }
                        }
                        assign(channel, y, &row);
                        y += 1;
                    }
                }
            }
        }
        _ => bail!("unknown Photoshop composite compression {compression}"),
    }
    Ok(DynamicImage::ImageRgba8(image))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn reads_jpeg_length_from_thumbnail_header() -> Result<()> {
        let mut jpeg = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image::RgbImage::from_pixel(9, 7, image::Rgb([10, 70, 130])))
            .write_to(&mut jpeg, ImageFormat::Jpeg)?;
        let jpeg = jpeg.into_inner();
        let mut resource = b"8BIM".to_vec();
        resource.extend_from_slice(&1036_u16.to_be_bytes());
        resource.extend_from_slice(&[0, 0]);
        resource.extend_from_slice(&(28 + jpeg.len() as u32).to_be_bytes());
        for value in [1_u32, 9, 7, 28, 196, jpeg.len() as u32] {
            resource.extend_from_slice(&value.to_be_bytes());
        }
        resource.extend_from_slice(&[0, 24, 0, 1]);
        resource.extend_from_slice(&jpeg);
        if jpeg.len() % 2 != 0 {
            resource.push(0);
        }
        let header = Header {
            version: 1,
            channels: 3,
            width: 900,
            height: 700,
            depth: 8,
            mode: 3,
            palette: None,
            start: 0,
            end: resource.len() as u64,
        };
        let image = thumbnail(&mut Cursor::new(resource), &header)?.expect("saved JPEG");
        assert_eq!((image.width(), image.height()), (9, 7));
        Ok(())
    }
}
