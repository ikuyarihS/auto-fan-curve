//! Auto Fan Curve: the control loop, the tray and the window.
#![cfg(windows)]
#![allow(clippy::new_without_default)]

pub mod app;
pub mod board;
pub mod ec;
pub mod engine;
pub mod fanwrite;
pub mod files;
pub mod hw;
pub mod json;
pub mod net;
pub mod razer;
pub mod update;
pub mod win;
