# Issue #24: synthetic Schedule profile

- [Before: the reviewed #23 executable offered no pin control](before-no-favorites.png).
  Clicking the position of the new control opened the timetable instead.
- [Red: the same target was highlighted in two lists](red-double-highlight.png).
  Keyboard choices already deduplicated keys; the correction paints exactly
  the first visible matching lane (results, favorites, then recents).
- [Fixed compact search](compact-saved.png) and [full wide frame](wide-saved.png).
  The wide check requires both the centered list and newly exposed far edge
  to be painted, and moves the pointer out of the controls before sampling.
- [Room timetable restored after relaunch](restored-room.png) and [first-run
  search recovered from invalid preferences](invalid-recovery.png).

Search results and saved lists use typed targets and the portable profile.
A favorite's custom display name never becomes the timetable identity.
The search profile is in-memory by default. In profile smoke only, the
launcher supplies a dedicated temporary directory, and a single worker
reads and serializes core ScheduleStore writes. The worker startup has a
250 ms wait bound; if the directory is absent, invalid, unavailable or too
slow, the application opens and storage may be disabled. Unsupported or
invalid preferences use core recovery. No production path is resolved,
and only known fixture targets are restored. No dependency or production
package changes.

## Reproduction and limitations

```sh
f=experiments/gpui-smoke/Cargo.toml
cargo fmt --manifest-path "$f" --all -- --check
cargo test --manifest-path "$f" --release --locked
cargo clippy --manifest-path "$f" --release --locked --all-targets -- -D warnings
cargo build --manifest-path "$f" --release --locked
for mode in schedule profile; do
  bash experiments/gpui-smoke/smoke-linux.sh --"$mode" \
    experiments/gpui-smoke/target/release/mpei-gpui-schedule "gpui-evidence-$mode"
done
```

Local: 7 experiment unit tests, locked format, Clippy, release build, and the
25 previous Schedule/target search screenshot stages passed. The dedicated
profile flow uses native keyboard and mouse for pinning, custom name lookup,
recent item ordering and deduplication, resize, clean quit, restart, and
malformed preference recovery. It captures seven client frames with state
and pixel assertions.

Debian 13.7 x86-64 guest, kernel 6.18.64, Intel Xeon Platinum 8370C model
(9 logical CPUs exposed), Rust 1.99.1, Xvfb and Mesa 25.0.7 llvmpipe. Thin
LTO/stripped release executable: 17,011,936 bytes. One local profile-smoke
first-run sample: 1,340 ms to first verified frame, 130,248 KiB process RSS.
Harness startup includes X11 polling and screenshot capture; this is not
Windows cold startup, private working set, idle CPU/GPU, or physical GPU
performance. Hosted Windows smoke continues to run the experiment in the
default no-storage configuration on Server 2022. No Windows 10/11 client,
IME, DPI, accessibility, licensing, or hardware acceptance is claimed.

## Technical review correction

With an alias-only query active, renaming the matching favorite originally
left a [stale selectable result](red-stale-alias.png). Renaming, resetting,
or toggling a favorite now recomputes core search immediately and supersedes
any pending completion. The native regression keeps the previous query
unchanged, checks the row is gone, then types the new name and opens the
same typed target. See the [corrected frame](fixed-stale-alias.png).
The corrected release measured 17,011,808 bytes. First profile-smoke frame:
1,723 ms and 123,760 KiB RSS (one sample; same harness limitations).
