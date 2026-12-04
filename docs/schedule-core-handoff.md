# Issue #2: portable schedule core

This documents the portable core and its Win32 integration for [issue #2](https://github.com/rteats/mpei-lite-win/issues/2). The native view shows a simple selectable week summary; the full timetable grid remains issue #3.

## Behavioral reference and evidence

Pinned Android revision: [70d3683](https://github.com/rteats/mpei-lite/tree/70d3683f5f12125f6272311ecbbef29a86c3e62c). Read `MpeiScheduleRemote`, `RemoteScheduleMapper`, `ScheduleRepository`, `ScheduleSearchRanking`, `ScheduleSearchIndex`, `FileScheduleCache`, `ScheduleCacheRetention`, `UserPreferences`, `TimetableData`, `LessonPeriods`, and the schedule paths in `MainViewModel`. The ranking, repository, retention, period, and [favorite-search](https://github.com/rteats/mpei-lite/blob/70d3683f5f12125f6272311ecbbef29a86c3e62c/app/src/test/java/com/rteats/mpeineo/model/FavoriteSearchTest.kt) regression cases informed the Rust tests. The JSON fixtures contain invented records only. CI never needs live endpoints or credentials.

The public service is `https://ts.mpei.ru/api/`. These routes match the reference:

| Operation | Request |
|---|---|
| Search | `GET search?term=<encoded>&type=<group\|lecturer\|auditorium\|person>` |
| Week | `GET schedule/<type>/<numeric id>?start=YYYY.MM.DD&finish=YYYY.MM.DD&lng=1` |

Unified search runs group, lecturer and room requests concurrently; it keeps successful categories if another fails. The legacy person category is explicit only. The client uses system TLS, blocks redirects, sends no account credentials, and caps response bodies (1 MB search, 4 MB week). It makes at most one application-level retry after a transport or 5xx failure, not after a 4xx or malformed payload. Transport errors exposed to the UI are typed and do not contain raw URLs or response content. Blank or malformed required lesson fields reject a payload rather than allowing a refresh to replace a known-good week with incomplete data. Valid nonstandard start times and simultaneous lessons remain intact.

On 2026-12-04 the Rust client on the Linux cloud host returned 15 results for a public group prefix and parsed two requested weeks into seven days each (one empty, one with 21 entries). No contents, names or IDs from these requests were copied into the repository. This is separate from the deterministic tests.

## Windows integration

Keep `ScheduleState` and `ScheduleProfile` on the owner side. Use the existing Tokio runtime for async requests, a blocking worker for `ScheduleStore`, and typed responses posted to the window. The runtime enables both I/O and timers. The UI schedules work and receives typed events; it does not call the transport or filesystem directly. A FIFO disk queue serializes snapshot writes and flushes accepted preferences before a normal close.

1. **Startup:** load the versioned profile from the user's local app data schedule directory. Restore the selected target if present; otherwise show unauthenticated search. Compute the current Monday with `WeekStart::at_moscow`. Prune old week snapshots on a blocking worker, not during redraws.
2. **Search:** `begin_search` immediately exposes cached matches and returns an optional request. Cancel the previous job and use the 170 ms typing delay; submit and filter changes can dispatch immediately. Apply only the matching completion with `finish_search`; keep offline results on failure. Persist successful discovery with `remember_targets` and `write_search_index` on the blocking worker; save selection, recents and favorites independently via `write_profile`. Use `matching_favorites` for the favorites lane: original name, description, Russian type label, and custom name are case-insensitive substring matches in saved order. Keep the official target and its category/ID intact; `Favorite::name` supplies the display name. Do not fetch solely because focus moved.
3. **Week selection:** make a generation token with `begin_week` before dispatching disk work. Call `apply_week_cache` for the worker result. A history cache hit consumes the token; startup refresh of the current week and manual refresh set force-network and continue after displaying cache. For a cache miss, request exactly the selected target/week via `load_week`. Apply via `finish_week`; ignore stale completions and atomically persist validated successful weeks. Serialize profile and cache writes on the owner/worker path so a slower write cannot overwrite newer accepted data. Keep cache on failures; present retry on an uncached failure. Never request a week merely because the date-picker month changes.
4. **Validate on Windows:** run the existing locked workspace checks, then verify first run, last-target restore, cache-first display, filters/favorites, Moscow date boundaries, offline error and recovery, request supersession, and responsive native controls with delayed requests. Profile startup with cached data and measure the release binary with the integration present. Grid, lesson detail presentation and aliases remain issue #3 work.

Snapshot filenames encode the target category, target ID and Moscow Monday. An invalid, oversized, foreign-key or unsupported version is a miss. A successfully downloaded replacement is written through a synced, unique same-directory temporary file and an atomic rename; errors leave the last good file untouched. Retention keeps the current Monday minus 12 weeks through plus 26 weeks, inclusive.

The result list includes the target's description when available, as in Android's global search, so two targets of the same type with the same name can be told apart. The selected description is repeated below the list for narrow layouts. A background result redraw keeps the unsaved favorite-name edit for the same target. Normal close waits for the FIFO preference writes and warns if the latest full profile snapshot could not be saved. Closing again without another edit confirms leaving without that snapshot.

The temporary Schedule page uses the DPI-specific system message font to size its edit fields, buttons and category list, keeping labels in separate rows. The minimum outer window is 620 × 450 logical pixels (1240 × 900 physical pixels at 200%). The native layout regression checks control rectangles and font fit at 96 and 192 DPI, including resize; the release smoke test resizes the full shell on the runner’s current display. Functional validation on Windows 10 at 200% preceded this fix; visually recheck the upper fields at that scale after updating.

See the [Windows smoke and cached-startup profile](performance/issue-2-native-schedule.md) for reproduction and the remaining local validation.

## Review follow-up: persistence and dependency choices

- `profile.json` holds essential preferences, and the disposable discovery cache is in `search-index.json`. Both are versioned and atomically replaced independently. The index keeps at most 750 targets and writes only the newest entries that fit a 1 MB JSON budget, skipping an entry that does not fit. Missing, invalid, oversized, or unreadable cache does not block preference restore or writes. The old combined v1 profile remains readable; its embedded index is a fallback until the separate index is written. Cached week dates remain ISO strings.
- [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) is an informational unmaintained advisory for all Chrono versions, not a disclosed exploit or an issue fixed by changing the Chrono version. The lockfile no longer includes Chrono; there is no audit exemption.
- Compared [`time` 0.3.55](https://docs.rs/time/0.3.55/time/) and [`jiff` 1.1.0](https://docs.rs/jiff/1.1.0/jiff/) under the pinned compiler. Both are maintained RustSec recommendations. With defaults disabled, Jiff's `std,serde` tree is smaller by package count (`jiff-core` plus shared Serde), and its zoned API would suit future named-timezone scheduling. `time` with `serde-human-readable` selects four small support packages plus shared Serde, gives this slice direct `Date`, `Time`, and fixed-offset `OffsetDateTime` operations, and preserves ISO JSON without bespoke serializers. Chose `time` for that narrow fit, not a claimed size win. It needs no timezone database, host timezone lookup, or date macros. Modern schedules use explicit Moscow UTC+03:00; do not extend that assumption to historical timezone work.
- Checked the Windows feature graph with `cargo tree -p mpei-core --locked --target x86_64-pc-windows-msvc -e features`. Keep Reqwest defaults off and only `native-tls-no-alpn`: Windows still uses Schannel and system certificate validation, and HTTPS pinning, redirect blocking, deadlines and body bounds remain unchanged. No alternate TLS stack, HTTP/2, compression, cookies or character-set conversion was enabled. Dropped the redundant direct Tokio `rt` flag (the transport already enables it; the desktop owns the runtime); retain `macros` for concurrent category requests and `time` for retry delays. Keep `tempfile` for unique atomic scratch files and leave the ZIP features unchanged. Feature inspection does not measure native binary overhead.

## Reproduce the portable checks

```text
cargo fmt --all -- --check
cargo test -p mpei-core --locked
cargo clippy -p mpei-core --all-targets --locked -- -D warnings
cargo build --release -p mpei-core --locked
cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-msvc -- -D warnings
```

The Windows-target Clippy command on Linux type-checks Windows code but does not link or execute a Windows binary. `reqwest` uses native TLS (Schannel on Windows), without default compression, browser, cookies or HTTP/2 features. Review the real linked release size after the Win32 shell starts using the core; portable-core compilation is not a size or startup measurement.
