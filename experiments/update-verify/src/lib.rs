//! Byte-only verifier shared by the updater and its isolated tests.
use ring::{digest, signature};
use serde::Deserialize;
use time::{Date, Month};

pub const MAX_MANIFEST: usize = 16 * 1024;
const MAX_PAYLOAD: usize = 64 * 1024 * 1024;
const ASSET: &str = "MPEI-Lite-Win.exe";
const PLATFORM: &str = "windows-x64";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyError {
    ManifestSize,
    UntrustedSignature,
    MalformedManifest,
    UnsupportedSchema,
    WrongAsset,
    InvalidVersion,
    NotNewer,
    InvalidCommit,
    InvalidDigest,
    PayloadSize,
    WrongDigest,
}

#[derive(Debug, PartialEq, Eq)]
pub struct VerifiedUpdate {
    version: String,
    commit: [u8; 20],
}

#[derive(Debug)]
pub struct VerifiedManifest {
    update: VerifiedUpdate,
    size: usize,
    digest: [u8; 32],
}

impl VerifiedManifest {
    pub fn version(&self) -> &str {
        self.update.version()
    }

    pub const fn payload_size(&self) -> usize {
        self.size
    }

    pub fn verify_payload(&self, payload: &[u8]) -> Result<(), VerifyError> {
        if payload.len() != self.size {
            return Err(VerifyError::PayloadSize);
        }
        if digest::digest(&digest::SHA256, payload).as_ref() != self.digest {
            return Err(VerifyError::WrongDigest);
        }
        Ok(())
    }
}

impl VerifiedUpdate {
    pub fn version(&self) -> &str {
        &self.version
    }

    pub const fn commit(&self) -> &[u8; 20] {
        &self.commit
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    version: String,
    commit: String,
    asset: String,
    platform: String,
    size: u64,
    sha256: String,
}

/// Authenticate the exact bytes with an independently supplied trusted key.
/// Only then parse, validate candidate identity and compare the payload digest.
/// The caller provides bounded bytes; this has no network or filesystem I/O.
/// Success certifies these bytes only, not future contents of a mutable path.
pub fn verify_candidate(
    installed_version: &str,
    trusted_public_key: &[u8],
    manifest_bytes: &[u8],
    detached_signature: &[u8],
    payload: &[u8],
) -> Result<VerifiedUpdate, VerifyError> {
    let offer = verify_manifest(
        installed_version,
        trusted_public_key,
        manifest_bytes,
        detached_signature,
    )?;
    offer.verify_payload(payload)?;
    Ok(offer.update)
}

/// Reject bad signatures, unrelated assets and stale versions before asking
/// the network for an executable. A signed size bounds the download.
pub fn verify_manifest(
    installed_version: &str,
    trusted_public_key: &[u8],
    manifest_bytes: &[u8],
    detached_signature: &[u8],
) -> Result<VerifiedManifest, VerifyError> {
    if manifest_bytes.is_empty() || manifest_bytes.len() > MAX_MANIFEST {
        return Err(VerifyError::ManifestSize);
    }
    if trusted_public_key.len() != 32 || detached_signature.len() != 64 {
        return Err(VerifyError::UntrustedSignature);
    }
    signature::UnparsedPublicKey::new(&signature::ED25519, trusted_public_key)
        .verify(manifest_bytes, detached_signature)
        .map_err(|_| VerifyError::UntrustedSignature)?;
    let manifest: Manifest =
        serde_json::from_slice(manifest_bytes).map_err(|_| VerifyError::MalformedManifest)?;
    if manifest.schema != 1 {
        return Err(VerifyError::UnsupportedSchema);
    }
    if manifest.asset != ASSET || manifest.platform != PLATFORM {
        return Err(VerifyError::WrongAsset);
    }
    let installed = version(installed_version).ok_or(VerifyError::InvalidVersion)?;
    let candidate = version(&manifest.version).ok_or(VerifyError::InvalidVersion)?;
    if candidate <= installed {
        return Err(VerifyError::NotNewer);
    }
    let commit = hex::<20>(&manifest.commit).ok_or(VerifyError::InvalidCommit)?;
    let expected = hex::<32>(&manifest.sha256).ok_or(VerifyError::InvalidDigest)?;
    if manifest.size == 0 || manifest.size > MAX_PAYLOAD as u64 {
        return Err(VerifyError::PayloadSize);
    }
    Ok(VerifiedManifest {
        update: VerifiedUpdate {
            version: manifest.version,
            commit,
        },
        size: manifest.size as usize,
        digest: expected,
    })
}

fn version(value: &str) -> Option<(Date, u64)> {
    let (year, month, day, sequence) = {
        let mut split = value.splitn(4, '.');
        (split.next()?, split.next()?, split.next()?, split.next()?)
    };
    if year.len() != 4
        || month.len() != 2
        || day.len() != 2
        || sequence.is_empty()
        || sequence.len() > 19
        || sequence.starts_with('0')
        || [year, month, day, sequence]
            .iter()
            .any(|part| !part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    let year = year.parse().ok()?;
    if year == 0 {
        return None;
    }
    let date = Date::from_calendar_date(
        year,
        Month::try_from(month.parse::<u8>().ok()?).ok()?,
        day.parse().ok()?,
    )
    .ok()?;
    Some((date, sequence.parse().ok()?))
}

fn hex<const N: usize>(value: &str) -> Option<[u8; N]> {
    if value.len() != N * 2 {
        return None;
    }
    let nibble = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    let mut output = [0; N];
    for (out, pair) in output.iter_mut().zip(value.as_bytes().as_chunks::<2>().0) {
        *out = nibble(pair[0])? * 16 + nibble(pair[1])?;
    }
    Some(output)
}

pub mod consent;
pub mod recovery;
pub mod worker;
