use mpei_update_verify_proof::{VerifyError, verify_candidate, verify_manifest};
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
fn refuses_to_request_executable_bytes_for_an_untrusted_or_stale_manifest() {
    let f = Fixture::new();
    let bytes = f.bytes();
    let signature = f.sign(&bytes);
    let key = f.key.public_key();
    let offer = verify_manifest(INSTALLED, key.as_ref(), &bytes, &signature).unwrap();
    assert_eq!(offer.version(), OFFER);
    assert_eq!(offer.payload_size(), PAYLOAD.len());
    assert_eq!(
        offer.verify_payload(b"changed payload bytes"),
        Err(VerifyError::PayloadSize)
    );
    assert!(matches!(
        verify_manifest(OFFER, key.as_ref(), &bytes, &signature),
        Err(VerifyError::NotNewer)
    ));
    assert!(matches!(
        verify_manifest(INSTALLED, key.as_ref(), &bytes, &[0; 64]),
        Err(VerifyError::UntrustedSignature)
    ));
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

#[test]
fn approval_is_needed_before_the_exact_checked_offer_can_stage() {
    use mpei_update_verify_proof::consent::{Flow, RawOffer, StageError};
    use std::{fs, process::Command};
    const OLD: &[u8] = b"old consent proof fixture";
    let f = Fixture::new();
    let mut flow = Flow::new(INSTALLED, f.key.public_key().as_ref().try_into().unwrap());
    let bytes = f.bytes();
    let signed = RawOffer {
        signature: f.sign(&bytes),
        manifest: bytes,
        payload: PAYLOAD.to_vec(),
    };
    let check = flow.begin();
    let checked = std::thread::spawn(move || check.verify(Some(signed)))
        .join()
        .unwrap();
    assert!(flow.complete(checked));
    let (version, id) = flow.available().unwrap();
    assert_eq!(version, OFFER);
    assert!(matches!(flow.stage(&id, OLD), Err(StageError::NoConsent)));
    assert!(flow.approve(&id));
    let fixture = flow.stage(&id, OLD).unwrap();
    let path = fixture.directory().join("installed.fixture");
    assert_eq!(fs::read(&path).unwrap(), OLD);
    let status = Command::new(env!("CARGO_BIN_EXE_mpei-recovery-worker"))
        .arg(fixture.directory())
        .arg(fixture.seal())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(fs::read(path).unwrap(), PAYLOAD);
    assert!(matches!(flow.stage(&id, OLD), Err(StageError::NoConsent)));
}

#[test]
fn stale_and_unrelated_completions_cannot_replace_the_displayed_offer() {
    use mpei_update_verify_proof::consent::{Flow, RawOffer, StageError, Status};
    use std::sync::mpsc::channel;
    let f = Fixture::new();
    let key = f.key.public_key().as_ref().try_into().unwrap();
    let raw = || {
        let manifest = f.bytes();
        RawOffer {
            signature: f.sign(&manifest),
            manifest,
            payload: PAYLOAD.to_vec(),
        }
    };
    let mut flow = Flow::new(INSTALLED, key);
    let stale = flow.begin();
    let slow = raw();
    let (release, proceed) = channel();
    let worker = std::thread::spawn(move || {
        proceed.recv().unwrap();
        stale.verify(Some(slow))
    });
    let current = flow.begin();
    assert_eq!(flow.status(), Status::Checking);
    let mut unrelated = Flow::new(INSTALLED, key);
    assert!(!flow.complete(unrelated.begin().verify(Some(raw()))));
    assert_eq!(flow.status(), Status::Checking);
    assert!(flow.complete(current.verify(Some(raw()))));
    let (_, shown) = flow.available().unwrap();
    assert!(flow.approve(&shown));
    release.send(()).unwrap();
    assert!(!flow.complete(worker.join().unwrap()));
    assert_eq!(flow.status(), Status::Approved(OFFER));
    let next = flow.begin();
    assert!(matches!(
        flow.stage(&shown, b"still old"),
        Err(StageError::NoConsent)
    ));
    assert!(flow.complete(next.verify(None)));
    assert_eq!(flow.status(), Status::Unavailable);
    assert!(!flow.approve(&shown));
}

#[test]
fn rejected_and_declined_offers_never_yield_a_worker_fixture() {
    use mpei_update_verify_proof::consent::{Flow, RawOffer, StageError, Status};
    let f = Fixture::new();
    let key = f.key.public_key().as_ref().try_into().unwrap();
    let b = f.bytes();
    let mut flow = Flow::new(INSTALLED, key);
    let invalid = flow.begin().verify(Some(RawOffer {
        manifest: b.clone(),
        signature: vec![],
        payload: PAYLOAD.to_vec(),
    }));
    assert!(flow.complete(invalid));
    assert_eq!(
        flow.status(),
        Status::Rejected(VerifyError::UntrustedSignature)
    );
    assert!(flow.available().is_none());

    let valid = flow.begin().verify(Some(RawOffer {
        signature: f.sign(&b),
        manifest: b,
        payload: PAYLOAD.to_vec(),
    }));
    assert!(flow.complete(valid));
    let (_, id) = flow.available().unwrap();
    assert!(flow.approve(&id));
    flow.cancel();
    assert_eq!(flow.status(), Status::Idle);
    assert!(matches!(
        flow.stage(&id, b"still old"),
        Err(StageError::NoConsent)
    ));
}
