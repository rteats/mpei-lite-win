# Issue #2: portable schedule core

This is the portable portion of [issue #2](https://github.com/rteats/mpei-lite-win/issues/2). It does not wire native controls, profile Windows, or complete issue #2 on its own.

## Behavioral reference and evidence

Pinned Android revision: [70d3683](https://github.com/rteats/mpei-lite/tree/70d3683f5f12125f6272311ecbbef29a86c3e62c). Read `MpeiScheduleRemote`, `RemoteScheduleMapper`, `ScheduleRepository`, `ScheduleSearchRanking`, `ScheduleSearchIndex`, `FileScheduleCache`, `ScheduleCacheRetention`, `UserPreferences`, `TimetableData`, `LessonPeriods`, and the schedule paths in `MainViewModel`. The ranking, repository, retention and period regression cases informed the Rust tests. The JSON fixtures contain invented records only. CI never needs live endpoints or credentials.

The public service is `https://ts.mpei.ru/api/`. These routes match the reference:

| Operation | Request |
|---|---|
| Search | `GET search?term=<encoded>&type=<group\|lecturer\|auditorium\|person>` |
| Week | `GET schedule/<type>/<numeric id>?start=YYYY.MM.DD&finish=YYYY.MM.DD&lng=1` |

Unified search runs group, lecturer and room requests concurrently; it keeps successful categories if another fails. The legacy person category is explicit only. The client uses system TLS, blocks redirects, sends no account credentials, and caps response bodies (1 MB search, 4 MB week). It makes at most one retry after a transport or 5xx failure, not after a 4xx or malformed payload. Transport errors exposed to the UI are typed and do not contain raw URLs or response content. Blank or malformed required lesson fields reject a payload rather than allowing a refresh to replace a known-good week with incomplete data. Valid nonstandard start times and simultaneous lessons remain intact.

On 2026-12-04 the Rust client on the Linux cloud host returned 15 results for a public group prefix and parsed two requested weeks into seven days each (one empty, one with 21 entries). No contents, names or IDs from these requests were copied into the repository. This is separate from the deterministic tests.

## Windows integration

Keep `ScheduleState` and `ScheduleProfile` on the owner side. Use the existing Tokio runtime for async requests, a blocking worker for `ScheduleStore`, and typed responses posted to the window. No code in this PR calls the transport or filesystem from the UI.

1. **Startup:** load the versioned profile from the user's local app data schedule directory. Restore the selected target if present; otherwise show unauthenticated search. Compute the current Monday with `WeekStart::at_moscow`. Prune old week snapshots on a blocking worker, not during redraws.
2. **Search:** `begin_search` immediately exposes cached matches and returns an optional request. Cancel the previous job and use the 170 ms typing delay; submit and filter changes can dispatch immediately. Apply only the matching completion with `finish_search`; keep offline results on failure. Persist successful discovery with `remember_targets` and `write_profile`, and save profile changes after target selection or favorite edits. Do not fetch solely because focus moved.
3. **Week selection:** make a generation token with `begin_week` before dispatching disk work. Call `apply_week_cache` for the worker result. A history cache hit consumes the token; startup refresh of the current week and manual refresh set force-network and continue after displaying cache. For a cache miss, request exactly the selected target/week via `load_week`. Apply via `finish_week`; ignore stale completions and atomically persist validated successful weeks. Serialize profile and cache writes on the owner/worker path so a slower write cannot overwrite newer accepted data. Keep cache on failures; present retry on an uncached failure. Never request a week merely because the date-picker month changes.
4. **Validate on Windows:** run the existing locked workspace checks, then verify first run, last-target restore, cache-first display, filters/favorites, Moscow date boundaries, offline error and recovery, request supersession, and responsive native controls with delayed requests. Profile startup with cached data and measure the release binary with the integration present. Grid, lesson detail presentation and aliases remain issue #3 work.

Snapshot filenames encode the target category, target ID and Moscow Monday. An invalid, oversized, foreign-key or unsupported version is a miss. A successfully downloaded replacement is written through a synced, unique same-directory temporary file and an atomic rename; errors leave the last good file untouched. Retention keeps the current Monday minus 12 weeks through plus 26 weeks, inclusive.

## Reproduce the portable checks

```text
cargo fmt --all -- --check
cargo test -p mpei-core --locked
cargo clippy -p mpei-core --all-targets --locked -- -D warnings
cargo build --release -p mpei-core --locked
cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-msvc -- -D warnings
```

The Windows-target Clippy command on Linux type-checks Windows code but does not link or execute a Windows binary. `reqwest` uses native TLS (Schannel on Windows), without default compression, browser, cookies or HTTP/2 features. Review the real linked release size after the Win32 shell starts using the core; portable-core compilation is not a size or startup measurement.
