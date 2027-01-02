//! Inspect the real desktop layout with GPUI, without opening a window.
//! cargo run --release --features preview --example desktop_preview -- --output target/previews
#[cfg(windows)]
use anyhow::{Result, ensure};
#[cfg(windows)]
use clap::Parser;
#[cfg(windows)]
use rustcapx::desktop::{Appearance, Dashboard, Desktop, Page};
#[cfg(windows)]
use std::path::PathBuf;

#[cfg(windows)]
#[derive(Parser)]
struct Options {
    /// Desktop colors. The overlay keeps its own layout and colors.
    #[arg(long, value_enum, default_value = "dark")]
    theme: Appearance,
    /// Write one PNG per page here. Existing previews of the same name are replaced.
    #[arg(long, default_value = "target/previews")]
    output: PathBuf,
    /// Load a user-supplied file in place of the default sample.
    #[arg(long)]
    record: Option<PathBuf>,
    /// Preview a tile design, legacy row layout or exported Rust editor layout.
    #[arg(long)]
    template: Option<PathBuf>,
    /// Preview a dashboard included in the portable app.
    #[arg(long, value_enum, conflicts_with = "template")]
    dashboard: Option<Dashboard>,
    /// Inspect the recorded HUD readings at a paused position in seconds.
    #[arg(long)]
    replay_at: Option<f64>,
    /// Choose a reference rate for the frame pacing views.
    #[arg(long)]
    target: Option<f64>,
    /// Render only this page, for example Analysis, Consistency, Budgets, Sync, Graphs or Report.
    #[arg(long)]
    page: Option<String>,
    #[arg(long, default_value_t = 1300, value_parser = clap::value_parser!(u32).range(940..=3840))]
    width: u32,
    #[arg(long, default_value_t = 852, value_parser = clap::value_parser!(u32).range(640..=2160))]
    height: u32,
    /// Windows display scaling in percent. Width and height stay in output pixels.
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(100..=300))]
    scale: u32,
}

#[cfg(not(windows))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("Desktop previews require Windows and Direct3D 11.")
}

#[cfg(windows)]
fn main() -> Result<()> {
    let args = Options::parse();
    let pages = Page::ALL
        .into_iter()
        .map(|page| (page.label(), Some(page)))
        .chain([
            ("Sync", None),
            ("Consistency", None),
            ("Budgets", None),
            ("Graphs", None),
            ("Report", None),
        ])
        .filter(|(label, _)| {
            args.page
                .as_ref()
                .is_none_or(|name| label.eq_ignore_ascii_case(name))
        })
        .collect::<Vec<_>>();
    ensure!(
        !pages.is_empty(),
        "No such page. Choose from {:?}, Consistency, Budgets, Sync, Graphs or Report",
        Page::ALL
    );
    std::fs::create_dir_all(&args.output)?;
    let mut renderer =
        rustcapx::desktop::Preview::scaled([args.width, args.height], args.scale as f32 / 100.)?;
    for (label, page) in pages {
        let mut desktop = Desktop::default();
        desktop.set_appearance(args.theme);
        if let Some(target) = args.target {
            desktop.set_reference_fps(target)?;
        }
        if let Some(path) = &args.record {
            desktop.open_session(rustcapx::storage::open(path)?)?;
        }
        if let Some(path) = &args.template {
            desktop.preview_design(rustcapx::overlay::profile::decode(std::fs::File::open(
                path,
            )?)?);
        }
        if let Some(dashboard) = args.dashboard {
            desktop.preview_dashboard(dashboard)?;
        }
        if let Some(seconds) = args.replay_at {
            desktop.preview_playback_at(seconds)?;
        }
        match page {
            Some(page) => desktop.select_page(page),
            None if label == "Sync" => desktop.show_sync(),
            None if label == "Consistency" => desktop.show_consistency(),
            None if label == "Budgets" => desktop.show_budgets(),
            None if label == "Graphs" => desktop.show_graphs(),
            None => desktop.show_report(),
        }
        let path = args
            .output
            .join(format!("{}.png", label.to_ascii_lowercase()));
        renderer.render(desktop)?.save(&path)?;
        println!("{}", path.display());
    }
    Ok(())
}
