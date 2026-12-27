//! Platform-independent browser controller and rules.
//!
//! Everything that decides what the user sees lives here, behind the [`ports`] traits, so it can
//! be tested without a window or a web engine.

pub mod bookmarks;
pub mod browser;
pub mod history;
pub mod internal;
pub mod ipc;
pub mod keys;
pub mod memory;
pub mod omnibox;
pub mod ports;
pub mod settings;
pub mod store;
pub mod tabs;

#[cfg(test)]
mod fakes;

pub use browser::{Action, AppEvent, Browser, EngineEvent, NEW_TAB_URL};
pub use ports::{Clock, Engine, Ports, Shell, Storage, TabView, ViewId, ViewKind};
