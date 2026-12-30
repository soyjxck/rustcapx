//! Desktop text uses named families so the overlay editor and the game HUD
//! still measure their fonts identically in their separate egui contexts.
use egui::{Context, FontData, FontDefinitions, FontFamily, FontId, Painter, TextStyle};

const TEXT_FACE: &str = "Host Grotesk Text";
const DISPLAY_FACE: &str = "Host Grotesk Semibold";

pub(super) fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let symbols = fonts.families[&FontFamily::Proportional].clone();
    for (name, bytes) in [
        (
            TEXT_FACE,
            include_bytes!("../../../fonts/HostGrotesk-Text.ttf").as_slice(),
        ),
        (
            DISPLAY_FACE,
            include_bytes!("../../../fonts/HostGrotesk-Semibold.ttf").as_slice(),
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), FontData::from_static(bytes).into());
        let mut faces = vec![name.to_owned()];
        faces.extend_from_slice(&symbols);
        fonts.families.insert(FontFamily::Name(name.into()), faces);
    }
    ctx.set_fonts(fonts);
    ctx.request_repaint();
}

/// New families become available at the beginning of the following pass. Use
/// the built-in faces until then, including for embedders drawing a single frame.
pub(in crate::desktop) fn activate(ctx: &Context) -> bool {
    let body = FontFamily::Name(TEXT_FACE.into());
    let display = FontFamily::Name(DISPLAY_FACE.into());
    if !ctx.fonts(|f| f.definitions().families.contains_key(&display)) {
        return false;
    }
    ctx.all_styles_mut(|style| {
        for (text, id) in &mut style.text_styles {
            match text {
                TextStyle::Heading => id.family = display.clone(),
                TextStyle::Body | TextStyle::Button | TextStyle::Small => id.family = body.clone(),
                _ => {}
            }
        }
    });
    true
}

pub(super) fn body(p: &Painter, size: f32) -> FontId {
    FontId::new(size, TextStyle::Body.resolve(&p.ctx().style()).family)
}

pub(super) fn bold(p: &Painter, size: f32) -> FontId {
    FontId::new(size, TextStyle::Heading.resolve(&p.ctx().style()).family)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_is_local_to_the_desktop_and_preserves_custom_hud_sizing() {
        let ctx = Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            install(ctx);
            assert!(!activate(ctx));
        });
        let _ = ctx.run(Default::default(), |ctx| {
            assert!(activate(ctx));
            let style = ctx.style();
            assert_eq!(
                TextStyle::Body.resolve(&style).family,
                FontFamily::Name(TEXT_FACE.into())
            );
            assert_eq!(
                TextStyle::Heading.resolve(&style).family,
                FontFamily::Name(DISPLAY_FACE.into())
            );
            assert_eq!(
                TextStyle::Monospace.resolve(&style).family,
                FontFamily::Monospace
            );
            ctx.fonts(|fonts| {
                let families = &fonts.definitions().families;
                assert_eq!(
                    families[&FontFamily::Proportional],
                    FontDefinitions::default().families[&FontFamily::Proportional]
                );
            });
        });
    }
}
