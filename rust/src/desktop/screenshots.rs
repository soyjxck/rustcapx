//! Export only the root app viewport. No desktop, game or other-window capture API.
use super::{Desktop, records::Job};
use anyhow::{Result, ensure};
use egui::{ColorImage, Context, Event, UserData, ViewportCommand, ViewportId};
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

    pub(super) fn poll_screenshot(&mut self, ctx: &Context) {
        let Some(req) = &mut self.screenshot else {
            return;
        };
        if req.selection != self.current || req.page != self.page {
            self.screenshot = None;
            self.inform("Screenshot cancelled because the workspace changed.");
            return;
        }
        if !req.sent {
            // Wait for the export modal to disappear before capturing the next rendered frame.
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(req.started)));
            req.sent = true;
        } else if let Some(image) = ctx.input(|i| {
            i.events.iter().find_map(|event| {
                if let Event::Screenshot {
                    viewport_id: ViewportId::ROOT,
                    user_data,
                    image,
                } = event
                    && user_data.data.as_ref()?.downcast_ref::<Instant>() == Some(&req.started)
                {
                    Some(image.clone())
                } else {
                    None
                }
            })
        }) {
            self.jobs.push(Job::Image(req.path.clone(), image));
            self.screenshot = None;
            return;
        } else if req.started.elapsed() > Duration::from_secs(5) {
            self.screenshot = None;
            self.fail(anyhow::anyhow!(
                "The window renderer did not return a screenshot"
            ));
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }
}

pub(super) fn encode(image: &ColorImage) -> Result<Vec<u8>> {
    let [width, height] = image.size;
    ensure!(
        width > 0
            && height > 0
            && width.checked_mul(height) == Some(image.pixels.len())
            && image.pixels.len() <= 40_000_000,
        "Unsupported screenshot dimensions"
    );
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        let mut stream = writer.stream_writer()?;
        use std::io::Write;
        let mut row = Vec::with_capacity(width * 3);
        for line in image.pixels.chunks_exact(width) {
            row.clear();
            for pixel in line {
                row.extend_from_slice(&pixel.to_array()[..3]);
            }
            stream.write_all(&row)?;
        }
        stream.finish()?;
        writer.finish()?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn rgb_export_matches_the_requested_viewport() {
        let colors = [
            egui::Color32::RED,
            egui::Color32::GREEN,
            egui::Color32::BLUE,
            egui::Color32::BLACK,
        ];
        let img = ColorImage::new([2, 2], colors.to_vec());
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
        app.poll_screenshot(&Context::default());
        assert!(app.screenshot.is_none() && !app.jobs.busy());
    }

    #[test]
    fn screenshot_request_waits_for_root_viewport_and_never_reads_the_desktop() {
        let mut app = Desktop::default();
        let ctx = Context::default();
        app.request_screenshot(app.prefs.recordings.join("Exports"));
        let output = ctx.run(egui::RawInput::default(), |ctx| app.poll_screenshot(ctx));
        assert!(
            output.viewport_output[&ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::Screenshot(_)))
        );
        assert!(app.screenshot.is_some() && !app.jobs.busy());
    }
}
