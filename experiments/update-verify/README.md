# Synthetic signed update verification

Issue #26, under #10 and ADR 0007. The isolated crate verifies supplied bytes;
no UI, URL, downloader, executable launch, replacement, publish step or
production verification key is wired in.

```text
trusted public key + exact manifest bytes + detached signature
    -> signature check -> bounded schema / identity / version checks
    -> compare length and SHA-256 of the supplied bytes -> verified candidate
```

The proof uses ring (already present in the accepted workspace's dependency
graph) for Ed25519 verification and SHA-256. It tests a raw 64-byte detached
signature over the exact UTF-8 JSON bytes and does not normalize or
re-serialize the signed data. The test process creates ephemeral keys; no key
is read from repository secrets or deployed. Schema 1 requires the exact
Windows x64 asset name, a canonical positive-sequence Moscow date version,
a full commit ID, byte length, and lowercase SHA-256. Unknown and duplicate
fields are rejected. Limits are 16 KiB for the manifest and 64 MiB for the
payload in this proof; a future network adapter will need bounded streaming.
Verification is not permission to install or reuse a verified result after a
file has changed.

## Evidence

From this crate:

```sh
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
cargo audit --deny yanked
```

The public-interface acceptance test first failed on the stub. The completed
tests cover a valid candidate and reject unsigned, wrong-key, changed,
malformed, oversized, stale, wrong-asset and wrong-digest cases. CI builds
on Linux and hosted Windows and posts an exact-head marker to the draft
after the proof checks. The marker is only a wake hint; the applicable
workspace CI must be checked separately. Neither the local proof nor
hosted CI tests replacement, release trust, or Windows 10/11 client UX.

## Recovery proof (#31)

The transaction takes the same signed offer and checks it every time. It
creates a fresh private temporary directory with fixed fixture-only names;
callers cannot pass an installation path.

```text
authenticate offer → stage exact bytes → retain checked old backup
    → promote staged fixture → compare installed bytes → clean up backup
```

Retry the same offer after a cut following staging, backup, or promotion.
Either the known old bytes or the authenticated new bytes remain available;
the backup is not removed before the new fixture can be read back. Invalid
offers cannot enter any replacement checkpoint. The Windows-only test holds
an actual open handle that denies delete sharing, checks the failed rename
preserves both old copies, then releases it and retries. The synthetic
counterpart of an unrelated file remains unchanged.

The process-injected cuts test observable operation boundaries, not sudden
power loss, directory metadata durability, concurrent updaters, or a full
process restart protocol. The test owns its directory for the whole run;
nothing is staged at a live install location. Startup recovery, UI and
protected signing keys remain separate.

## Worker restart proof (#33)

A parent harness owns a fresh private directory and supplies the expected
journal SHA-256 separately to each worker. The journal binds the original
fixture fingerprint, installed version, public fixture key, signature and
manifest/payload checksums. The worker accepts only a direct scratch-directory
child with the proof prefix, reads fixed bounded fixture files, checks the
seal and hashes, and re-verifies the signed bytes before any write. The
parent-held seal is an experiment trust input, not a production journal
signature or an adversarial filesystem security claim.

The integration test launches a separate proof binary for each checkpoint.
That binary exits without destructors at staging, backup, or promotion; a
different process resumes with the same parent-held seal. The tests compare
actual installed bytes and absence of leftover stage/backup files and
verify that corrupt or unrelated evidence leaves the old bytes and recovery
copies unchanged. No real app is launched, and no caller supplies an
installation path. Process exit is not spontaneous power loss; directory
metadata durability and competing processes are still outside this proof.

## Consent gate (#35)

A fresh check carries an opaque identity, the expected installed version,
and the independent fixture trust key. A pure worker verification step
produces a result that can change the view only while that same check is
pending. The visible offer owns its exact checked bytes. A new check or
cancellation invalidates the displayed offer and approval; callbacks from
other check instances do not match.

No check creates files. The caller must explicitly approve the displayed
offer identity, and only then may a worker consume that one approval to
create a disposable fixture. The existing worker verifies the bundle
again. Consumption cannot be repeated. The probe exercises a delayed
out-of-order completion, independent check identity, invalid signature,
decline/cancellation, superseded approval and staging of the approved
fixture. There is no UI or live service in this crate.
