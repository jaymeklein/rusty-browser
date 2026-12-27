//! CRX3 packages: parsing the header and checking every signature (EXT-05, EXT-06, EXT-07).

use p256::ecdsa::signature::Verifier as _;
use rsa::pkcs8::DecodePublicKey as _;

use crate::proto::{self, Value};
use crate::{CrxError, ExtensionId};

const MAGIC: &[u8; 4] = b"Cr24";
const VERSION: u32 = 3;
/// Prefix of the signed message (Chromium `crx_verifier.cc`).
const SIGNATURE_CONTEXT: &[u8] = b"CRX3 SignedData\x00";

/// `CrxFileHeader` field numbers.
const RSA_PROOF: u64 = 2;
const ECDSA_PROOF: u64 = 3;
const SIGNED_HEADER_DATA: u64 = 10000;
/// `AsymmetricKeyProof` and `SignedData` field numbers.
const PROOF_KEY: u64 = 1;
const PROOF_SIGNATURE: u64 = 2;
const CRX_ID: u64 = 1;

/// The largest header accepted; real headers are a few kilobytes.
const MAX_HEADER: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    RsaSha256,
    EcdsaP256Sha256,
}

/// One signature with the key that made it.
#[derive(Debug, Clone, Copy)]
pub struct Proof<'a> {
    pub algorithm: Algorithm,
    /// SubjectPublicKeyInfo DER.
    pub public_key: &'a [u8],
    pub signature: &'a [u8],
}

/// A parsed, not yet verified package.
#[derive(Debug, Clone)]
pub struct Crx3<'a> {
    pub proofs: Vec<Proof<'a>>,
    pub signed_header_data: &'a [u8],
    /// The 16-byte ID in the signed header, if present.
    pub crx_id: Option<&'a [u8]>,
    pub archive: &'a [u8],
}

/// A package whose every proof verified and whose ID matches. Only [`verify`] makes one.
#[derive(Debug, Clone)]
pub struct VerifiedCrx<'a> {
    id: ExtensionId,
    developer_key: &'a [u8],
    archive: &'a [u8],
}

impl<'a> VerifiedCrx<'a> {
    pub fn id(&self) -> &ExtensionId {
        &self.id
    }

    /// The developer's public key (SPKI DER), whose hash is the ID; the manifest `"key"`
    /// (EXT-08).
    pub fn developer_key(&self) -> &'a [u8] {
        self.developer_key
    }

    /// The ZIP archive.
    pub fn archive(&self) -> &'a [u8] {
        self.archive
    }
}

/// Read a CRX3 file. Anything that is not `Cr24`, version 3, with a readable header is refused
/// (EXT-05).
pub fn parse(bytes: &[u8]) -> Result<Crx3<'_>, CrxError> {
    if bytes.get(..4) != Some(MAGIC.as_slice()) || read_u32(bytes, 4) != Some(VERSION) {
        return Err(CrxError::NotCrx3);
    }
    let header_len = read_u32(bytes, 8).ok_or(CrxError::NotCrx3)? as usize;
    if header_len > MAX_HEADER {
        return Err(CrxError::NotCrx3);
    }
    let header = bytes.get(12..12 + header_len).ok_or(CrxError::NotCrx3)?;
    let archive = &bytes[12 + header_len..];
    let mut proofs = Vec::new();
    let mut signed_header_data: Option<&[u8]> = None;
    for (number, value) in proto::fields(header).ok_or(CrxError::NotCrx3)? {
        match (number, value) {
            (RSA_PROOF, Value::Bytes(b)) => proofs.push(proof(Algorithm::RsaSha256, b)?),
            (ECDSA_PROOF, Value::Bytes(b)) => proofs.push(proof(Algorithm::EcdsaP256Sha256, b)?),
            (SIGNED_HEADER_DATA, Value::Bytes(b)) => signed_header_data = Some(b),
            _ => {}
        }
    }
    let signed_header_data = signed_header_data.unwrap_or_default();
    let mut crx_id = None;
    for (number, value) in proto::fields(signed_header_data).ok_or(CrxError::NotCrx3)? {
        if let (CRX_ID, Value::Bytes(b)) = (number, value) {
            crx_id = Some(b);
        }
    }
    Ok(Crx3 {
        proofs,
        signed_header_data,
        crx_id,
        archive,
    })
}

fn proof(algorithm: Algorithm, bytes: &[u8]) -> Result<Proof<'_>, CrxError> {
    let mut public_key = None;
    let mut signature = None;
    for (number, value) in proto::fields(bytes).ok_or(CrxError::NotCrx3)? {
        match (number, value) {
            (PROOF_KEY, Value::Bytes(b)) => public_key = Some(b),
            (PROOF_SIGNATURE, Value::Bytes(b)) => signature = Some(b),
            _ => {}
        }
    }
    Ok(Proof {
        algorithm,
        public_key: public_key.unwrap_or_default(),
        signature: signature.unwrap_or_default(),
    })
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The bytes every proof signs: context, header length, signed header, archive.
pub fn signed_message(signed_header_data: &[u8], archive: &[u8]) -> Vec<u8> {
    let mut message =
        Vec::with_capacity(SIGNATURE_CONTEXT.len() + 4 + signed_header_data.len() + archive.len());
    message.extend_from_slice(SIGNATURE_CONTEXT);
    message.extend_from_slice(&(signed_header_data.len() as u32).to_le_bytes());
    message.extend_from_slice(signed_header_data);
    message.extend_from_slice(archive);
    message
}

/// Check the package against the ID that was asked for. Every proof must verify (EXT-06), the
/// signed header must name `expected`, and one proof key must derive it (EXT-07).
pub fn verify<'a>(crx: Crx3<'a>, expected: &ExtensionId) -> Result<VerifiedCrx<'a>, CrxError> {
    if crx.proofs.is_empty() {
        return Err(CrxError::Signature);
    }
    let message = signed_message(crx.signed_header_data, crx.archive);
    for proof in &crx.proofs {
        let ok = match proof.algorithm {
            Algorithm::RsaSha256 => verify_rsa(proof, &message),
            Algorithm::EcdsaP256Sha256 => verify_ecdsa(proof, &message),
        };
        if !ok {
            return Err(CrxError::Signature);
        }
    }
    let header_id = crx.crx_id.map(ExtensionId::from_raw);
    if crx.crx_id.is_none_or(|raw| raw.len() != 16) || header_id.as_ref() != Some(expected) {
        return Err(CrxError::IdMismatch);
    }
    let developer = crx
        .proofs
        .iter()
        .find(|p| ExtensionId::from_public_key(p.public_key) == *expected)
        .ok_or(CrxError::IdMismatch)?;
    Ok(VerifiedCrx {
        id: expected.clone(),
        developer_key: developer.public_key,
        archive: crx.archive,
    })
}

fn verify_rsa(proof: &Proof<'_>, message: &[u8]) -> bool {
    let Ok(key) = rsa::PublicKey::from_public_key_der(proof.public_key) else {
        return false;
    };
    let Ok(signature) = rsa::pkcs1v15::Signature::try_from(proof.signature) else {
        return false;
    };
    rsa::pkcs1v15::VerifyingKey::<rsa::sha2::Sha256>::new(key)
        .verify(message, &signature)
        .is_ok()
}

fn verify_ecdsa(proof: &Proof<'_>, message: &[u8]) -> bool {
    let Ok(key) = p256::ecdsa::VerifyingKey::from_public_key_der(proof.public_key) else {
        return false;
    };
    let Ok(signature) = p256::ecdsa::Signature::from_der(proof.signature) else {
        return false;
    };
    key.verify(message, &signature).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Package, Signer};

    fn ids() -> (ExtensionId, ExtensionId) {
        let dev = ExtensionId::from_public_key(&Signer::developer().public_key());
        let other = ExtensionId::from_public_key(&Signer::publisher().public_key());
        (dev, other)
    }

    #[test]
    fn ext_05_refuses_files_that_are_not_crx3() {
        let good = Package::new().build();
        for bad in [
            b"PK\x03\x04 a zip file".to_vec(),
            b"Cr24\x02\x00\x00\x00rest".to_vec(),
            b"Cr2".to_vec(),
            Vec::new(),
            [&good[..12], b"\x01"].concat(),
        ] {
            assert!(
                matches!(parse(&bad), Err(CrxError::NotCrx3)),
                "{:?}",
                &bad[..bad.len().min(8)]
            );
        }
        assert_eq!(
            CrxError::NotCrx3.to_string(),
            "Not a valid extension package (CRX3 required)"
        );
    }

    #[test]
    fn ext_06_a_correctly_signed_package_verifies_with_rsa_and_ecdsa_proofs() {
        let (dev, _) = ids();
        let bytes = Package::new().build();
        let crx = parse(&bytes).expect("parse");
        assert_eq!(crx.proofs.len(), 3);
        let verified = verify(crx, &dev).expect("verify");
        assert_eq!(verified.id(), &dev);
        assert_eq!(
            verified.developer_key(),
            Signer::developer().public_key().as_slice()
        );
    }

    #[test]
    fn ext_06_one_flipped_archive_byte_fails_the_signature_check() {
        let (dev, _) = ids();
        let mut bytes = Package::new().build();
        let last = bytes.len() - 30;
        bytes[last] ^= 0x01;
        assert_eq!(
            verify(parse(&bytes).expect("parse"), &dev).map(|_| ()),
            Err(CrxError::Signature)
        );
        assert_eq!(CrxError::Signature.to_string(), "Signature check failed");
    }

    #[test]
    fn ext_06_any_failing_proof_refuses_the_package() {
        let (dev, _) = ids();
        for broken in [Signer::developer(), Signer::publisher(), Signer::ecdsa()] {
            let bytes = Package::new().corrupt_signature_of(broken).build();
            assert_eq!(
                verify(parse(&bytes).expect("parse"), &dev).map(|_| ()),
                Err(CrxError::Signature)
            );
        }
        let unsigned = Package::new().signers(vec![]).build();
        assert_eq!(
            verify(parse(&unsigned).expect("parse"), &dev).map(|_| ()),
            Err(CrxError::Signature)
        );
    }

    #[test]
    fn ext_06_a_tampered_signed_header_fails() {
        let (dev, other) = ids();
        let bytes = Package::new()
            .header_id_override(other)
            .sign_over_original_header()
            .build();
        assert_eq!(
            verify(parse(&bytes).expect("parse"), &dev).map(|_| ()),
            Err(CrxError::Signature)
        );
    }

    #[test]
    fn ext_07_the_requested_id_must_match_the_signing_key_and_header() {
        let (dev, other) = ids();
        let bytes = Package::new().build();
        assert_eq!(
            verify(parse(&bytes).expect("parse"), &other).map(|_| ()),
            Err(CrxError::IdMismatch)
        );
        // A validly signed header that names another ID.
        let lying = Package::new().header_id_override(other.clone()).build();
        assert_eq!(
            verify(parse(&lying).expect("parse"), &dev).map(|_| ()),
            Err(CrxError::IdMismatch)
        );
        // Header and request agree, but no proof key derives that ID.
        let stranger = ExtensionId::from_raw(&[7; 16]);
        let keyless = Package::new().header_id_override(stranger.clone()).build();
        assert_eq!(
            verify(parse(&keyless).expect("parse"), &stranger).map(|_| ()),
            Err(CrxError::IdMismatch)
        );
        let no_id = Package::new().no_header_id().build();
        assert_eq!(
            verify(parse(&no_id).expect("parse"), &dev).map(|_| ()),
            Err(CrxError::IdMismatch)
        );
        assert_eq!(
            CrxError::IdMismatch.to_string(),
            "Extension ID does not match its signing key"
        );
    }
}
