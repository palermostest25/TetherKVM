//! Video capture for DezKVM Desktop.
//!
//! Backends: Video4Linux2 (Linux), Media Foundation via `nokhwa` (Windows),
//! native AVFoundation (macOS), and a simulator for the demo mode.

pub mod backend;
pub mod convert;
pub mod decode;
pub mod frame;
pub mod mock;
pub mod nosignal;
pub mod pipeline;
pub mod record;
pub mod select;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

pub use frame::{GpuFormat, Mode, PixelFormat, VideoFrame};
pub use pipeline::{VideoRequest, VideoService, VideoState, VideoStatus};
