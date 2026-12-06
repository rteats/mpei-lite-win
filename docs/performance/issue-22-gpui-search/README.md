# Issue #22: fixture-backed target search

## Evidence

- [Before: the reviewed #21 build opens the preselected timetable](before-no-search.png).
  It failed the new first-run search assertion and the harness retained this frame.
- [After: first-run search with editable input and type filters](first-run.png).
- [A room opens its own timetable and lesson details](room-week.png).
- [Simulated lookup failure keeps the local lecturer result searchable](offline-local.png).
- [Keyboard highlight moves to the newly discovered second group](keyboard-result.png).

The new scenario sends native X11 keyboard and mouse events: it types a mixed
Cyrillic/Latin code, checks a local result before fake work finishes, changes
the type filter and verifies that the obsolete response arrives last and is
rejected. It checks empty results, a fake error with and without local results,
opens a room with the mouse, returns to search across service tabs and resizes,
selects the second group from the keyboard, and replays all 16 earlier timetable
frames. Moving the test window into the Xvfb screen before enlarging it corrected
a clipped capture; the full-width window is required by the assertion.

The first hosted [Linux run](https://github.com/rteats/mpei-lite-win/actions/runs/47671781583)
retained [this correct empty-search frame](ci-filter-before.png), but the
test sampled the neighboring filter: Ubuntu's font made the selected control
start farther right than on Debian. The check now samples the overlapping
interior of the selected controls on both runners. The state and screenshot
assertions are unchanged in purpose; the runtime UI did not need a change.

## Reproduction

```sh
f=experiments/gpui-smoke/Cargo.toml
cargo fmt --all -- --check
cargo fmt --manifest-path "$f" --all -- --check
cargo test --manifest-path "$f" --release --locked
cargo clippy --manifest-path "$f" --release --all-targets --locked -- -D warnings
cargo build --manifest-path "$f" --release --locked
cargo test -p mpei-core --locked
bash experiments/gpui-smoke/smoke-linux.sh --schedule \
  experiments/gpui-smoke/target/release/mpei-gpui-schedule gpui-evidence-schedule-linux
cargo audit --file experiments/gpui-smoke/Cargo.lock --deny yanked
```

Local: 6 experiment and 59 portable core tests passed. Formatting, locked
Clippy and locked release build passed. No dependency or lockfile changes.
Local audit against advisory DB `7720381` reported no vulnerabilities or
yanked packages, with the same 14 unmaintained-version warnings as #20.

Linux guest: Debian 13.7 x86-64, kernel 6.18.64, Intel Xeon Platinum 8370C
(9 logical CPUs exposed, about 9.8 GiB RAM), Rust 1.99.1 `58cf8f9c3`, Mesa
25.0.7 llvmpipe with Xvfb. Release: thin LTO, stripped symbols, 16,847,456
bytes. Three runs passed all 25 screenshot stages; the original counter
passed all 14. For the 800×740 search frame those three runs observed
1,087–1,272 ms to first verified frame and 128,772–130,556 KiB RSS. The harness includes capture and polling; these
are not cold-start time, private working set, idle CPU/GPU, or physical
GPU measurements and are not directly comparable with the previous
timetable-first frame.

The app is synthetic, in-memory and unauthenticated. No production service,
adapter, storage or dependency changed. Hosted Windows is a separate
Server 2022 smoke; Windows 10/11 client DPI, IME, accessibility, physical
GPU and rollout are unverified. #5/PR #17 acceptance is still required.
