//! Rusty Browser application library: the Win32 shell and the WebView2 engine adapter.

pub mod helper;
pub mod log;
pub mod net;
pub mod pages;
pub mod paths;
pub mod proxy;
pub mod storage;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod clicker;
#[cfg(windows)]
pub mod engine;
#[cfg(windows)]
pub mod events;
#[cfg(windows)]
pub mod jobs;
#[cfg(windows)]
pub mod noise_server;
#[cfg(windows)]
pub mod win;
