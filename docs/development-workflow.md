# Development and distribution

Accepted Q78–Q87.

## Toolchain and local workflow

Stable Rust pinned with rust-toolchain.toml, x86_64-pc-windows-msvc, committed Cargo.lock and locked dependency resolution. Use ordinary Cargo commands for run, workspace tests, Clippy, formatting and release build. Add PowerShell helpers only where needed for packaging or measurements. Select the workspace desktop executable explicitly if needed.

## CI and releases

All implementation changes through PRs. Windows CI: format check, Clippy, regression tests, release build, dependency vulnerability audit and feasible Windows smoke tests. Use sanitized fixtures rather than live university credentials. Hosted CI does not establish Windows 10 UI compatibility; local validation is necessary.

On successful main merges publish one rolling latest release with MPEI-Lite-Win.exe and update.json plus its signature when update signing infrastructure is ready. Serialize release publishing, embed independent Moscow-time YYYY.MM.DD.N version and Git commit in binary and diagnostics. Do not replace a previously working release with a failed build. Static MSVC runtime where practical; verify standalone execution, no admin or mandatory JVM/.NET/browser; WebView2 optional on demand. No installer initially.

The rolling publisher stages the verified executable, explicitly moves the `latest` Git tag, and updates the release notes using the binary's build identity. During replacement it retains the previous executable under a backup name. GitHub updates the asset, tag and metadata through separate API calls, so interruption during cutover can temporarily leave the canonical download unavailable. A rerun for current main reuses a matching staged asset. A newer successful build stages and verifies its own executable before resuming the cutover. Publication completes before removing the backup and superseded staging assets. `scripts/Test-RollingRelease.ps1` exercises the recovery against a simulated GitHub API without touching releases.

## Updates and security

Automatic update checks, explicit consent to install; download asynchronously, verify signed manifest and executable digest, prevent stale/downgrade installation, replace after exit, recover on failure and preserve user data. Do not restart while sending mail. No paid Authenticode certificate initially; document unsigned binary/SmartScreen limitations. Use protected release signing credentials, never in PRs or repository; key provisioning and exact manifest signature format must be implemented and verified before enabling self-updates. No unsigned fallback. See ADR 0007.

## Optimization and maintenance

Ordinary optimized builds first; measure LTO, stripping and separate debug symbols, speed versus size flags and dependency feature reductions. No packers initially. Use dependency update PRs and vulnerability scanning; test before merging. See [performance protocol](performance/README.md).
