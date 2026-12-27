//! Rusty Browser application library: the Win32 shell and the WebView2 engine adapter.

pub mod paths;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod engine;
#[cfg(windows)]
pub mod events;
#[cfg(windows)]
pub mod win;
