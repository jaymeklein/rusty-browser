//! Builds signed CRX3 packages from throwaway test keys, for this crate's tests and the app's
//! end-to-end install test. Never used to sign anything real.

use std::io::{Cursor, Write};

use p256::pkcs8::DecodePrivateKey as _;
use rsa::pkcs8::EncodePublicKey as _;
use rsa::signature::{SignatureEncoding as _, Signer as _};

use crate::proto;
use crate::{ExtensionId, crx3};

const RSA_DEVELOPER: &[u8] = include_bytes!("../tests/fixtures/rsa-developer.pk8");
const RSA_PUBLISHER: &[u8] = include_bytes!("../tests/fixtures/rsa-publisher.pk8");
const EC_P256: &[u8] = include_bytes!("../tests/fixtures/ec-p256.pk8");

/// One of the three test keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signer {
    /// The developer key; its hash is the package's ID.
    Developer,
    /// A second RSA key, like the store's publisher proof.
    Publisher,
    /// A P-256 key.
    Ecdsa,
}

impl Signer {
    pub fn developer() -> Self {
        Signer::Developer
    }
    pub fn publisher() -> Self {
        Signer::Publisher
    }
    pub fn ecdsa() -> Self {
        Signer::Ecdsa
    }

    /// The public key as SubjectPublicKeyInfo DER.
    pub fn public_key(self) -> Vec<u8> {
        match self {
            Signer::Developer | Signer::Publisher => rsa_key(self)
                .to_public_key()
                .to_public_key_der()
                .expect("encode")
                .into_vec(),
            Signer::Ecdsa => ec_key()
                .verifying_key()
                .to_public_key_der()
                .expect("encode")
                .into_vec(),
        }
    }

    fn sign(self, message: &[u8]) -> Vec<u8> {
        match self {
            Signer::Developer | Signer::Publisher => {
                let key = rsa::pkcs1v15::SigningKey::<rsa::sha2::Sha256>::new(rsa_key(self));
                key.sign(message).to_vec()
            }
            Signer::Ecdsa => {
                let signature: p256::ecdsa::Signature = ec_key().sign(message);
                signature.to_der().to_vec()
            }
        }
    }

    fn header_field(self) -> u64 {
        match self {
            Signer::Developer | Signer::Publisher => 2,
            Signer::Ecdsa => 3,
        }
    }
}

fn rsa_key(signer: Signer) -> rsa::PrivateKey {
    let der = if signer == Signer::Developer {
        RSA_DEVELOPER
    } else {
        RSA_PUBLISHER
    };
    rsa::PrivateKey::from_pkcs8_der(der).expect("test RSA key")
}

fn ec_key() -> p256::ecdsa::SigningKey {
    p256::ecdsa::SigningKey::from_pkcs8_der(EC_P256).expect("test P-256 key")
}

/// The ID of packages signed by [`Signer::Developer`].
pub fn developer_id() -> ExtensionId {
    ExtensionId::from_public_key(&Signer::developer().public_key())
}

/// A release zip as GitHub-hosted extensions ship it: one top folder `root` holding a small MV2
/// extension at `version`, with the developer test key in its manifest when `key` is set.
pub fn release_zip(root: &str, version: &str, key: bool) -> Vec<u8> {
    use base64::Engine as _;
    let mut manifest = serde_json::json!({
        "manifest_version": 2,
        "name": "Release Test",
        "version": version,
        "background": { "page": "background.html", "persistent": true },
        "browser_action": { "default_popup": "menu.html" },
        "permissions": ["storage"]
    });
    if key {
        manifest["key"] = base64::engine::general_purpose::STANDARD
            .encode(Signer::developer().public_key())
            .into();
    }
    Package::new()
        .entries(vec![
            Entry::Dir(format!("{root}/")),
            Entry::File(
                format!("{root}/manifest.json"),
                serde_json::to_vec_pretty(&manifest).expect("manifest"),
            ),
            Entry::File(
                format!("{root}/background.html"),
                b"<!doctype html><title>bg</title>".to_vec(),
            ),
            Entry::File(
                format!("{root}/menu.html"),
                b"<!doctype html><title>Release Test</title>".to_vec(),
            ),
            Entry::File(format!("{root}/_metadata/x.json"), b"[]".to_vec()),
        ])
        .archive()
}

/// An archive entry.
#[derive(Debug, Clone)]
pub enum Entry {
    File(String, Vec<u8>),
    Dir(String),
    Symlink(String, String),
}

/// A CRX3 package under construction.
#[derive(Debug, Clone)]
pub struct Package {
    entries: Vec<Entry>,
    signers: Vec<Signer>,
    corrupt: Option<Signer>,
    header_id: Option<ExtensionId>,
    sign_over_original: bool,
}

impl Default for Package {
    fn default() -> Self {
        Self::new()
    }
}

impl Package {
    /// A small valid MV3 extension with a `_metadata` folder, signed by all three keys.
    pub fn new() -> Self {
        let manifest = r#"{
  "manifest_version": 3,
  "name": "Test Extension",
  "version": "1.2.3",
  "action": { "default_popup": "popup.html" },
  "background": { "service_worker": "background.js" }
}"#;
        Self {
            entries: vec![
                Entry::File("manifest.json".into(), manifest.as_bytes().to_vec()),
                Entry::File("background.js".into(), b"// test\n".to_vec()),
                Entry::File(
                    "popup.html".into(),
                    b"<!doctype html><title>Popup</title>".to_vec(),
                ),
                Entry::Dir("_metadata/".into()),
                Entry::File("_metadata/verified_contents.json".into(), b"[]".to_vec()),
            ],
            signers: vec![Signer::Developer, Signer::Publisher, Signer::Ecdsa],
            corrupt: None,
            header_id: Some(developer_id()),
            sign_over_original: false,
        }
    }

    /// Replace the archive's entries.
    pub fn entries(mut self, entries: Vec<Entry>) -> Self {
        self.entries = entries;
        self
    }

    /// Replace one file's content, or add it.
    pub fn file(mut self, name: &str, content: &[u8]) -> Self {
        self.entries
            .retain(|e| !matches!(e, Entry::File(n, _) if n == name));
        self.entries
            .push(Entry::File(name.into(), content.to_vec()));
        self
    }

    pub fn signers(mut self, signers: Vec<Signer>) -> Self {
        self.signers = signers;
        self
    }

    /// Flip a byte in this signer's signature.
    pub fn corrupt_signature_of(mut self, signer: Signer) -> Self {
        self.corrupt = Some(signer);
        self
    }

    /// Name another ID in the signed header.
    pub fn header_id_override(mut self, id: ExtensionId) -> Self {
        self.header_id = Some(id);
        self
    }

    pub fn no_header_id(mut self) -> Self {
        self.header_id = None;
        self
    }

    /// Sign the developer's real header, then swap in the overridden one (a tampered header).
    pub fn sign_over_original_header(mut self) -> Self {
        self.sign_over_original = true;
        self
    }

    pub fn archive(&self) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for entry in &self.entries {
            match entry {
                Entry::File(name, content) => {
                    zip.start_file(name.as_str(), options).expect("start file");
                    zip.write_all(content).expect("write file");
                }
                Entry::Dir(name) => zip.add_directory(name.as_str(), options).expect("dir"),
                Entry::Symlink(name, target) => zip
                    .add_symlink(name.as_str(), target.as_str(), options)
                    .expect("symlink"),
            }
        }
        zip.finish().expect("finish zip").into_inner()
    }

    pub fn build(&self) -> Vec<u8> {
        let archive = self.archive();
        let signed_header = |id: &Option<ExtensionId>| {
            let mut data = Vec::new();
            if let Some(id) = id {
                proto::put_bytes(&mut data, 1, &raw_id(id));
            }
            data
        };
        let signed = signed_header(&self.header_id);
        let signed_for_proofs = if self.sign_over_original {
            signed_header(&Some(developer_id()))
        } else {
            signed.clone()
        };
        let message = crx3::signed_message(&signed_for_proofs, &archive);
        let mut header = Vec::new();
        for &signer in &self.signers {
            let mut signature = signer.sign(&message);
            if self.corrupt == Some(signer) {
                let mid = signature.len() / 2;
                signature[mid] ^= 0x01;
            }
            let mut proof = Vec::new();
            proto::put_bytes(&mut proof, 1, &signer.public_key());
            proto::put_bytes(&mut proof, 2, &signature);
            proto::put_bytes(&mut header, signer.header_field(), &proof);
        }
        proto::put_bytes(&mut header, 10000, &signed);
        let mut out = Vec::new();
        out.extend_from_slice(b"Cr24");
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(header.len() as u32).to_le_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(&archive);
        out
    }
}

/// The 16 raw bytes of an ID.
fn raw_id(id: &ExtensionId) -> Vec<u8> {
    id.as_str()
        .as_bytes()
        .chunks(2)
        .map(|pair| ((pair[0] - b'a') << 4) | (pair[1] - b'a'))
        .collect()
}
