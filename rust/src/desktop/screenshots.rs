//! Export only the app's own main window, never the desktop, a game or another window.
mod picture;

use super::{Desktop, records::Job};
use anyhow::{Result, ensure};
use gpui::{Context, Window};
use image::RgbaImage;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub(super) struct Request {
    path: PathBuf,
    selection: super::Selection,
    page: super::Page,
    started: Instant,
    sent: bool,
}

impl Desktop {
    pub(super) fn request_screenshot(&mut self, folder: PathBuf) {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
        self.screenshot = Some(Request {
            path: folder.join(format!("RustCapX-{stamp}-view.png")),
            selection: self.current,
            page: self.page,
            started: Instant::now(),
            sent: false,
        });
        self.notice = None;
    }

    pub(super) fn expire_screenshot(&mut self) {
        let Some(req) = &self.screenshot else {
            return;
        };
        if req.selection != self.current || req.page != self.page {
            self.screenshot = None;
            self.inform("Screenshot cancelled because the workspace changed.");
        } else if req.started.elapsed() > Duration::from_secs(5) {
            self.screenshot = None;
            self.fail(anyhow::anyhow!(
                "The window renderer did not return a screenshot"
            ));
        }
    }

    pub(super) fn schedule_screenshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.expire_screenshot();
        if self.modal() {
            return;
        }
        let Some(req) = &mut self.screenshot else {
            return;
        };
        if req.sent {
            return;
        }
        req.sent = true;
        let started = req.started;
        // Wait until this frame without the export dialog has been painted.
        cx.on_next_frame(window, move |app, window, cx| {
            app.expire_screenshot();
            if app
                .screenshot
                .as_ref()
                .is_some_and(|r| r.started == started)
            {
                let req = app.screenshot.take().unwrap();
                match picture::take(window) {
                    Ok(image) => app.jobs.push(Job::Image(req.path, image.into())),
                    Err(e) => app.fail(e.context("Could not export this RustCapX view")),
                }
                cx.notify();
            }
        });
    }
}

fn check_size(width: u32, height: u32) -> Result<()> {
    ensure!(
        width > 0 && height > 0 && u64::from(width) * u64::from(height) <= 40_000_000,
        "Unsupported screenshot dimensions"
    );
    Ok(())
}

#[cfg(any(test, feature = "preview"))]
fn rgba(frame: gpui::BgraImage) -> Result<RgbaImage> {
    let width = u32::from(frame.size().width);
    let height = u32::from(frame.size().height);
    check_size(width, height)?;
    RgbaImage::from_raw_bgra(width, height, frame.into_bytes())
        .ok_or_else(|| anyhow::anyhow!("Invalid screenshot buffer"))
}

pub(super) fn encode(image: &RgbaImage) -> Result<Vec<u8>> {
    let (width, height) = image.dimensions();
    check_size(width, height)?;
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        let mut stream = writer.stream_writer()?;
        use std::io::Write;
        let mut row = Vec::with_capacity(width as usize * 3);
        for line in image.rows() {
            row.clear();
            for pixel in line {
                row.extend_from_slice(&pixel.0[..3]);
            }
            stream.write_all(&row)?;
        }
        stream.finish()?;
        writer.finish()?;
    }
    Ok(bytes)
}

/// Offline renderer for the preview command. Never connects live desktop services.
#[cfg(feature = "preview")]
pub struct Preview {
    cx: gpui::TestAppContext,
    window: gpui::AnyWindowHandle,
}
#[cfg(feature = "preview")]
impl Preview {
    pub fn new(size: [u32; 2]) -> Result<Self> {
        Self::scaled(size, 1.)
    }

    /// Use the native renderer at a given Windows display scale, preserving output size.
    pub fn scaled([width, height]: [u32; 2], scale: f32) -> Result<Self> {
        use gpui::{AppContext as _, px};
        ensure!((1.0..=3.0).contains(&scale), "Invalid preview scale");
        ensure!(
            (1..=3840).contains(&width) && (1..=2160).contains(&height),
            "Invalid preview size"
        );
        let cx = gpui::TestAppContext::builder()
            .with_seed(0)
            .with_text_system(gpui_platform_windows::text_system()?)
            .with_renderer_factory(|| {
                Ok(Some(Box::new(
                    gpui_platform_windows::D3D11HeadlessRenderer::new()?,
                )))
            })
            .build();
        cx.update(super::shell::install);
        let viewport = gpui::size(px(width as f32 / scale), px(height as f32 / scale));
        let window = cx
            .open_headless_window(viewport, |_, cx| cx.new(|_| gpui::Empty))?
            .into();
        cx.platform()
            .window(window)
            .ok_or_else(|| anyhow::anyhow!("Preview window closed"))?
            .simulate_scale_factor_change(scale);
        Ok(Self { cx, window })
    }
    pub fn render(&mut self, mut app: Desktop) -> Result<RgbaImage> {
        // Documentation previews never expose the current Windows account.
        app.prefs.recordings = PathBuf::from(r"Documents\RustCapX\Recordings");
        app.profile.file = PathBuf::from(r"RustCapX\preferences.json");
        use gpui::AppContext as _;
        self.cx.update_window(self.window, |_, window, cx| {
            window.replace_root(cx, |_, _| app);
            window.draw(cx);
        })?;
        self.cx.run_until_parked_with_frame();
        self.cx.update_window(self.window, |_, window, cx| {
            window.refresh();
            window.draw(cx);
        })?;
        self.cx.run_until_parked_with_frame();
        rgba(self.cx.capture_screenshot(self.window)?)
    }
}
#[cfg(feature = "preview")]
impl Drop for Preview {
    fn drop(&mut self) {
        self.cx.quit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn rgb_export_matches_the_requested_viewport() {
        let frame = gpui::BgraImage::from_bgra(
            2,
            2,
            vec![0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255],
        )
        .unwrap();
        let img = rgba(frame).unwrap();
        let bytes = encode(&img).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut buf = [0u8; 12];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(buf, [255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0]);
    }

    #[test]
    fn changing_page_cancels_the_pending_screenshot() {
        let mut app = Desktop::default();
        app.request_screenshot("offline".into());
        app.page = crate::desktop::Page::Settings;
        app.expire_screenshot();
        assert!(app.screenshot.is_none() && !app.jobs.busy());
    }
    #[test]
    fn screenshot_request_times_out_without_any_desktop_fallback() {
        let mut app = Desktop::default();
        app.request_screenshot("offline".into());
        app.screenshot.as_mut().unwrap().started -= Duration::from_secs(6);
        app.expire_screenshot();
        assert!(app.screenshot.is_none() && !app.jobs.busy());
        assert!(app.notice.as_ref().unwrap().error);
    }
}
