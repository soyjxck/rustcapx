//! One owner-thread popup and a reusable top-down BGRA bitmap. No global input hooks or
//! drawing into other windows. UpdateLayeredWindow copies the image before it returns.

use crate::overlay::host::{HudFrame, is_within_limits};
use anyhow::{Context as _, Result, ensure};
use std::io;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush,
        HBITMAP, HDC, HGDIOBJ, SelectObject,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, HWND_TOPMOST, IsIconic,
        IsWindowVisible, MA_NOACTIVATE, RegisterClassW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SetWindowPos, ULW_ALPHA, UpdateLayeredWindow, WM_CLOSE, WM_MOUSEACTIVATE,
        WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT, WS_POPUP,
    },
};
use windows_sys::core::w;

const STYLES: u32 =
    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST;
const BLEND: BLENDFUNCTION = BLENDFUNCTION {
    BlendOp: AC_SRC_OVER as u8,
    BlendFlags: 0,
    SourceConstantAlpha: 255,
    AlphaFormat: AC_SRC_ALPHA as u8,
};

// The popup stores no Rust pointers. Its owner is the only code that destroys it.
unsafe extern "system" fn message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_CLOSE => 0,
        // SAFETY: forward the unmodified message received from Windows.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

pub(super) struct Surface {
    hwnd: HWND,
    bitmap: Option<Bitmap>,
    visible: bool,
}

impl Surface {
    pub(super) fn new() -> Result<Self> {
        // This private class belongs to the desktop executable for its entire lifetime.
        static REGISTERED: Mutex<bool> = Mutex::new(false);
        let class = w!("RustCapX.FloatingHud");
        // SAFETY: null requests the current executable. The returned module is borrowed.
        let instance = unsafe { GetModuleHandleW(null()) };
        if instance.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        // Keep only successful registration. A temporary failure can be retried with a
        // fresh surface. Do not hold the lock during window creation or message delivery.
        let mut registered = REGISTERED
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if !*registered {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(message),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            };
            // SAFETY: class name and window procedure both live for the process.
            if unsafe { RegisterClassW(&wc) } == 0 {
                return Err(io::Error::last_os_error()).context("Registering the overlay class");
            }
            *registered = true;
        }
        drop(registered);
        // SAFETY: the popup has no owner, menu or borrowed state. It starts hidden.
        let hwnd = unsafe {
            CreateWindowExW(
                STYLES,
                class,
                w!("RustCapX HUD"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self {
            hwnd,
            bitmap: None,
            visible: false,
        })
    }

    pub(super) fn hidden(&self) -> bool {
        // SAFETY: the window is alive and belongs to this thread.
        unsafe { IsIconic(self.hwnd) != 0 || IsWindowVisible(self.hwnd) == 0 }
    }

    pub(super) fn present(
        &mut self,
        frame: HudFrame<'_>,
        [x, y]: [i32; 2],
        lift: bool,
    ) -> Result<()> {
        let size = checked_size(frame)?;
        if self
            .bitmap
            .as_ref()
            .is_none_or(|bitmap| bitmap.size != size)
        {
            self.bitmap = Some(Bitmap::new(size).context("Allocating the HUD surface")?);
        }
        let bitmap = self.bitmap.as_mut().context("Missing HUD surface")?;
        bitmap.copy(frame.pixels);
        let extent = SIZE {
            cx: size[0] as i32,
            cy: size[1] as i32,
        };
        // SAFETY: the pixels are initialized and their dimensions match the selected DIB.
        // Both points, the extent, blend parameters and bitmap outlive the call.
        unsafe {
            if UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                &POINT { x, y },
                &extent,
                bitmap.dc,
                &POINT::default(),
                0,
                &BLEND,
                ULW_ALPHA,
            ) == 0
            {
                return Err(io::Error::last_os_error().into());
            }
            if !self.visible || lift {
                if SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                ) == 0
                {
                    return Err(io::Error::last_os_error().into());
                }
                self.visible = true;
            }
        }
        Ok(())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: HWND keeps this value on the UI thread. No child or owner destroys this popup.
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

fn checked_size(frame: HudFrame<'_>) -> Result<[u32; 2]> {
    let size = [frame.width, frame.height];
    ensure!(
        !size.contains(&0) && is_within_limits(size),
        "Invalid HUD dimensions"
    );
    ensure!(
        frame.pixels.len() == (4 * size[0] * size[1]) as usize,
        "Incomplete HUD bitmap"
    );
    Ok(size)
}

fn bgra(rgba: &[u8], dst: &mut [[u8; 4]]) {
    assert_eq!(rgba.len(), dst.len() * 4);
    for (out, &[r, g, b, a]) in dst.iter_mut().zip(rgba.as_chunks::<4>().0) {
        *out = [b, g, r, a];
    }
}

struct Bitmap {
    size: [u32; 2],
    dc: HDC,
    image: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut [u8; 4],
}

impl Bitmap {
    fn new(size: [u32; 2]) -> Result<Self> {
        ensure!(
            !size.contains(&0) && is_within_limits(size),
            "Invalid HUD dimensions"
        );
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size[0] as i32,
                biHeight: -(size[1] as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: a null source selects a screen-compatible memory DC, private to this thread.
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        if dc.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let mut bitmap = Self {
            size,
            dc,
            image: null_mut(),
            previous: null_mut(),
            pixels: null_mut(),
        };
        let mut bits = null_mut();
        // SAFETY: a top-down 32-bit BI_RGB DIB has no palette and its rows need no padding.
        // No file mapping is used. The bitmap owns the storage returned through bits.
        bitmap.image =
            unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        if bitmap.image.is_null() || bits.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        bitmap.pixels = bits.cast();
        // SAFETY: initialize the full checked allocation before treating it as a byte slice.
        unsafe { bitmap.pixels.write_bytes(0, (size[0] * size[1]) as usize) };
        // SAFETY: only this DC selects the bitmap. Drop restores its previous bitmap first.
        bitmap.previous = unsafe { SelectObject(dc, bitmap.image) };
        if bitmap.previous.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        Ok(bitmap)
    }

    fn copy(&mut self, rgba: &[u8]) {
        let count = (self.size[0] * self.size[1]) as usize;
        // SAFETY: the bounded allocation holds exactly count consecutive BGRA pixels. Finish
        // any batched GDI work before writing. No GDI call can access it during this borrow.
        unsafe {
            GdiFlush();
            bgra(rgba, std::slice::from_raw_parts_mut(self.pixels, count));
        }
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: partial construction can leave an unselected bitmap or just the DC.
        // Destroy the DC first so even a failed restore cannot leave the bitmap selected.
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            DeleteDC(self.dc);
            if !self.image.is_null() {
                DeleteObject(self.image);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_top_down_and_alpha_is_not_multiplied_twice() {
        let mut pixels = [[0; 4]; 4];
        bgra(
            &[
                0, 0, 0, 0, 11, 14, 20, 214, 100, 30, 40, 100, 220, 220, 255, 255,
            ],
            &mut pixels,
        );
        assert_eq!(
            pixels,
            [
                [0; 4],
                [20, 14, 11, 214],
                [40, 30, 100, 100],
                [255, 220, 220, 255]
            ]
        );
    }

    #[test]
    fn an_invalid_size_or_stride_is_rejected_before_any_windows_call() {
        let valid = HudFrame {
            width: 3,
            height: 2,
            pixels: &[0; 24],
        };
        assert_eq!(checked_size(valid).unwrap(), [3, 2]);
        for frame in [
            HudFrame { width: 0, ..valid },
            HudFrame {
                height: u32::MAX,
                ..valid
            },
            HudFrame {
                pixels: &[0; 23],
                ..valid
            },
            HudFrame {
                pixels: &[0; 28],
                ..valid
            },
        ] {
            assert!(checked_size(frame).is_err());
        }
    }
}
