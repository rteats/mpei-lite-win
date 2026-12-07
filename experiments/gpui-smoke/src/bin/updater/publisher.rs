//! Offline fixture publisher. Only a separate, one-shot child holds a keypair.
//! The private key stays in memory; no environment variable, file or wire field
//! carries it. This trusted local bootstrap is not a production trust store.
use super::specimen::{NEW, NEW_BYTES};
use mpei_update_verify_proof::consent::RawOffer;
use ring::{
    digest, rand,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::{
    fmt::Write as _,
    io::{self, Write as _},
    process::Command,
};

pub const CHILD_MODE: &str = "--publish-offline-fixture";
const MAX_MANIFEST: usize = 16 * 1024;
const MAX_PAYLOAD: usize = 1024 * 1024;
const MAX_SIGNATURE: usize = 64;

#[derive(Clone, Copy)]
pub enum Case {
    Signed,
    Unsigned,
    Unavailable,
    FailedRelaunch,
    Tampered,
    WrongKey,
}

impl Case {
    pub fn parse(arg: &str) -> Option<Self> {
        Some(match arg {
            "--signed" => Self::Signed,
            "--unsigned" => Self::Unsigned,
            "--none" => Self::Unavailable,
            "--failed-relaunch" => Self::FailedRelaunch,
            "--tampered" => Self::Tampered,
            "--wrong-key" => Self::WrongKey,
            _ => return None,
        })
    }

    fn arg(self) -> &'static str {
        match self {
            Self::Signed => "--signed",
            Self::Unsigned => "--unsigned",
            Self::Unavailable => "--none",
            Self::FailedRelaunch => "--failed-relaunch",
            Self::Tampered => "--tampered",
            Self::WrongKey => "--wrong-key",
        }
    }

    pub fn fail_launch(self) -> bool {
        matches!(self, Self::FailedRelaunch)
    }
}

pub struct Bundle {
    trusted_key: [u8; 32],
    offer: Option<RawOffer>,
}

impl Bundle {
    pub fn load(case: Case) -> io::Result<Self> {
        // Only re-enter our own compiled fixture executable. Never accept a
        // publisher path or command from the bundle or UI.
        let output = Command::new(std::env::current_exe()?)
            .args([CHILD_MODE, case.arg()])
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other("offline fixture publisher failed"));
        }
        let trusted_key = output.stderr.try_into().map_err(|_| invalid())?;
        let offer = decode(&output.stdout)?;
        Ok(Self { trusted_key, offer })
    }

    pub fn trusted_key(&self) -> [u8; 32] {
        self.trusted_key
    }

    pub fn offer(&self) -> Option<RawOffer> {
        self.offer.as_ref().map(|offer| RawOffer {
            manifest: offer.manifest.clone(),
            signature: offer.signature.clone(),
            payload: offer.payload.clone(),
        })
    }
}

/// Called only in the publisher entry point, before initialization of any UI.
/// Stderr carries the independent public trust bootstrap; stdout is the
/// bounded release bundle. Neither stream ever contains private key material.
pub fn publish(case: Case) -> io::Result<()> {
    let trusted = ephemeral_key()?;
    io::stderr()
        .lock()
        .write_all(trusted.public_key().as_ref())?;
    if matches!(case, Case::Unavailable) {
        return Ok(());
    }

    let mut hash = String::new();
    for byte in digest::digest(&digest::SHA256, NEW_BYTES).as_ref() {
        write!(hash, "{byte:02x}").expect("write fixture digest");
    }
    let manifest = format!(
        r#"{{"schema":1,"version":"{NEW}","commit":"0123456789012345678901234567890123456789","asset":"MPEI-Lite-Win.exe","platform":"windows-x64","size":{},"sha256":"{hash}"}}"#,
        NEW_BYTES.len()
    )
    .into_bytes();
    let signature = match case {
        Case::Unsigned => Vec::new(),
        Case::WrongKey => ephemeral_key()?.sign(&manifest).as_ref().to_vec(),
        _ => trusted.sign(&manifest).as_ref().to_vec(),
    };
    let mut payload = NEW_BYTES.to_vec();
    if matches!(case, Case::Tampered) {
        payload[0] ^= 1;
    }
    let mut pipe = io::stdout().lock();
    for field in [
        manifest.as_slice(),
        signature.as_slice(),
        payload.as_slice(),
    ] {
        pipe.write_all(&(u32::try_from(field.len()).map_err(|_| invalid())?).to_le_bytes())?;
        pipe.write_all(field)?;
    }
    pipe.flush()
}

fn ephemeral_key() -> io::Result<Ed25519KeyPair> {
    let key = Ed25519KeyPair::generate_pkcs8(&rand::SystemRandom::new())
        .map_err(|_| io::Error::other("fixture key generation"))?;
    Ed25519KeyPair::from_pkcs8(key.as_ref()).map_err(|_| io::Error::other("fixture key import"))
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "offline fixture packet")
}

fn decode(mut input: &[u8]) -> io::Result<Option<RawOffer>> {
    if input.is_empty() {
        return Ok(None);
    }
    let manifest = field(&mut input, MAX_MANIFEST)?;
    let signature = field(&mut input, MAX_SIGNATURE)?;
    let payload = field(&mut input, MAX_PAYLOAD)?;
    if !input.is_empty() {
        return Err(invalid());
    }
    Ok(Some(RawOffer {
        manifest,
        signature,
        payload,
    }))
}

fn field(input: &mut &[u8], max: usize) -> io::Result<Vec<u8>> {
    let (n, remaining) = input.split_at_checked(4).ok_or_else(invalid)?;
    let n = u32::from_le_bytes(n.try_into().map_err(|_| invalid())?) as usize;
    if n > max {
        return Err(invalid());
    }
    let (bytes, remaining) = remaining.split_at_checked(n).ok_or_else(invalid)?;
    *input = remaining;
    Ok(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_oversized_truncated_and_trailing_packets() {
        assert!(decode(&[]).unwrap().is_none());
        assert!(decode(&u32::MAX.to_le_bytes()).is_err());
        assert!(decode(&[2, 0, 0, 0, 9]).is_err());
        assert!(decode(&[0; 13]).is_err());
    }
}
