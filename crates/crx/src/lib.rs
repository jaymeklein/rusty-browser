//! Chrome Web Store packages: store links, CRX3 parsing and signature checks, and safe
//! unpacking into the extensions folder.

pub mod crx3;
mod error;
mod id;
pub mod manifest;
mod proto;
pub mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod unpack;

pub use crx3::VerifiedCrx;
pub use error::CrxError;
pub use id::ExtensionId;
