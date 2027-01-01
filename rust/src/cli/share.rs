//! Explicit, one-shot folder exchange. Merely inspecting the plan performs no writes.
use super::{
    Source, announce_saved, args::run_number, ensure_new_capture, print, print_json, warn,
};
use crate::sharing::{self, Content};
use anyhow::{Result, ensure};
use clap::{Args, Subcommand};
use serde::Serialize;
use std::path::PathBuf;

pub(super) const EXAMPLES: &str = "\
Examples:
  rustcapx-cli share send run.json --run 1 --folder D:\\Shared
  rustcapx-cli share send run.json --run 1 --folder D:\\Shared --note \"Stock settings\" --apply
  rustcapx-cli share list --folder D:\\Shared --json
  rustcapx-cli share inspect ID --folder D:\\Shared
  rustcapx-cli share receive ID --folder D:\\Shared --output local.rustcapx.json --apply";

#[derive(Debug, Args)]
pub(super) struct ShareArgs {
    #[command(subcommand)]
    pub command: Action,
}

#[derive(Debug, Subcommand)]
pub(super) enum Action {
    /// Preview or write one selected run. The default is a reduced summary.
    Send {
        /// Path to a supported capture
        file: PathBuf,
        /// Select one run by number, starting at 1. Required for multi-run files.
        #[arg(long,value_parser=run_number)]
        run: Option<usize>,
        /// Existing local folder, possibly managed by a separate synchronization tool
        #[arg(long)]
        folder: PathBuf,
        /// Include the full selected run with potentially identifying data
        #[arg(long)]
        full: bool,
        /// Public label for a reduced summary. Use up to 80 characters and avoid private details.
        #[arg(long, conflicts_with = "full")]
        note: Option<String>,
        /// Write the file. Without this option rustcapx-cli only shows a preview.
        #[arg(long)]
        apply: bool,
        /// On apply, require the same content ID as a previously reviewed preview.
        #[arg(long, requires = "apply")]
        expect_id: Option<String>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// List RustCapX entries only. Does not open runs or watch the folder.
    List {
        /// Existing local exchange folder
        #[arg(long)]
        folder: PathBuf,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Verify a summary against its full ID and display the rounded measurements
    Inspect {
        /// Complete summary ID from the list command
        id: String,
        /// Existing local exchange folder
        #[arg(long)]
        folder: PathBuf,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Validate an archive by its full ID and optionally save a new local copy
    Receive {
        /// Complete archive ID from the list command
        id: String,
        /// Existing local exchange folder
        #[arg(long)]
        folder: PathBuf,
        /// New local JSON archive path
        #[arg(long, requires = "apply")]
        output: Option<PathBuf>,
        /// Write the new copy after validation
        #[arg(long, requires = "output")]
        apply: bool,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
}

pub(super) fn execute(action: &Action) -> Result<()> {
    match action {
        Action::Send {
            file,
            run,
            folder,
            full,
            note,
            apply,
            expect_id,
            json,
        } => {
            // Keep all stream identities until the exchange code projects the
            // selected run. This gives CLI and desktop previews the same ID.
            let input = Source::open(file, &[])?;
            ensure!(
                run.is_some() || input.session.runs.len() == 1,
                "Choose a single run with --run N"
            );
            let index = run.unwrap_or(1) - 1;
            ensure!(index < input.session.runs.len(), "Selected run is absent");
            let kind = if *full {
                Content::Archive
            } else {
                Content::Summary
            };
            let (plan, export) = sharing::prepare(
                folder,
                &input.session,
                index,
                kind,
                note.as_deref().unwrap_or_default(),
            )?;
            if let Some(id) = expect_id {
                ensure!(
                    id == &plan.item.id,
                    "Content differs from the reviewed preview. Preview it again before sharing."
                );
            }
            if *full {
                warn(sharing::PRIVACY);
            }
            if let Some(problem) = plan.item.state.problem() {
                ensure!(!*apply, problem);
                warn(problem);
            }
            let state = if *apply {
                if export.apply(*full)?.created {
                    "written"
                } else {
                    "already present"
                }
            } else {
                "preview"
            };
            if *json {
                #[derive(Serialize)]
                struct Outcome<'a> {
                    status: &'a str,
                    preview: &'a sharing::Preview,
                }
                print_json(&Outcome {
                    status: state,
                    preview: &plan,
                })
            } else {
                let suffix = if !*apply && plan.item.state.problem().is_some() {
                    "\nOnline-only copy found. Contents could not be compared."
                } else if !*apply && plan.present {
                    "\nAn identical copy is already present."
                } else if *apply {
                    ""
                } else {
                    "\nUse --apply to write to this folder."
                };
                print(&format!(
                    "{}   {state}   {} bytes\n{}\n{}{suffix}\n",
                    kind.label(),
                    plan.item.bytes,
                    plan.item.id,
                    plan.description
                ))
            }
        }
        Action::List { folder, json } => {
            let listing = sharing::list(folder)?;
            if *json {
                if listing.ignored > 0 {
                    warn(format!(
                        "Skipped {} unrelated entries in {}",
                        listing.ignored,
                        listing.path.display()
                    ));
                }
                return print_json(&listing.items);
            }
            let mut message = format!(
                "{}   {} skipped\nKind       Bytes       Modified (UTC)        Availability  ID\n",
                listing.path.display(),
                listing.ignored
            );
            for item in listing.items {
                use std::fmt::Write;
                writeln!(
                    message,
                    "{:<9}  {:<10}  {:<20}  {:<12}  {}",
                    item.kind.label(),
                    item.bytes,
                    item.modified.as_deref().unwrap_or("unknown"),
                    format!("{:?}", item.state),
                    item.id
                )?;
                if let Some(problem) = item.state.problem() {
                    writeln!(message, "  {problem}")?;
                }
            }
            print(&message)
        }
        Action::Inspect { id, folder, json } => {
            let summary = sharing::inspect(folder, id)?;
            if *json {
                print_json(&summary)
            } else {
                print(&format!("{}\n", summary.lines().join("\n")))
            }
        }
        Action::Receive {
            id,
            folder,
            output,
            apply,
            json,
        } => {
            if let Some(path) = output {
                ensure_new_capture(path)?;
            }
            let session = sharing::receive(folder, id, output.as_deref().filter(|_| *apply))?;
            let frames = session.runs[0].frames.len();
            if let (true, Some(path)) = (*apply, output) {
                announce_saved(path, &session);
            }
            let status = if *apply { "saved" } else { "validated" };
            let description = crate::sync_folder::describe_run(&session);
            if *json {
                print_json(
                    &serde_json::json!({"status":status,"frames":frames,"id":id,"contents":description}),
                )
            } else {
                print(&format!(
                    "Archive {id} {status} with {frames} frames\n{}\n",
                    description.join("\n")
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::{Cli, Command};
    use clap::Parser;

    #[test]
    fn writes_and_full_content_are_separate_choices() {
        let args =
            Cli::try_parse_from(["rustcapx-cli", "share", "send", "s.json", "--folder", "dir"])
                .unwrap();
        assert!(matches!(
            args.command,
            Command::Share(ShareArgs {
                command: Action::Send {
                    full: false,
                    apply: false,
                    ..
                }
            })
        ));
        for args in [
            "receive ID --folder test --apply",
            "receive ID --folder test --output a.json",
            "send run.json --folder test --run 0",
            "list --folder root --apply",
            "inspect ID --folder root --apply",
            "send run.json --folder root --expect-id ID",
            "send run.json --folder root --full --note stock",
        ] {
            assert!(
                Cli::try_parse_from(format!("rustcapx-cli share {args}").split_whitespace())
                    .is_err(),
                "{args}"
            );
        }
    }
}
