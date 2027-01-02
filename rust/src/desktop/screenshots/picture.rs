//! Only the app's own window. Windows takes the handle of one window and lets the compositor draw
//! its content into memory, so nothing in front of it or around it can get into the picture.
use anyhow::{Context as _, Result, bail, ensure};
use image::RgbaImage;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{
        Dwm::DwmFlush,
        Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, HBITMAP, HDC, HGDIOBJ, SelectObject,
        },
    },
    Storage::Xps::{PW_CLIENTONLY, PrintWindow},
    UI::WindowsAndMessaging::{GetClientRect, PW_RENDERFULLCONTENT},
};

pub(super) fn take(window: &gpui::Window) -> Result<RgbaImage> {
    match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => client_area(handle.hwnd.get() as HWND),
        _ => bail!("This window has no Windows handle"),
    }
}

/// The window without its frame, in the pixels of its display.
fn client_area(hwnd: HWND) -> Result<RgbaImage> {
    let mut area = RECT::default();
    // SAFETY: Windows checks the handle and writes a single rectangle.
    if unsafe { GetClientRect(hwnd, &mut area) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let (width, height) = (area.right as u32, area.bottom as u32);
    super::check_size(width, height)?;
    let canvas = Canvas::new(width, height)?;
    // SAFETY: the memory bitmap has the size of the client area and outlives both calls.
    let printed = unsafe {
        // GPUI has presented the frame without the export dialog. Wait until Windows shows it.
        DwmFlush();
        // GPUI draws through DirectComposition, which needs PW_RENDERFULLCONTENT.
        PrintWindow(hwnd, canvas.dc, PW_CLIENTONLY | PW_RENDERFULLCONTENT)
    };
    ensure!(printed != 0, "Windows did not draw this window");
    let pixels = canvas.pixels();
    ensure!(
        pixels.iter().any(|&byte| byte != 0),
        "Windows returned an empty picture of this window"
    );
    RgbaImage::from_raw_bgra(width, height, pixels).context("Invalid screenshot buffer")
}

/// A top-down 32-bit bitmap in memory with a device context to draw into it.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *const u8,
    length: usize,
}

impl Canvas {
    fn new(width: u32, height: u32) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: a null source selects a memory DC that only this thread uses.
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        ensure!(!dc.is_null(), "Windows did not provide a bitmap");
        let mut canvas = Self {
            dc,
            bitmap: null_mut(),
            previous: null_mut(),
            bits: null(),
            length: width as usize * height as usize * 4,
        };
        let mut bits = null_mut();
        // SAFETY: a 32-bit BI_RGB bitmap has no palette and its rows need no padding. It owns the
        // zeroed storage returned through bits.
        canvas.bitmap =
            unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        ensure!(
            !canvas.bitmap.is_null() && !bits.is_null(),
            "Windows did not provide a bitmap"
        );
        canvas.bits = bits.cast();
        // SAFETY: only this DC selects the bitmap. Drop restores the previous one.
        canvas.previous = unsafe { SelectObject(dc, canvas.bitmap) };
        ensure!(
            !canvas.previous.is_null(),
            "Windows did not provide a bitmap"
        );
        Ok(canvas)
    }

    fn pixels(&self) -> Vec<u8> {
        // SAFETY: the bitmap holds exactly `length` initialized bytes. GDI has finished with them
        // after the flush.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts(self.bits, self.length).to_vec()
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: a failed `new` can leave a DC without a bitmap or with an unselected one.
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            DeleteDC(self.dc);
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
    use windows_sys::core::w;

    #[test]
    fn a_window_that_is_gone_or_shows_nothing_gives_an_error_and_no_other_picture() {
        assert!(client_area(null_mut()).is_err());
        // SAFETY: an empty window of a system class that stays hidden and is destroyed below.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                64,
                48,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        assert!(!hwnd.is_null());
        // Windows can report success for a hidden window although it drew nothing.
        let hidden = client_area(hwnd);
        // SAFETY: created by this thread above.
        unsafe { DestroyWindow(hwnd) };
        assert!(hidden.is_err());
        assert!(client_area(hwnd).is_err());
    }
}
