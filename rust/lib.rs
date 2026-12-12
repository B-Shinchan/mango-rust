//! Core library modules for the Mango Wayland compositor port and companion tools.

pub mod backend;
pub mod cli;
pub mod common;
pub mod config;
pub mod desktop;
pub(crate) mod dispatch;
pub mod input;
pub mod ipc;
mod keyboard_focus;
mod layer_shell;
pub mod layout;
pub mod nested;
mod output_navigation;
pub mod protocols;
pub(crate) mod render;
pub mod tags;
mod window_state;
mod x11;
