//! Library facade for handrail.
//!
//! Exposes the modules shared between the daemon (`src/main.rs`) and the
//! optional Qt/QML GUI / ratatui TUI binaries. Anything that's pure daemon
//! plumbing — BLE connection, uinput device, gesture state machine — lives
//! behind the daemon's own internal module tree, while config, IPC, and the
//! generated Cap'n Proto schema are public so the clients can build commands
//! and decode telemetry.

#[allow(clippy::all)]
#[allow(dead_code)]
#[allow(non_snake_case)]
#[allow(non_camel_case_types)]
#[allow(unused_imports)]
pub mod handrail_capnp {
    include!(concat!(env!("OUT_DIR"), "/handrail_capnp.rs"));
}

pub mod config;
pub mod filters;
pub mod fusion;
#[cfg(feature = "gui")]
pub mod gui;
pub mod input;
pub mod ipc;
pub mod leap;
pub mod leap_calibration;
pub mod leap_replay;
pub mod leap_tracker;
pub mod myo_mapping;
pub mod myo_orientation;
pub mod output;
pub mod protocol;
pub mod spatial;
