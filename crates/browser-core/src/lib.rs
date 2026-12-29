//! Platform-independent browser controller and rules.
//!
//! Everything that decides what the user sees lives here, behind the [`ports`] traits, so it can
//! be tested without a window or a web engine.

pub mod adblock;
pub mod adnauseam;
pub mod bookmarks;
pub mod browser;
pub mod companion;
pub mod extensions;
pub mod filters;
pub mod history;
pub mod install;
pub mod internal;
pub mod ipc;
pub mod keys;
pub mod memory;
pub mod noise;
pub mod omnibox;
pub mod ports;
pub mod settings;
pub mod stats;
pub mod store;
pub mod tabs;
pub mod ubo;

#[cfg(test)]
mod fakes;

pub use browser::{Action, AppEvent, Browser, EngineEvent, JobResult, NEW_TAB_URL};
pub use ports::{
    Clock, Engine, Jobs, MenuAt, MenuItem, Ports, ProfileOps, Shell, Storage, TabView, ViewId,
    ViewKind,
};
