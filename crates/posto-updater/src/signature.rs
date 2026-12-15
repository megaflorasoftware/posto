//! Minisign verification, in the encoding tauri-cli and tauri-plugin-updater
//! use: the public key and each signature file are base64 encoded text.

use std::{fs::File, io::Read, path::Path};

use base64::Engine;
use minisign_verify::{PublicKey, Signature};

use crate::{Error, Result};

/// A decoded key and signature, checked against each other before any
/// download starts.
pub struct Checked {
    key: PublicKey,
    signature: Signature,
}

impl Checked {
    /// Fails early when the signature was made with a different key, so a
    /// mismatched feed costs no download.
    pub fn new(pubkey: &str, signature: &str) -> Result<Self> {
        let key = PublicKey::decode(&decode_text(pubkey, "public key")?)
            .map_err(|e| Error::Signature(format!("the public key is not valid: {e}")))?;
        let signature = Signature::decode(&decode_text(signature, "signature")?)
            .map_err(|e| Error::Signature(format!("the signature is not valid: {e}")))?;
        match key.verify_stream(&signature) {
            Ok(_) | Err(minisign_verify::Error::UnsupportedLegacyMode) => {}
            Err(e) => return Err(Error::Signature(e.to_string())),
        }
        Ok(Checked { key, signature })
    }

    /// The `version:` field tauri-cli (and posto-bundler) put in the trusted
    /// comment. The trusted comment is covered by the signature, so a match
    /// means the file was signed for that release. Older signatures may not
    /// have it.
    pub fn signed_version(&self) -> Option<&str> {
        self.signature
            .trusted_comment()
            .split('\t')
            .find_map(|field| field.strip_prefix("version:"))
    }

    /// Verifies a downloaded file. Prehashed signatures (all tauri-cli and
    /// minisign 0.7+ make) are checked in chunks; legacy ones need the
    /// whole file in memory, as the plugin does.
    pub fn verify_file(&self, path: &Path) -> Result<()> {
        let mut file = File::open(path)?;
        let invalid = |e: minisign_verify::Error| Error::Signature(e.to_string());
        match self.key.verify_stream(&self.signature) {
            Ok(mut stream) => {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = file.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    stream.update(&buf[..n]);
                }
                stream.finalize().map_err(invalid)
            }
            Err(minisign_verify::Error::UnsupportedLegacyMode) => {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)?;
                self.key
                    .verify(&bytes, &self.signature, true)
                    .map_err(invalid)
            }
            Err(e) => Err(invalid(e)),
        }
    }
}

/// Verifies `path` against a base64 signature and public key, the way the
/// release tools check every file before they publish a feed naming it.
/// Returns the version the file was signed for, when the signature says.
pub fn verify_file(path: &Path, signature: &str, pubkey: &str) -> Result<Option<String>> {
    let checked = Checked::new(pubkey, signature)?;
    checked.verify_file(path)?;
    Ok(checked.signed_version().map(str::to_string))
}

fn decode_text(base64_text: &str, what: &str) -> Result<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64_text.trim())
        .map_err(|_| Error::Signature(format!("the {what} is not base64")))?;
    String::from_utf8(bytes).map_err(|_| Error::Signature(format!("the {what} is not text")))
}
