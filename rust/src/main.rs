#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(windows)]
use std::path::PathBuf;
use std::process::ExitCode;

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("RustCapX desktop requires Windows. Use rustcapx-cli to analyze files.");
    ExitCode::FAILURE
}

#[cfg(windows)]
fn main() -> ExitCode {
    let paths: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    // For a panic that cannot come back here. The process ends after it.
    let report = |panic: &(dyn std::any::Any + Send)| {
        show_failure(&failure_text(graphics_failure(panic)));
    };
    let message = match std::panic::catch_unwind(|| rustcapx::desktop::launch(paths, report)) {
        Ok(Ok(())) => return ExitCode::SUCCESS,
        // With its causes: the outermost one is often just the step that failed.
        Ok(Err(error)) => format!("{error:#}"),
        Err(panic) => graphics_failure(panic.as_ref()).to_owned(),
    };
    show_failure(&failure_text(&message));
    ExitCode::FAILURE
}

// GPUI panics if it cannot set up Direct3D ("failed to initialize graphics: Creating DirectX
// devices: …") or cannot restore it ("Device lost: …"). Give a useful local diagnostic without
// copying arbitrary panic data from loaded records or other application code into the error dialog.
#[cfg(any(windows, test))]
fn graphics_failure(panic: &(dyn std::any::Any + Send)) -> &'static str {
    let message = panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str));
    match message {
        Some(s) if s.starts_with("Device lost") => {
            "The graphics device was lost, and Direct3D 11 could not be restored."
        }
        Some(s)
            if ["initialize graphics", "DirectX", "Direct3D", "D3D11"]
                .iter()
                .any(|text| s.contains(text)) =>
        {
            "Could not initialize the Direct3D 11 renderer."
        }
        _ => "The desktop stopped unexpectedly.",
    }
}

#[cfg(any(windows, test))]
fn failure_text(detail: &str) -> String {
    let detail: String = detail.chars().filter(|c| *c != '\0').take(800).collect();
    format!(
        "RustCapX could not continue.\n\n{detail}\n\nThe desktop requires Direct3D 11. To disable the floating overlay for this session, use rustcapx.exe --opaque or rustcapx.exe --portable --opaque for a portable profile. The command line (rustcapx-cli.exe) can analyze recordings without a graphics context.\n\nCheck the recordings folder for saved files. A session interrupted by a failure may be incomplete."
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

#[test]
fn failure_includes_a_graphics_fallback_without_opening_a_window() {
    let message = failure_text(&format!("Direct3D 11\0 {}", "x".repeat(4096)));
    assert!(!message.contains('\0'));
    assert!(message.contains("Direct3D 11") && message.contains("--opaque"));
    assert!(message.contains("--portable --opaque"));
    assert!(message.contains("rustcapx-cli.exe") && message.len() < 1500);
}

#[test]
fn graphics_panics_get_specific_advice_without_leaking_unknown_payloads() {
    let config = "D3D11 initialization failed".to_owned();
    assert!(graphics_failure(&config).contains("Direct3D 11"));
    assert!(!graphics_failure(&"private-name.exe").contains("private-name"));
}

#[test]
fn the_panics_of_the_graphics_backend_are_recognized() {
    for cause in [
        "Getting DXGI adapter: Element not found. (0x80070490)",
        "Creating DXGI factory: The specified module could not be found. (0x8007007E)",
    ] {
        let panic = format!("failed to initialize graphics: Creating DirectX devices: {cause}");
        let message = graphics_failure(&panic);
        assert!(message.contains("Could not initialize the Direct3D 11"));
    }
    let lost = "Device lost: The GPU device instance has been suspended.".to_owned();
    assert!(graphics_failure(&lost).contains("graphics device was lost"));
}
