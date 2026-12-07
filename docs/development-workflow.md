# Development and distribution

Accepted Q78–Q87.

## Toolchain and local workflow

Stable Rust pinned with rust-toolchain.toml, x86_64-pc-windows-msvc, committed Cargo.lock and locked dependency resolution. Use ordinary Cargo commands for run, workspace tests, Clippy, formatting and release build. Add PowerShell helpers only where needed for packaging or measurements. Select the workspace desktop executable explicitly if needed.

## CI and releases

All implementation changes through PRs. Windows CI: format check, Clippy, regression tests, release build, dependency vulnerability audit and feasible Windows smoke tests. Use sanitized fixtures rather than live university credentials. Hosted CI does not establish Windows 10 UI compatibility; local validation is necessary.

The rolling Latest Windows download is the standalone GPUI Schedule executable
`MPEI-Lite-Win.exe`, with `update.json` and `update.json.sig`. There is no
maintained Win32 download and no installer. Pushes to `main` start the
[GPUI release workflow](gpui-public-schedule.md#publish-a-sealed-update). It builds
the exact commit, sets its Moscow-time version, and signs it in the main-only
release environment. Pull requests cannot publish. A manual run on `main`
is available for recovery.

The publisher verifies the full staged bundle, then promotes the executable,
signature and manifest. Mixed assets fail verification during an interruption.
A temporary copy of the previous executable is available during recovery; it
is not a separate release. The no-write publisher tests cover retries and
stale versions. The first release is not complete until an older signed GPUI
build can install a newer published build from inside the app with consent.

## Updates and security

Automatic update checks, explicit consent to install; download asynchronously, verify signed manifest and executable digest, prevent stale/downgrade installation, replace after exit, recover on failure and preserve user data. Do not restart while sending mail. No paid Authenticode certificate initially; document unsigned binary/SmartScreen limitations. Use protected release signing credentials, never in PRs or repository; key provisioning and exact manifest signature format must be implemented and verified before enabling self-updates. No unsigned fallback. See ADR 0007.

## Optimization and maintenance

Ordinary optimized builds first; measure LTO, stripping and separate debug symbols, speed versus size flags and dependency feature reductions. No packers initially. Use dependency update PRs and vulnerability scanning; test before merging. See [performance protocol](performance/README.md).
