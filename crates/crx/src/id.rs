//! Chrome extension IDs: 32 letters `a`–`p`, the first 128 bits of a SHA-256 written in
//! nibbles.

use std::fmt;

use sha2::{Digest, Sha256};

use crate::CrxError;

/// A valid extension ID.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExtensionId(String);

impl ExtensionId {
    pub const LEN: usize = 32;

    /// A 32-letter ID made of `a`–`p` (EXT-02).
    pub fn parse(text: &str) -> Result<Self, CrxError> {
        if text.len() == Self::LEN && text.bytes().all(|b| (b'a'..=b'p').contains(&b)) {
            Ok(Self(text.to_owned()))
        } else {
            Err(CrxError::NotStoreInput)
        }
    }

    /// The ID Chrome derives from a public key: SHA-256 of its SubjectPublicKeyInfo DER, first
    /// 16 bytes, each nibble written as `a` + value.
    pub fn from_public_key(spki_der: &[u8]) -> Self {
        Self::from_raw(&Sha256::digest(spki_der)[..16])
    }

    /// The ID for 16 raw bytes, as a CRX's signed header stores it.
    pub fn from_raw(bytes: &[u8]) -> Self {
        let mut id = String::with_capacity(Self::LEN);
        for byte in bytes.iter().take(16) {
            id.push(char::from(b'a' + (byte >> 4)));
            id.push(char::from(b'a' + (byte & 0x0f)));
        }
        Self(id)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ExtensionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_02_accepts_32_letters_from_a_to_p() {
        let id = ExtensionId::parse("ddkjiahejlhfcafbddmgiahcphecmpfh").expect("valid");
        assert_eq!(id.as_str(), "ddkjiahejlhfcafbddmgiahcphecmpfh");
    }

    #[test]
    fn ext_03_rejects_other_text() {
        for bad in [
            "",
            "ddkjiahejlhfcafbddmgiahcphecmpf",
            "ddkjiahejlhfcafbddmgiahcphecmpfhh",
            "ddkjiahejlhfcafbddmgiahcphecmpfq",
            "DDKJIAHEJLHFCAFBDDMGIAHCPHECMPFH",
            "ddkjiahejlhfcafbddmgiahcphecmp1h",
        ] {
            assert_eq!(
                ExtensionId::parse(bad),
                Err(CrxError::NotStoreInput),
                "{bad}"
            );
        }
    }

    #[test]
    fn ext_07_derives_the_id_from_the_public_key_like_chrome() {
        // SHA-256("") starts e3b0c442 98fc1c14 9afbf4c8 996fb924.
        assert_eq!(
            ExtensionId::from_public_key(b"").as_str(),
            "odlameecjipmbmbejkplpemijjgpljce"
        );
        let raw = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0xff,
        ];
        assert_eq!(
            ExtensionId::from_raw(&raw).as_str(),
            "abcdefghijklmnopaaaaaaaaaaaaaapp"
        );
    }
}
