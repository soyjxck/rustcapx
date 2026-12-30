//! The style sheet of the report.
//!
//! The chart scale runs from strong to soft ink, reversing with the background.
//! The lightest bars have values and the range band has an outline, so neither
//! relies on a subtle difference in shade. Amber is reserved for notices.
//!
//! Paper is always light. In a high contrast theme the colors of that theme take over.

pub(super) const STYLE: &str = r#"
:root {
  color-scheme: light dark;
  --plane: #dcdee1; --surface: #ffffff; --raised: #f4f5f6;
  --text: #101114; --muted: #4a4e54; --note: #774300;
  --rule: #d3d6da; --grid: #e3e5e8; --axis: #737880;
  --strong: #101114; --mid: #60656c; --soft: #a6abb2; --accent: #101114;
}
@media screen and (prefers-color-scheme: dark) {
  :root {
    --plane: #0b0c0e; --surface: #17191c; --raised: #24272c;
    --text: #ffffff; --muted: #b6babf; --note: #ffc253;
    --rule: #2a2d32; --grid: #2a2d32; --axis: #80868f;
    --strong: #ffffff; --mid: #969ba2; --soft: #51565e; --accent: #ffffff;
  }
}
@media (forced-colors: active) {
  :root {
    --plane: Canvas; --surface: Canvas; --raised: Canvas;
    --text: CanvasText; --muted: CanvasText; --note: CanvasText;
    --rule: CanvasText; --grid: GrayText; --axis: CanvasText;
    --strong: CanvasText; --mid: CanvasText; --soft: GrayText; --accent: Highlight;
  }
}

* { box-sizing: border-box; }
body {
  margin: 0; background: var(--plane); color: var(--text);
  font: 1rem/1.55 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
}
.wrap { max-width: 70rem; margin: 0 auto; padding: 0 1.5rem; }
header.wrap { padding-top: 2.25rem; }
footer.wrap { padding-top: 1rem; padding-bottom: 3rem; color: var(--muted); font-size: .875rem; }
h1, h2, h3, dt, dd, caption, tbody th { overflow-wrap: anywhere; }
h1 {
  margin: 0 0 1.25rem; font-size: clamp(1.9rem, 4.5vw, 2.75rem); line-height: 1.12;
  letter-spacing: -.02em; text-wrap: balance;
}
h2 { margin: 0; font-size: 1.5rem; line-height: 1.25; letter-spacing: -.01em; }
h2 span, .name { color: var(--muted); font-weight: 400; }
h3 { margin: 0; font-size: 1.0625rem; line-height: 1.4; }
p { margin: .4rem 0 0; max-width: 46rem; }
a { color: var(--strong); }
section { padding-top: 2.75rem; }
:focus-visible { outline: 3px solid var(--accent); outline-offset: 2px; border-radius: .25rem; }
.skip { position: absolute; left: -99rem; padding: .5rem 1rem; background: var(--surface); }
.skip:focus { left: 1rem; top: 1rem; }

.brand { display: flex; align-items: center; gap: .6rem; margin: 0 0 1.5rem; font-weight: 650; }
.brand svg { width: 1.6rem; height: 1.6rem; fill: none; stroke: var(--mid); stroke-width: 4; }
.brand .first { stroke: var(--accent); }
.brand span { color: var(--muted); font-weight: 400; }
.notice {
  max-width: none; margin: 0 0 1.25rem; padding: .7rem 1rem;
  border: 1px solid var(--note); border-radius: .75rem; color: var(--note);
}
.muted { color: var(--muted); }

.facts {
  display: grid; grid-template-columns: repeat(auto-fit, minmax(13rem, 1fr));
  gap: .9rem 2rem; margin: 1.25rem 0 0;
}
.facts dt { color: var(--muted); font-size: .875rem; }
dd { margin: 0; }
nav ul { display: flex; flex-wrap: wrap; gap: .5rem; margin: 1.75rem 0 0; padding: 0; list-style: none; }
nav a {
  display: block; padding: .4rem 1rem; border: 1px solid var(--rule); border-radius: 2rem;
  background: var(--surface); color: var(--text); text-decoration: none;
}
nav a:hover, nav a:focus-visible { background: var(--text); color: var(--surface); }

.card {
  margin: 1rem 0 0; padding: 1.25rem; border: 1px solid var(--rule); border-radius: 1.375rem;
  background: var(--surface);
}
.tiles {
  display: grid; grid-template-columns: repeat(auto-fit, minmax(11rem, 1fr));
  gap: .75rem; margin: 1.25rem 0 0;
}
.tiles .card { margin: 0; padding: .9rem 1rem; }
.tiles dt, .tiles .hint { color: var(--muted); font-size: .875rem; }
.tiles .figure { font-size: 1.9rem; font-weight: 650; line-height: 1.3; letter-spacing: -.01em; }
.tiles .figure span { color: var(--muted); font-size: 1rem; font-weight: 400; letter-spacing: 0; }
figcaption p, .card > p { color: var(--muted); }
.legend {
  display: flex; flex-wrap: wrap; gap: .25rem 1.25rem; margin: .75rem 0 0; padding: 0;
  color: var(--muted); font-size: .875rem; list-style: none;
}
.legend svg { width: 1.25rem; height: .75rem; margin-right: .3rem; }
.notes { margin: .4rem 0 0; padding-left: 1.2rem; }
.notes li { max-width: 46rem; margin-top: .25rem; }

.scroll { margin-top: .75rem; overflow-x: auto; }
.columns { display: grid; grid-template-columns: repeat(auto-fit, minmax(17rem, 1fr)); gap: 1rem 2.5rem; }
table { width: 100%; border-collapse: collapse; font-size: .9375rem; }
caption { padding-bottom: .35rem; font-weight: 650; text-align: left; }
th, td {
  padding: .45rem .75rem; border-bottom: 1px solid var(--rule);
  font-variant-numeric: tabular-nums; text-align: right; white-space: nowrap;
}
th:first-child, .text { text-align: left; }
th:first-child { padding-left: 0; }
th:last-child, td:last-child { padding-right: 0; }
thead th { color: var(--muted); font-size: .8125rem; font-weight: 500; vertical-align: bottom; }
tbody th { min-width: 9rem; font-weight: 500; white-space: normal; }
tbody tr:last-child > * { border-bottom: 0; }
details { margin-top: .9rem; }
summary { width: fit-content; color: var(--strong); cursor: pointer; }
details .scroll { max-height: 24rem; overflow: auto; }
.definitions { display: grid; grid-template-columns: minmax(9rem, 15rem) 1fr; gap: .6rem 1.5rem; margin: 1rem 0 0; }
.definitions dt { font-weight: 600; }
.definitions dd { max-width: 46rem; }

.chart { display: block; width: 100%; min-width: 40rem; height: auto; }
.trend { display: block; width: 8.25rem; height: 1.625rem; margin-left: auto; }
svg text {
  fill: var(--muted); font: 12px system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
  font-variant-numeric: tabular-nums;
}
svg .value { fill: var(--text); font-weight: 600; }
.grid { stroke: var(--grid); }
.axis, .cross { stroke: var(--axis); }
.reference { stroke: var(--muted); stroke-width: 1.5; stroke-dasharray: 6 4; }
.line { fill: none; stroke: var(--strong); stroke-width: 2; stroke-linecap: round; stroke-linejoin: round; }
.trend .line { stroke: var(--mid); stroke-width: 1.5; }
.band { fill: var(--soft); stroke: var(--mid); stroke-linejoin: round; }
.bar, .average { fill: var(--strong); }
.low { fill: var(--mid); }
.lowest { fill: var(--soft); }
.beyond { fill: var(--text); }
.hit { fill: transparent; pointer-events: all; }
.numbers { visibility: hidden; pointer-events: none; }
.readout:hover .numbers { visibility: visible; }
.box { rx: 6px; fill: var(--raised); stroke: var(--rule); }

@media (max-width: 40rem) {
  .wrap { padding: 0 1rem; }
  .definitions { grid-template-columns: 1fr; gap: 0; }
  .definitions dd { margin-bottom: .75rem; }
}
@media print {
  :root { color-scheme: light; }
  body { background: none; font-size: 10pt; print-color-adjust: exact; -webkit-print-color-adjust: exact; }
  .wrap { max-width: none; padding: 0; }
  .card, tr, h2, h3 { break-inside: avoid; }
  h2, h3, caption { break-after: avoid; }
  .chart { min-width: 0; }
  .scroll { overflow: visible; }
  .skip, nav, .readouts, details:not([open]) { display: none; }
}
"#;

#[cfg(test)]
mod tests {
    use super::STYLE;

    // Read the actual report colors, so changing the CSS is enough to run the check.
    fn luminance(scheme: &str, name: &str) -> f64 {
        let (_, rest) = scheme.split_once(&format!("--{name}: #")).unwrap();
        let hex = rest.split_once(';').unwrap().0;
        let channel = |offset| {
            let c = f64::from(u8::from_str_radix(&hex[offset..offset + 2], 16).unwrap()) / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(0) + 0.7152 * channel(2) + 0.0722 * channel(4)
    }

    #[test]
    fn text_and_graphics_remain_legible_across_both_report_themes() {
        let mut schemes = STYLE.split(":root {").skip(1);
        for theme in ["light", "dark"] {
            let scheme = schemes.next().unwrap().split_once('}').unwrap().0;
            let ratio = |a, b| {
                let (a, b) = (luminance(scheme, a), luminance(scheme, b));
                (a.max(b) + 0.05) / (a.min(b) + 0.05)
            };
            for background in ["plane", "surface", "raised"] {
                for ink in ["text", "muted", "note", "strong", "accent"] {
                    assert!(
                        ratio(ink, background) >= 4.5,
                        "{theme} {ink} on {background}"
                    );
                }
            }
            for ink in ["axis", "mid"] {
                assert!(ratio(ink, "surface") >= 3., "{theme} {ink} on chart");
            }
            for (a, b) in [("strong", "mid"), ("mid", "soft")] {
                assert!(ratio(a, b) >= 2., "{theme} {a} and {b}");
            }
        }
    }
}
