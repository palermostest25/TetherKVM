//! Platform-independent core of DezKVM Desktop.
//!
//! Everything in this crate is pure logic with no I/O beyond reading and
//! writing the settings file, so it is exhaustively unit tested and shared
//! by the transport, video and UI layers.

pub mod ch9329;
pub mod coords;
pub mod hid;
pub mod keys;
pub mod layout;
pub mod macros;
pub mod modmap;
pub mod pointer;
pub mod release;
pub mod settings;
pub mod identity;

pub use hid::{HidReport, HidState, MouseButton};
