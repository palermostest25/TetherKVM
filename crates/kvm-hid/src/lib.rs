//! HID transport layer: serial links to CH9329 controllers, device
//! discovery, a coalescing worker thread, and a protocol-accurate simulator.

pub mod discovery;
pub mod mock;
pub mod transport;
pub mod worker;

pub use worker::{
    Control, HidController, HidOptions, HidStatus, InputEvent, InputSender, LinkState,
};
