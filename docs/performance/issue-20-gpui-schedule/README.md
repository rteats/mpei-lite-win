# Issue #20: fixture timetable verification

## Visual evidence

- [Before: pinned GPUI counter probe](before-counter.png)
- [Red: compact panel cut off the groups line](red-compact.png)
- [After: whole compact detail panel including groups](after-compact.png)
- [After: same selection and details at wide width](after-wide.png)

The compact viewport regression came from stacking all metadata vertically.
The corrected compact view places the room and lecturer on the same row.
The old build failed the bottom-edge pixel assertion and retained its last
frame. The corrected build passed it; the compact frame was pixel-identical
after leaving and returning to Schedule and after a compact–wide–compact
round trip. All data in the captures is synthetic.

## Reproduction and results

Local host: x64 Debian 13, Rust 1.99.1, X.Org Xvfb 21.1.16 (1280×800),
Mesa 25.0.7 with software Vulkan llvmpipe. The sandbox disallows Unix display
sockets. The local run used a dedicated TCP display bound only to loopback
and authenticated with a temporary Xauthority cookie. CI uses an isolated
Unix Xvfb display.

```sh
f=experiments/gpui-smoke/Cargo.toml
cargo fmt --all -- --check
cargo fmt --manifest-path "$f" --all -- --check
cargo test --manifest-path "$f" --release --locked
cargo clippy --manifest-path "$f" --release --all-targets --locked -- -D warnings
cargo build --manifest-path "$f" --release --locked
cargo test -p mpei-core --locked
cargo clippy -p mpei-core --all-targets --locked -- -D warnings
cargo build -p mpei-core --release --locked
bash experiments/gpui-smoke/smoke-linux.sh --schedule \
  experiments/gpui-smoke/target/release/mpei-gpui-schedule gpui-evidence-schedule-linux
```

- Formatting, experiment build and Clippy passed. All 3 fixture tests
  and all 59 portable core tests passed. Portable core release and Clippy passed.
- The original GPUI probe passed 14 screenshot stages. The Schedule
  app passed all 11 screenshot stages in three consecutive runs.
- A full production workspace test on Linux stopped in Windows-only
  `windows-future`. The unmodified production workspace is checked on the
  hosted Windows job; it is not a Linux desktop target.
- The pinned GPUI graph reports a pre-existing future-compatibility warning
  for `proc-macro-error2`. This is not a new Rust check failure.

| Local software-rendered probe | Release bytes | Launch to first verified frame | Process RSS at that frame |
| --- | ---: | ---: | ---: |
| Counter, 560×360 (1 sample) | 16,281,560 | 1,868 ms | 121,252 KiB |
| Timetable, 800×740 (3 samples) | 16,633,696 | 1,214–1,464 ms | 130,336–132,596 KiB |

These are harness observations, not cold-start measurements: elapsed time
includes X11 polling, focus, screenshot capture and pixel checks, and the
window sizes and sample counts differ. RSS is not private working set or
GPU memory. Use the existing Windows protocol for the actual Win32/GPUI
performance comparison.

The experiment reuses the whole portable core as a path dependency, which
adds transitive crates to the **experiment** lockfile even though no native
TLS client, BARS, cache or disk service is constructed. GPUI remains pinned
to 0.2.2. The production lockfile and target are untouched. Windows Server
hosted smoke is not evidence for Windows 10/11 client DPI, IME, accessibility,
physical GPU/fallback, licensing clearance or owner-device performance. All
production rollout and PR #17 acceptance gates remain in place.

## Follow-up validation

The follow-up cloud runner exposed an Intel Xeon Platinum 8370C CPU model,
9 logical CPUs and about 9.8 GiB of RAM to the Debian 13.7 x86-64 guest
(kernel 6.18.64). These are guest observations, not the physical host's
allocation or the user's hardware. The build used Rust 1.99.1
(`58cf8f9c3`, LLVM 23.1.1), the locked experiment graph, the manifest's release
profile (thin LTO, symbols stripped) and Mesa llvmpipe software rendering.
No physical GPU, firmware, laptop power state, idle private working set,
or end-to-end cold startup was measured. Hosted Windows smoke collects its
OS build, renderer and process samples in the CI artifact; a hosted server
does not establish the Windows 10/11 client baseline.

The minimum-size regression is checked via native arrow events at 680×500:
the old build selected Monday 20:30 in the trace but never showed the
selection. The new GUI requires the selected row to appear within the
captured viewport. The grouped-list check opens the second lesson, restores
its highlight after Escape, and uses Enter to reopen that same lesson.

- [Before: selection missing at minimum height](minimum-red.png)
- [After: the selected slot is visible at minimum height](minimum-selected.png)
- [After: Escape restores the highlighted second lesson](grouped-selection.png)

The corrected build passed all 16 X11 screenshot stages in three consecutive
runs. Its release executable was 16,643,040 bytes; launch to first verified
frame was 1,227–1,672 ms and process RSS at that frame was 131,616–131,872 KiB.
These retain the same harness timing and memory limitations described above.

### Independent lockfile audit

The GPUI workflow runs RustSec cargo-audit 0.23.0 with
`cargo audit --file experiments/gpui-smoke/Cargo.lock --deny yanked`.
The local audit scanned 751 entries against RustSec advisory DB
[`7720381`](https://github.com/RustSec/advisory-db/commit/7720381ba9643c278c87f0a39c94c5e129d1522d):
no reported vulnerabilities or yanked experiment packages, no advisory
ignores, and 14 nonfatal unmaintained-version warnings:

| Packages | RustSec IDs |
| --- | --- |
| async-std, instant, paste | RUSTSEC-2025-0052, RUSTSEC-2024-0384, RUSTSEC-2024-0436 |
| pin-utils, proc-macro-error2, rustls-pemfile | RUSTSEC-2026-0441, RUSTSEC-2026-0173, RUSTSEC-2025-0134 |
| rustybuzz (2 versions), ttf-parser (3 versions) | RUSTSEC-2026-0206, RUSTSEC-2026-0192 |
| zbus_names, zvariant, zvariant_derive | RUSTSEC-2026-0371, RUSTSEC-2026-0370, RUSTSEC-2026-0372 |

These warnings remain visible under the same advisory severity policy as the
root audit. Their advisories list no fixed upgrade; this is a synthetic,
non-distributed experiment pinned for comparable GPUI evidence. Reassess
maintained dependency paths before distribution or adopting this lockfile.
No production dependencies changed.
