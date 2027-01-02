//! RustCapX. The desktop and CLI share one analysis and record model.
#![deny(unsafe_op_in_unsafe_fn)]

pub mod analysis;
pub mod automation;
pub mod capture;
pub mod cli;
#[cfg(feature = "hud")]
pub mod core_readings;
pub mod csv_import;
#[cfg(all(windows, feature = "desktop"))]
pub mod desktop;
#[cfg(all(windows, feature = "desktop"))]
pub use desktop::{curves, report, synchronization};
pub mod diagnostics;
pub mod edit;
pub mod export;
#[cfg(all(windows, feature = "desktop"))]
mod game_media;
pub mod hwinfo;
#[cfg(feature = "desktop")]
mod icon;
pub mod insights;
mod logical_cpu;
pub mod model;
pub mod native_capture;
pub mod obs;
#[cfg(feature = "hud")]
pub mod overlay;
pub mod pace_lab;
pub mod pacer;
#[cfg(feature = "desktop")]
pub mod platform;
#[cfg(all(windows, feature = "desktop"))]
pub mod plots;
pub mod power_log;
pub mod recording;
pub mod rustburner;
pub mod sensor_export;
pub mod sensors;
pub mod session_json;
mod sharing;
pub mod storage;
pub mod sync_folder;
pub mod system_info;
pub mod telemetry;
#[cfg(feature = "hud")]
pub mod templates;
