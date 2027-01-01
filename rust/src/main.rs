#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let paths: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let message = match std::panic::catch_unwind(|| rustcapx::desktop::launch(paths)) {
        Ok(Ok(())) => return ExitCode::SUCCESS,
        Ok(Err(error)) => error.to_string(),
        Err(panic) => graphics_failure(panic.as_ref()).to_owned(),
    };
    show_failure(&failure_text(&message));
    ExitCode::FAILURE
}

// The graphics backend panics for some unsupported window configurations.
// Give a useful local diagnostic without copying arbitrary panic data from
// loaded records or other application code into the error dialog.
fn graphics_failure(panic: &(dyn std::any::Any + Send)) -> &'static str {
    let message = panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str));
    match message {
        Some(s)
            if s.contains("failed to find a matching configuration for creating glutin config") =>
        {
            "The graphics backend could not find a compatible OpenGL window configuration."
        }
        Some(s) if s.contains("the user callback was never called") => {
            "The graphics backend could not draw a separate window for the overlay."
        }
        _ => "The desktop stopped unexpectedly.",
    }
}

fn failure_text(detail: &str) -> String {
    let detail: String = detail.chars().filter(|c| *c != '\0').take(800).collect();
    format!(
        "RustCapX could not continue.\n\n{detail}\n\nThe desktop requires OpenGL. To disable the floating overlay for this session, use rustcapx.exe --opaque or rustcapx.exe --portable --opaque for a portable profile. The command line (rustcapx-cli.exe) can analyze recordings without a graphics context.\n\nCheck the recordings folder for saved files. A session interrupted by a failure may be incomplete."
    )
}

#[cfg(windows)]
fn show_failure(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let body: Vec<_> = message.encode_utf16().chain([0]).collect();
    // SAFETY: both strings are terminated and outlive the synchronous dialog.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            windows_sys::core::w!("RustCapX"),
            MB_ICONERROR | MB_OK,
        );
    }
}

#[cfg(not(windows))]
fn show_failure(message: &str) {
    eprintln!("{message}");
}

#[test]
fn failure_includes_a_graphics_fallback_without_opening_a_window() {
    let message = failure_text(&format!("OpenGL\0 {}", "x".repeat(4096)));
    assert!(!message.contains('\0'));
    assert!(message.contains("OpenGL") && message.contains("--opaque"));
    assert!(message.contains("--portable --opaque"));
    assert!(message.contains("rustcapx-cli.exe") && message.len() < 1500);
}

#[test]
fn graphics_panics_get_specific_advice_without_leaking_unknown_payloads() {
    let config = "failed to find a matching configuration for creating glutin config".to_owned();
    assert!(graphics_failure(&config).contains("OpenGL"));
    assert!(graphics_failure(&"the user callback was never called").contains("overlay"));
    assert!(!graphics_failure(&"private-name.exe").contains("private-name"));
}
