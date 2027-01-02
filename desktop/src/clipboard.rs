//! Copies rendered captures to the system clipboard without extra dependencies.
use anyhow::Result;
use capture_core::Frame;

pub fn write_image(frame: &Frame, png: &[u8]) -> Result<()> {
    platform::write_image(frame, png)
}

/// Encodes RGBA pixels as a bottom-up 32bpp BI_RGB Windows DIB (BITMAPINFOHEADER + BGRA).
#[cfg_attr(not(windows), allow(dead_code))]
fn encode_dib(frame: &Frame) -> Vec<u8> {
    let pixel_bytes = frame.width as usize * frame.height as usize * 4;
    let mut out = Vec::with_capacity(40 + pixel_bytes);
    out.extend_from_slice(&40_u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(frame.width as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&(frame.height as i32).to_le_bytes()); // biHeight (bottom-up)
    out.extend_from_slice(&1_u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32_u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0_u32.to_le_bytes()); // biCompression (BI_RGB)
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&0_i32.to_le_bytes()); // biXPelsPerMeter
    out.extend_from_slice(&0_i32.to_le_bytes()); // biYPelsPerMeter
    out.extend_from_slice(&0_u32.to_le_bytes()); // biClrUsed
    out.extend_from_slice(&0_u32.to_le_bytes()); // biClrImportant
    let stride = frame.width as usize * 4;
    for y in (0..frame.height as usize).rev() {
        let row = &frame.rgba[y * stride..(y + 1) * stride];
        for px in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }
    out
}

#[cfg(windows)]
mod platform {
    use super::*;
    use anyhow::{Context, bail};
    use std::{thread, time::Duration};
    use windows::{
        Win32::{
            Foundation::{GlobalFree, HANDLE, HGLOBAL},
            System::{
                DataExchange::{
                    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
                    SetClipboardData,
                },
                Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            },
        },
        core::w,
    };

    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    fn set_bytes(format: u32, data: &[u8]) -> Result<()> {
        unsafe {
            let mem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, data.len())
                .context("Couldn’t allocate clipboard memory.")?;
            let ptr = GlobalLock(mem);
            if ptr.is_null() {
                let _ = GlobalFree(Some(mem));
                bail!("Couldn’t lock clipboard memory.");
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
            let _ = GlobalUnlock(mem);
            if SetClipboardData(format, Some(HANDLE(mem.0))).is_err() {
                let _ = GlobalFree(Some(mem));
                bail!("Couldn’t write image to clipboard.");
            }
        }
        Ok(())
    }

    pub fn write_image(frame: &Frame, png: &[u8]) -> Result<()> {
        let dib = encode_dib(frame);
        let mut opened = false;
        for _ in 0..5 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                opened = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        anyhow::ensure!(opened, "Clipboard is busy.");
        let _guard = ClipboardGuard;
        unsafe { EmptyClipboard().context("Couldn’t clear clipboard.")? };
        const CF_DIB: u32 = 8;
        set_bytes(CF_DIB, &dib)?;
        let png_format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
        if png_format != 0 {
            let _ = set_bytes(png_format, png);
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use anyhow::ensure;
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG};
    use objc2_foundation::NSData;

    pub fn write_image(_frame: &Frame, png: &[u8]) -> Result<()> {
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        let data = NSData::with_bytes(png);
        let ok = unsafe { pasteboard.setData_forType(Some(&data), NSPasteboardTypePNG) };
        ensure!(ok, "Couldn’t write image to clipboard.");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_bottom_up_bgra_dib_header_and_pixels() {
        let frame = Frame {
            width: 2,
            height: 2,
            rgba: vec![
                10, 20, 30, 255, 40, 50, 60, 255, // top row
                70, 80, 90, 255, 100, 110, 120, 255, // bottom row
            ],
        };
        let dib = encode_dib(&frame);
        assert_eq!(dib.len(), 40 + 16);
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 2);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 32);
        // Bottom row appears first in BGRA order.
        assert_eq!(&dib[40..48], &[90, 80, 70, 255, 120, 110, 100, 255]);
        assert_eq!(&dib[48..56], &[30, 20, 10, 255, 60, 50, 40, 255]);
    }
}
