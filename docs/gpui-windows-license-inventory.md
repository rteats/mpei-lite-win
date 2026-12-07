# Windows GPUI license inventory

ADR [0009](adr/0009-gpui-shared-presentation.md) requires a review of the distribution, not just GPUI's top-level license. This is the inventory for the synthetic standalone GPUI Schedule experiment, not clearance, a complete notice bundle, or evidence that a production app can be distributed.

## Release notices

[The Windows release notice bundle](gpui-windows-third-party-notices.zip) is
separate from the original experiment report below. Open `NOTICE.txt` for the
package declarations, exact Crates.io source links and included license texts.
The Windows release links to this file at the exact published source commit.
`python3 experiments/gpui-smoke/check_release_notices.py` checks the archive
against the release feature selection and lockfile. Update the reviewed bundle
when that graph or lock changes. It does not declare terms for first-party code.

## Regenerate

From the repository root with its pinned Rust toolchain and Python 3.10+:

```sh
python3 experiments/gpui-smoke/license_inventory.py --output gpui-windows-license-inventory.json
```

Add `--offline` once Cargo has cached the locked inputs. The report pins the SHA-256 of the GPUI experiment lockfile and contains no cache or checkout paths. It uses [Cargo's target tree](https://doc.rust-lang.org/cargo/commands/cargo-tree.html) for selection and [Cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html) for license declarations and crate directory locations. The Windows target is `x86_64-pc-windows-msvc`, with default package feature selection. Normal edges excluding proc macros are the **target candidates**. The second tree adds build and proc-macro inputs; rows not also in the first are labeled **build or macro only** and may vary by build host. Dev edges are excluded.

The target candidates are a package-graph upper bound, not a linker map of the Schedule executable. Count packages by name and version; differently versioned copies are distinct. Notice paths are crate-relative. They identify explicit in-package license files and recognizable root-level notice files, not nested, generated, upstream-only, or bundled-asset notices.

## What this lock shows

Lock SHA-256 `7dd6269f63ef4666e9580c02a6cdaf690d915f304112576bca4b6552309aa223`:

- **382** Windows target candidates; **80** additional build or macro inputs on the Linux inventory host.
- **14** dependency candidates declare a license but have no recognized top-level notice in the cached crate. The report flags each individually. The three first-party packages have no Cargo license declaration and there was no tracked root license/notice file in this checkout. Do not select or infer a first-party distribution license from dependency metadata.
- `gpui 0.2.2` declares Apache-2.0 and ships `LICENSE-APACHE`. Keep the actual crate archive as the versioned source of evidence.
- `ring 0.17.14` declares `Apache-2.0 AND ISC` and ships separate BoringSSL and other-bits license files. An AND declaration is not a choice between licenses. `encoding_rs` also declares a BSD component in addition to its MIT/Apache choice. Preserve mixed statements verbatim.
- `cssparser`, `dtoa-short`, and `selectors` are target candidates with MPL-2.0 declarations; `cssparser-macros` is in the additional input group. The `selectors 0.41.0` crate archive did not expose a recognized top-level notice. Its [pinned upstream source header](https://github.com/servo/stylo/blob/34d25f741765a0bdb894f8271852e633299352d8/selectors/lib.rs) identifies the [MPL 2.0 terms](https://www.mozilla.org/en-US/MPL/2.0/). Review the executable distribution and corresponding-source steps for those files separately rather than treating a package name as a delivered notice.

## Remaining distribution checks

1. Confirm which Rust packages or generated code actually ship, and collect their authoritative texts, attribution and any required source references. Resolve the flagged missing notices; declare first-party distribution terms separately. This report does not select license alternatives or assign new terms.
2. Check resources the graph cannot account for: GPUI's Windows manifest and compiled DirectX shaders, ring's bundled native code and source notices, ICU data and its Unicode notices, and the repository's synthetic Schedule data. The older embedded executable specimens are built for the miniature updater demo, not bundled by the current Schedule binary. Confirm this distinction in a future release manifest.
3. Inspect the final executable's native import/redistribution requirements independently. The Server 2022 standalone test does not show what a clean desktop already has installed, and loading Windows fonts or APIs does not make them packaged assets.
4. Keep release, protected trust credentials, the actual updated app payload, and Windows 10/11 acceptance under the existing issue and ADR gates. No packaging or publication is performed by this inventory.
