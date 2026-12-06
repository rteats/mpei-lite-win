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
