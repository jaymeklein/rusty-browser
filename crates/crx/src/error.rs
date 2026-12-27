//! Every way an install can be refused, with the message the user sees.

/// Why a package or store input was refused. `Display` is the exact text the user sees.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CrxError {
    /// EXT-03.
    #[error("Not a Chrome Web Store extension link or ID")]
    NotStoreInput,
    /// EXT-05.
    #[error("Not a valid extension package (CRX3 required)")]
    NotCrx3,
    /// EXT-06.
    #[error("Signature check failed")]
    Signature,
    /// EXT-07.
    #[error("Extension ID does not match its signing key")]
    IdMismatch,
    /// EXT-09.
    #[error("Unsafe extension archive")]
    UnsafeArchive,
    #[error("The extension has no readable manifest.json")]
    Manifest,
    #[error("Could not write the extension: {0}")]
    Io(String),
}

impl From<std::io::Error> for CrxError {
    fn from(e: std::io::Error) -> Self {
        CrxError::Io(e.to_string())
    }
}
