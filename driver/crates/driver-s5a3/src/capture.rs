use driver_dnf::{DriverError, DriverResult};
use std::path::{Path, PathBuf};

pub(crate) fn validate_capture_name(raw: Option<&str>) -> DriverResult<String> {
    let name = raw.unwrap_or("frame");
    if name.is_empty()
        || name.len() > 48
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(DriverError::new(
            "invalid_params",
            "Capture name must be 1..=48 ASCII letters, digits, '_' or '-'",
        ));
    }
    Ok(name.to_owned())
}

#[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
pub(crate) fn resolve_artifact_dir(dir: &Path) -> DriverResult<PathBuf> {
    let meta = std::fs::symlink_metadata(dir)
        .map_err(|_| DriverError::new("unsupported", "Artifact directory is unavailable"))?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(DriverError::new(
            "unsupported",
            "Artifact directory must be a real directory",
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(DriverError::new(
                "unsupported",
                "Artifact directory must not be a reparse point",
            ));
        }
    }
    Ok(dir.to_path_buf())
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn push_chunk(out: &mut Vec<u8>, kind: [u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    let crc_start = out.len();
    out.extend_from_slice(&kind);
    out.extend_from_slice(payload);
    let checksum = crc32(&out[crc_start..]);
    out.extend_from_slice(&checksum.to_be_bytes());
}

/// Minimal standards-compliant PNG encoder (24-bit RGB, stored zlib blocks) with zero external deps.
pub(crate) fn encode_bgra_png(width: u32, height: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    let row_pixels = usize::try_from(width).ok()?;
    let rows = usize::try_from(height).ok()?;
    if row_pixels == 0 || rows == 0 || bgra.len() != row_pixels.checked_mul(rows)?.checked_mul(4)? {
        return None;
    }
    let raw_row_len = 1 + row_pixels * 3;
    let mut scanlines = Vec::with_capacity(raw_row_len * rows);
    for y in 0..rows {
        scanlines.push(0); // filter type 0 (None)
        let row = &bgra[y * row_pixels * 4..(y + 1) * row_pixels * 4];
        for px in row.chunks_exact(4) {
            scanlines.push(px[2]); // R
            scanlines.push(px[1]); // G
            scanlines.push(px[0]); // B
        }
    }
    let mut zlib = Vec::with_capacity(scanlines.len() + (scanlines.len() / 65535 + 1) * 5 + 6);
    zlib.push(0x78);
    zlib.push(0x01);
    let mut remaining = scanlines.as_slice();
    while !remaining.is_empty() {
        let take = remaining.len().min(65535);
        let (chunk, rest) = remaining.split_at(take);
        let final_flag = u8::from(rest.is_empty());
        zlib.push(final_flag);
        let len = take as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
        remaining = rest;
    }
    zlib.extend_from_slice(&adler32(&scanlines).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = [0u8; 13];
    ihdr[..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 2; // RGB
    push_chunk(&mut png, *b"IHDR", &ihdr);
    push_chunk(&mut png, *b"IDAT", &zlib);
    push_chunk(&mut png, *b"IEND", &[]);
    Some(png)
}

#[cfg(all(windows, target_arch = "x86"))]
pub(crate) fn capture_window_png(
    hwnd: windows_sys::Win32::Foundation::HWND,
    name: Option<&str>,
) -> DriverResult<serde_json::Value> {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::{
        fs, ptr,
        sync::atomic::{AtomicU64, Ordering},
    };
    use windows_sys::Win32::{
        Foundation::RECT,
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
            SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        },
        Storage::Xps::PrintWindow,
        UI::WindowsAndMessaging::GetWindowRect,
    };
    const PW_RENDERFULLCONTENT: u32 = 2;
    static SEQ: AtomicU64 = AtomicU64::new(1);

    let safe = validate_capture_name(name)?;
    let raw_dir = std::env::var_os("DNF_AUTOTEST_ARTIFACT_DIR").ok_or_else(|| {
        DriverError::new("unsupported", "DNF_AUTOTEST_ARTIFACT_DIR is not configured")
    })?;
    let artifact_dir = resolve_artifact_dir(Path::new(&raw_dir))?;

    let (width, height, pixels, source, fallback_reason) = match super::backbuffer::capture() {
        Ok((w, h, px)) => (w, h, px, "d3d9_backbuffer", None),
        Err(reason) => {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            return Err(DriverError::new(
                "window_unavailable",
                "Could not query game window bounds",
            ));
        }
        let width = (rect.right - rect.left).clamp(0, 4096) as u32;
        let height = (rect.bottom - rect.top).clamp(0, 4096) as u32;
        if width == 0 || height == 0 {
            return Err(DriverError::new(
                "window_unavailable",
                "Game window has zero dimensions",
            ));
        }

        let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
        let captured = unsafe {
            let screen_dc = GetDC(ptr::null_mut());
            if screen_dc.is_null() {
                return Err(DriverError::new("capture_failed", "GetDC failed"));
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width as i32;
            info.bmiHeader.biHeight = -(height as i32); // top-down DIB
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits: *mut std::ffi::c_void = ptr::null_mut();
            let bitmap = if !mem_dc.is_null() {
                CreateDIBSection(mem_dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0)
            } else {
                ptr::null_mut()
            };
            let mut ok = false;
            if !bitmap.is_null() && !bits.is_null() {
                let old = SelectObject(mem_dc, bitmap);
                ok = PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT) != 0
                    || PrintWindow(hwnd, mem_dc, 0) != 0;
                if ok {
                    ptr::copy_nonoverlapping(bits.cast::<u8>(), pixels.as_mut_ptr(), pixels.len());
                }
                SelectObject(mem_dc, old);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            if !mem_dc.is_null() {
                DeleteDC(mem_dc);
            }
            ReleaseDC(ptr::null_mut(), screen_dc);
            ok
        };
        if !captured {
            return Err(DriverError::new(
                "capture_failed",
                "PrintWindow could not capture the offscreen window",
            ));
        }
        (width, height, pixels, "print_window_fallback", Some(reason))
        }
    };
    let ratio = non_black_ratio(&pixels);
    let png = encode_bgra_png(width, height, &pixels)
        .ok_or_else(|| DriverError::new("capture_failed", "PNG encoding failed"))?;
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let filename = format!("{safe}-{}-{seq}.png", std::process::id());
    let dest = artifact_dir.join(&filename);
    fs::write(&dest, &png)
        .map_err(|_| DriverError::new("capture_failed", "Could not write capture artifact"))?;
    let digest = format!("{:x}", Sha256::digest(&png));
    let mut out = json!({
        "file": filename,
        "format": "png",
        "width": width,
        "height": height,
        "bytes": png.len(),
        "sha256": digest,
        "captureSource":source,
        "nonBlackRatio":ratio,
        "blankFrame":ratio<0.01,
    });
    if let Some(reason) = fallback_reason {
        out["fallbackReason"] = json!(reason);
    }
    Ok(out)
}

fn non_black_ratio(pixels: &[u8]) -> f64 {
    let total = pixels.len() / 4;
    if total == 0 {
        return 0.0;
    }
    pixels
        .chunks_exact(4)
        .filter(|p| p[..3].iter().any(|&c| c > 8))
        .count() as f64
        / total as f64
}

#[cfg(test)]
mod tests {
    #[test]
    fn threshold_ignores_alpha() {
        assert_eq!(super::non_black_ratio(&[8, 8, 8, 255, 9, 0, 0, 0]), 0.5);
        assert_eq!(super::non_black_ratio(&[0; 16]), 0.0);
    }
    use super::*;

    #[test]
    fn capture_name_blocks_traversal_and_special_characters() {
        assert_eq!(validate_capture_name(None).unwrap(), "frame");
        assert_eq!(
            validate_capture_name(Some("town_shot-01")).unwrap(),
            "town_shot-01"
        );
        for bad in [
            "",
            "..",
            "../x",
            "a/b",
            "a\\b",
            "a:b",
            "a.png",
            "a b",
            &"x".repeat(49),
        ] {
            assert!(
                validate_capture_name(Some(bad)).is_err(),
                "expected reject: {bad}"
            );
        }
    }

    #[test]
    fn png_encoder_produces_valid_signature_and_dimensions() {
        let bgra = [0x10u8, 0x20, 0x30, 0xFF, 0x40, 0x50, 0x60, 0xFF];
        let png = encode_bgra_png(2, 1, &bgra).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 2);
        assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 1);
        assert!(png.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]));
    }
}
