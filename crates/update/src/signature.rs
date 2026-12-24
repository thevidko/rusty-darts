//! Minisign verification of update files and the trusted-comment format.
//!
//! Every update file `F` is published with `F.minisig`, made by the
//! maintainer's secret key (`cargo xtask sign-release`). The signature's
//! trusted comment is part of what is signed, and must read exactly
//!
//! ```text
//! rusty-darts <version> <platform> <file name>
//! ```
//!
//! for example `rusty-darts 0.2.0 windows-x86_64
//! rusty-darts-0.2.0-windows-x86_64-setup.exe`. So a validly signed file
//! cannot be replayed as another version (a downgrade), for another
//! platform, or under another name.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use minisign_verify::{PublicKey, Signature};
use semver::Version;

use crate::Platform;

/// The first word of every trusted comment.
pub const COMMENT_PRODUCT: &str = "rusty-darts";

/// The trusted comment for a file. `xtask sign-release` writes exactly this.
pub fn trusted_comment(version: &Version, platform: Platform, file_name: &str) -> String {
    format!(
        "{COMMENT_PRODUCT} {version} {} {file_name}",
        platform.token()
    )
}

/// What a signature must vouch for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expected<'a> {
    pub version: &'a Version,
    pub platform: Platform,
    pub file_name: &'a str,
}

/// Why a file was rejected. The messages are meant for the user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VerifyError {
    #[error("the signature file is damaged or not a minisign signature")]
    BadSignatureFile,
    #[error("the file was signed with a different key than the one this app trusts")]
    WrongKey,
    #[error("the signature does not match the file: it was changed or damaged")]
    InvalidSignature,
    #[error("the signature uses an unsupported format ({0})")]
    Unsupported(String),
    #[error("the signed description is not in the expected format: {0:?}")]
    MalformedComment(String),
    #[error("the signature is for version {got}, not {expected}")]
    WrongVersion { expected: String, got: String },
    #[error("the signature is for {got}, not {expected}")]
    WrongPlatform { expected: String, got: String },
    #[error("the signature is for the file {got:?}, not {expected:?}")]
    WrongFile { expected: String, got: String },
    #[error("cannot read {0}")]
    Io(String),
}

/// Parses an embedded public key: the base64 line of a `minisign.pub`.
pub fn parse_public_key(base64: &str) -> Option<PublicKey> {
    PublicKey::from_base64(base64.trim()).ok()
}

/// Checks `file` against the signature text and the expected trusted
/// comment. The file is streamed, so large installers are fine.
pub fn verify_file(
    key: &PublicKey,
    file: &Path,
    signature: &str,
    expected: &Expected<'_>,
) -> Result<(), VerifyError> {
    let sig = Signature::decode(signature).map_err(|_| VerifyError::BadSignatureFile)?;
    let mut verifier = key.verify_stream(&sig).map_err(map_err)?;
    let io = |e: io::Error| VerifyError::Io(format!("{}: {e}", file.display()));
    let mut f = File::open(file).map_err(io)?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => verifier.update(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(io(e)),
        }
    }
    verifier.finalize().map_err(map_err)?;
    // Only now is the comment authenticated.
    check_comment(sig.trusted_comment(), expected)
}

fn map_err(e: minisign_verify::Error) -> VerifyError {
    use minisign_verify::Error as E;
    match e {
        E::InvalidEncoding => VerifyError::BadSignatureFile,
        E::InvalidSignature => VerifyError::InvalidSignature,
        E::UnexpectedKeyId => VerifyError::WrongKey,
        E::IoError(e) => VerifyError::Io(e.to_string()),
        // A legacy (not pre-hashed) signature, or a key/signature
        // algorithm mismatch.
        other => VerifyError::Unsupported(other.to_string()),
    }
}

/// Checks a trusted comment against what is expected.
pub fn check_comment(comment: &str, expected: &Expected<'_>) -> Result<(), VerifyError> {
    let malformed = || VerifyError::MalformedComment(comment.to_owned());
    let parts: Vec<&str> = comment.split(' ').collect();
    let [product, version, platform, file] = parts[..] else {
        return Err(malformed());
    };
    if product != COMMENT_PRODUCT {
        return Err(malformed());
    }
    let got = Version::parse(version).map_err(|_| malformed())?;
    if &got != expected.version {
        return Err(VerifyError::WrongVersion {
            expected: expected.version.to_string(),
            got: got.to_string(),
        });
    }
    if platform != expected.platform.token() {
        return Err(VerifyError::WrongPlatform {
            expected: expected.platform.token().to_owned(),
            got: platform.to_owned(),
        });
    }
    if file != expected.file_name {
        return Err(VerifyError::WrongFile {
            expected: expected.file_name.to_owned(),
            got: file.to_owned(),
        });
    }
    Ok(())
}
