use mpei_update_verify_proof::{VerifyError, verify_candidate};
use ring::{
    digest::{SHA256, digest},
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::{Value, json};

const INSTALLED: &str = "2026.12.05.60001";
const OFFER: &str = "2026.12.05.60002";
const PAYLOAD: &[u8] = b"synthetic Windows executable bytes, not a program";

struct Fixture {
    key: Ed25519KeyPair,
    manifest: Value,
}

impl Fixture {
    fn new() -> Self {
        let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(doc.as_ref()).unwrap();
        let hash: String = digest(&SHA256, PAYLOAD)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Self {
            key,
            manifest: json!({
                "schema": 1,
                "version": OFFER,
                "commit": "0123456789abcdef0123456789abcdef01234567",
                "asset": "MPEI-Lite-Win.exe",
                "platform": "windows-x64",
                "size": PAYLOAD.len(),
                "sha256": hash
            }),
        }
    }

    fn sign(&self, bytes: &[u8]) -> Vec<u8> {
        self.key.sign(bytes).as_ref().to_vec()
    }

    fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&self.manifest).unwrap()
    }
}

#[test]
fn authentic_newer_candidate_is_accepted() {
    let f = Fixture::new();
    let b = f.bytes();
    let actual = verify_candidate(
        INSTALLED,
        f.key.public_key().as_ref(),
        &b,
        &f.sign(&b),
        PAYLOAD,
    );
    assert_eq!(
        actual.as_ref().map(|candidate| candidate.version()),
        Ok(OFFER)
    );
}

#[test]
fn no_signature_wrong_key_or_modified_bytes_cannot_authorize() {
    let f = Fixture::new();
    let other = Fixture::new();
    let key = f.key.public_key();
    let bytes = f.bytes();
    let sig = f.sign(&bytes);
    assert_eq!(
        verify_candidate(INSTALLED, key.as_ref(), &bytes, &[], PAYLOAD),
        Err(VerifyError::UntrustedSignature)
    );
    assert_eq!(
        verify_candidate(
            INSTALLED,
            other.key.public_key().as_ref(),
            &bytes,
            &sig,
            PAYLOAD
        ),
        Err(VerifyError::UntrustedSignature)
    );
    let mut modified = bytes.clone();
    modified.push(b' ');
    assert_eq!(
        verify_candidate(INSTALLED, key.as_ref(), &modified, &sig, PAYLOAD),
        Err(VerifyError::UntrustedSignature)
    );
}

#[test]
fn signed_input_is_still_checked_for_schema_bounds_and_shape() {
    let f = Fixture::new();
    let key = f.key.public_key();
    let invalid = [
        (b"{".to_vec(), VerifyError::MalformedManifest),
        (
            b"{\"schema\":1,\"schema\":1}".to_vec(),
            VerifyError::MalformedManifest,
        ),
        (vec![b' '; 16 * 1024 + 1], VerifyError::ManifestSize),
    ];
    for (bytes, expected) in invalid {
        assert_eq!(
            verify_candidate(INSTALLED, key.as_ref(), &bytes, &f.sign(&bytes), PAYLOAD),
            Err(expected)
        );
    }

    let mut extra = f.manifest.clone();
    extra["unknown"] = json!(true);
    let bytes = serde_json::to_vec(&extra).unwrap();
    assert_eq!(
        verify_candidate(INSTALLED, key.as_ref(), &bytes, &f.sign(&bytes), PAYLOAD),
        Err(VerifyError::MalformedManifest)
    );
}

#[test]
fn signed_but_wrong_identity_or_version_is_rejected() {
    let f = Fixture::new();
    let key = f.key.public_key();
    let cases = [
        ("schema", json!(2), VerifyError::UnsupportedSchema),
        ("asset", json!("other.exe"), VerifyError::WrongAsset),
        ("platform", json!("windows-arm64"), VerifyError::WrongAsset),
        ("version", json!("2026.12.04.90000"), VerifyError::NotNewer),
        ("version", json!(INSTALLED), VerifyError::NotNewer),
        (
            "version",
            json!("2026.02.29.1"),
            VerifyError::InvalidVersion,
        ),
        (
            "version",
            json!("2026.12.05.060002"),
            VerifyError::InvalidVersion,
        ),
        (
            "version",
            json!("2026.12.05.0"),
            VerifyError::InvalidVersion,
        ),
        ("commit", json!("deadbeef"), VerifyError::InvalidCommit),
        ("sha256", json!("00"), VerifyError::InvalidDigest),
        ("size", json!(0), VerifyError::PayloadSize),
    ];
    for (field, value, expected) in cases {
        let mut manifest = f.manifest.clone();
        manifest[field] = value;
        let bytes = serde_json::to_vec(&manifest).unwrap();
        assert_eq!(
            verify_candidate(INSTALLED, key.as_ref(), &bytes, &f.sign(&bytes), PAYLOAD),
            Err(expected),
            "{field}: {manifest}"
        );
    }
    let bytes = f.bytes();
    assert_eq!(
        verify_candidate("unknown", key.as_ref(), &bytes, &f.sign(&bytes), PAYLOAD),
        Err(VerifyError::InvalidVersion)
    );
    assert!(
        verify_candidate(
            "2026.12.05.9",
            key.as_ref(),
            &bytes,
            &f.sign(&bytes),
            PAYLOAD
        )
        .is_ok()
    );
}

#[test]
fn candidate_cannot_authorize_truncated_or_changed_payload_bytes() {
    let f = Fixture::new();
    let b = f.bytes();
    let sig = f.sign(&b);
    let key = f.key.public_key();
    assert_eq!(
        verify_candidate(INSTALLED, key.as_ref(), &b, &sig, &PAYLOAD[..3]),
        Err(VerifyError::PayloadSize)
    );
    let mut different = PAYLOAD.to_vec();
    different[0] ^= 1;
    assert_eq!(
        verify_candidate(INSTALLED, key.as_ref(), &b, &sig, &different),
        Err(VerifyError::WrongDigest)
    );
}

#[test]
fn interruption_at_each_checkpoint_leaves_a_good_copy_and_retry_converges() {
    use mpei_update_verify_proof::recovery::{Checkpoint, Fixture as Disk, Offer, RecoveryError};
    use std::io;
    const OLD: &[u8] = b"previous synthetic installed payload";
    let f = Fixture::new();
    let m = f.bytes();
    let sig = f.sign(&m);
    let key = f.key.public_key();
    let offer = || Offer {
        installed_version: INSTALLED,
        public_key: key.as_ref(),
        manifest: &m,
        signature: &sig,
        payload: PAYLOAD,
    };
    for cut in [
        Checkpoint::Staged,
        Checkpoint::BackedUp,
        Checkpoint::Promoted,
    ] {
        let mut disk = Disk::new(OLD).unwrap();
        assert_eq!(
            disk.replace(offer(), |step| if step == cut {
                Err(io::ErrorKind::Interrupted.into())
            } else {
                Ok(())
            }),
            Err(RecoveryError::Io(io::ErrorKind::Interrupted))
        );
        let current = disk.installed().unwrap();
        assert!(
            current.as_deref() == Some(OLD)
                || current.as_deref() == Some(PAYLOAD)
                || disk.backup().unwrap().as_deref() == Some(OLD)
        );
        disk.replace(offer(), |_| Ok(())).unwrap();
        assert_eq!(disk.installed().unwrap().as_deref(), Some(PAYLOAD));
        assert_eq!(disk.backup().unwrap(), None);
        disk.replace(offer(), |_| Ok(())).unwrap();
        assert_eq!(disk.installed().unwrap().as_deref(), Some(PAYLOAD));
    }
}

#[test]
fn rejected_offers_never_touch_the_simulated_installation() {
    use mpei_update_verify_proof::recovery::{Fixture as Disk, Offer, RecoveryError};
    const OLD: &[u8] = b"previous synthetic installed payload";
    let f = Fixture::new();
    let m = f.bytes();
    let sig = f.sign(&m);
    let key = f.key.public_key();
    let mut disk = Disk::new(OLD).unwrap();
    let denied = [
        (INSTALLED, &[][..], PAYLOAD, VerifyError::UntrustedSignature),
        (OFFER, sig.as_slice(), PAYLOAD, VerifyError::NotNewer),
        (
            INSTALLED,
            sig.as_slice(),
            &PAYLOAD[..3],
            VerifyError::PayloadSize,
        ),
    ];
    for (installed_version, signature, payload, expected) in denied {
        assert_eq!(
            disk.replace(
                Offer {
                    installed_version,
                    public_key: key.as_ref(),
                    manifest: &m,
                    signature,
                    payload
                },
                |_| panic!("untrusted offer reached replacement"),
            ),
            Err(RecoveryError::Authorization(expected))
        );
        assert_eq!(disk.installed().unwrap().as_deref(), Some(OLD));
        assert_eq!(disk.backup().unwrap(), None);
    }
}

#[test]
fn fresh_process_resumes_after_each_worker_exit() {
    use mpei_update_verify_proof::{recovery::Offer, worker::WorkerFixture};
    use std::{fs, process::Command};
    const OLD: &[u8] = b"old disposable process fixture";
    let f = Fixture::new();
    let m = f.bytes();
    let sig = f.sign(&m);
    let key = f.key.public_key();
    for cut in ["stage", "backup", "promote"] {
        let disk = WorkerFixture::new(
            OLD,
            Offer {
                installed_version: INSTALLED,
                public_key: key.as_ref(),
                manifest: &m,
                signature: &sig,
                payload: PAYLOAD,
            },
        )
        .unwrap();
        let launch = || {
            let mut child = Command::new(env!("CARGO_BIN_EXE_mpei-recovery-worker"));
            child.arg(disk.directory()).arg(disk.seal());
            child
        };
        let interrupted = launch().arg(cut).output().unwrap();
        assert_eq!(interrupted.status.code(), Some(75), "{interrupted:?}");
        let after_exit = fs::read(disk.directory().join("installed.fixture")).unwrap();
        assert_eq!(after_exit, if cut == "promote" { PAYLOAD } else { OLD });
        let recovered = launch().output().unwrap();
        assert!(recovered.status.success(), "{recovered:?}");
        assert_eq!(
            fs::read(disk.directory().join("installed.fixture")).unwrap(),
            PAYLOAD
        );
        assert!(!disk.directory().join("backup.fixture").exists());
        assert!(!disk.directory().join("candidate.fixture").exists());
    }
}

#[test]
fn fresh_process_refuses_corrupt_or_unrelated_restart_evidence() {
    use mpei_update_verify_proof::{recovery::Offer, worker::WorkerFixture};
    use std::{fs, process::Command};
    const OLD: &[u8] = b"old disposable process fixture";
    let f = Fixture::new();
    let m = f.bytes();
    let sig = f.sign(&m);
    let key = f.key.public_key();
    let offer = || Offer {
        installed_version: INSTALLED,
        public_key: key.as_ref(),
        manifest: &m,
        signature: &sig,
        payload: PAYLOAD,
    };
    let other = WorkerFixture::new(b"independent old bytes", offer()).unwrap();
    for file in ["journal.fixture", "offer.fixture"] {
        let disk = WorkerFixture::new(OLD, offer()).unwrap();
        let launch = |seal: &str| {
            let mut child = Command::new(env!("CARGO_BIN_EXE_mpei-recovery-worker"));
            child.arg(disk.directory()).arg(seal);
            child
        };
        let seal = disk.seal();
        assert_eq!(
            launch(&seal).arg("backup").output().unwrap().status.code(),
            Some(75)
        );
        assert!(!launch(&other.seal()).output().unwrap().status.success());
        fs::write(disk.directory().join(file), b"malformed unrelated bytes").unwrap();
        assert!(!launch(&seal).output().unwrap().status.success());
        assert_eq!(
            fs::read(disk.directory().join("installed.fixture")).unwrap(),
            OLD
        );
        assert_eq!(
            fs::read(disk.directory().join("backup.fixture")).unwrap(),
            OLD
        );
        assert_eq!(
            fs::read(disk.directory().join("candidate.fixture")).unwrap(),
            PAYLOAD
        );
    }
}
