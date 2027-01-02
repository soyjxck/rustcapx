//! Native chart drawing and pointer handling. Decimation and statistics use the
//! original sample times, independent of the window scale and display theme.
mod bars;
mod canvas;
mod scale;
mod timeline;

pub(crate) use bars::comparison;
pub use bars::distribution;
pub(crate) use canvas::{Chart, Fitted, Gesture, brush, bubble, trace};
pub use timeline::timeline;
pub(crate) use timeline::{Interactive, frame_times};
