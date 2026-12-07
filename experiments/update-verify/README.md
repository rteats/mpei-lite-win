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
