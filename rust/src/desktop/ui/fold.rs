//! A section that folds open below its heading.
use super::*;

/// The heading of a section that is closed until it is needed. The chevron and the missing outline
/// tell it from a button that starts something. Put the section right below while it is open.
pub(crate) fn fold(
    id: impl Into<ElementId>,
    title: impl Into<String>,
    open: bool,
    cx: &mut Context<Desktop>,
    toggle: impl Fn(&mut Desktop) + 'static,
) -> Stateful<Div> {
    let p = colors(cx);
    let title = SharedString::from(title.into());
    row()
        .id(id)
        .debug_selector(|| title.to_string())
        .role(Role::Button)
        .aria_label(title.clone())
        .aria_expanded(open)
        .reachable(p)
        .cursor_pointer()
        .flex_none()
        .max_w_full()
        .min_h(px(32.))
        .pl(px(6.))
        .pr(px(10.))
        .rounded(px(9.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(13.5))
        .line_height(px(18.))
        .text_color(p.text)
        .hover(move |style| style.bg(p.button))
        .active(move |style| style.bg(p.button_pressed))
        .on_click(cx.listener(move |app, _, _, cx| {
            crash::guard(|| toggle(app));
            cx.notify();
        }))
        .child(icon(if open { "\u{e70d}" } else { "\u{e76c}" }, 10., p.muted).flex_none())
        .child(div().min_w(px(0.)).child(title))
        .children(focus::mark(cx))
}
