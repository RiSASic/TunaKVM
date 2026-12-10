//! Lossless DIB/PNG conversion, independent of Win32 clipboard handles.
use anyhow::{bail, Context, Result};
fn u32at(b: &[u8], i: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(i..i + 4)
            .context("truncated DIB header")?
            .try_into()?,
    ))
}
pub fn dib_to_png(dib: &[u8]) -> Result<Vec<u8>> {
    let header = u32at(dib, 0)? as usize;
    if header < 40 || header > 124 {
        bail!("unsupported DIB header")
    };
    let width = u32at(dib, 4)? as i32;
    let height = u32at(dib, 8)? as i32;
    if width <= 0 || height == 0 || height == i32::MIN {
        bail!("invalid DIB dimensions")
    };
    let bits = u16::from_le_bytes(dib.get(14..16).context("truncated DIB")?.try_into()?);
    let compression = u32at(dib, 16)?;
    if ![24, 32].contains(&bits) || ![0, 3].contains(&compression) {
        bail!("only RGB/BITFIELDS 24/32-bit DIB supported")
    };
    if compression == 3 && bits == 32 {
        let mask = if header >= 52 { 40 } else { header };
        if [
            u32at(dib, mask)?,
            u32at(dib, mask + 4)?,
            u32at(dib, mask + 8)?,
        ] != [0xff0000, 0xff00, 0xff]
        {
            bail!("nonstandard DIB color masks")
        };
    }
    let w = width as usize;
    let h = height.unsigned_abs() as usize;
    let stride = (w.checked_mul(bits as usize).context("DIB width overflow")? + 31) / 32 * 4;
    let offset = header
        + if header == 40 && compression == 3 {
            12
        } else {
            0
        };
    let raw = dib
        .get(offset..offset + stride.checked_mul(h).context("DIB size overflow")?)
        .context("truncated DIB pixels")?;
    if w.checked_mul(h).context("DIB dimensions overflow")? > 8 * 1024 * 1024 {
        bail!("bitmap exceeds 32 MiB decoded limit")
    };
    let mut rgba = vec![0; w * h * 4];
    let alpha_valid = bits == 32 && raw.chunks_exact(4).any(|p| p[3] != 0);
    for y in 0..h {
        let source = if height > 0 { h - 1 - y } else { y };
        for x in 0..w {
            let from = source * stride + x * (bits as usize / 8);
            let to = (y * w + x) * 4;
            rgba[to..to + 3].copy_from_slice(&[raw[from + 2], raw[from + 1], raw[from]]);
            rgba[to + 3] = if alpha_valid { raw[from + 3] } else { 255 };
        }
    }
    let mut out = vec![];
    {
        let mut encoder = png::Encoder::new(&mut out, w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&rgba)?;
    }
    Ok(out)
}
pub fn png_to_dib(png: &[u8]) -> Result<Vec<u8>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let size = reader.output_buffer_size().context("PNG buffer overflow")?;
    if size > 32 * 1024 * 1024 {
        bail!("PNG exceeds 32 MiB decoded limit")
    };
    let mut pixels = vec![0; size];
    let info = reader.next_frame(&mut pixels)?;
    let channels = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        _ => bail!("unsupported expanded PNG format"),
    };
    let count = (info.width as usize)
        .checked_mul(info.height as usize)
        .context("PNG dimensions overflow")?;
    if count > 8 * 1024 * 1024 {
        bail!("PNG exceeds decoded limit")
    };
    let mut dib = vec![0; 124 + count * 4];
    for (i, v) in [
        (0, 124u32),
        (4, info.width),
        (8, (-(info.height as i32)) as u32),
        (16, 3),
        (20, (count * 4) as u32),
        (40, 0xff0000),
        (44, 0xff00),
        (48, 0xff),
        (52, 0xff000000),
        (56, 0x73524742),
    ] {
        dib[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    dib[12..14].copy_from_slice(&1u16.to_le_bytes());
    dib[14..16].copy_from_slice(&32u16.to_le_bytes());
    for (i, p) in pixels[..info.buffer_size()]
        .chunks_exact(channels)
        .enumerate()
    {
        let (r, g, b, a) = match channels {
            4 => (p[0], p[1], p[2], p[3]),
            3 => (p[0], p[1], p[2], 255),
            2 => (p[0], p[0], p[0], p[1]),
            _ => (p[0], p[0], p[0], 255),
        };
        dib[124 + i * 4..128 + i * 4].copy_from_slice(&[b, g, r, a]);
    }
    Ok(dib)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bitmap_roundtrip_preserves_pixels_and_alpha() {
        let mut dib = vec![0; 128];
        dib[..4].copy_from_slice(&124u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1u32.to_le_bytes());
        dib[8..12].copy_from_slice(&(-1i32).to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib[124..].copy_from_slice(&[12, 34, 56, 128]);
        let png = dib_to_png(&dib).unwrap();
        let out = png_to_dib(&png).unwrap();
        assert_eq!(&out[124..], &dib[124..]);
    }
    #[test]
    fn malformed_bitmap_does_not_allocate_unbounded() {
        assert!(dib_to_png(&[]).is_err());
        assert!(png_to_dib(b"invalid").is_err());
    }
}
