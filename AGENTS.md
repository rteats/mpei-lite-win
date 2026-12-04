# Repository agent instructions

Read [experiment requirements](docs/experiment.md), [implementation plan](docs/implementation-plan.md), [glossary](GLOSSARY.md), and relevant ADRs/contracts before implementation. Android behavioral reference: [rteats/mpei-lite at 70d3683](https://github.com/rteats/mpei-lite/tree/70d3683f5f12125f6272311ecbbef29a86c3e62c). Read actual source and regression tests; preserve behavior, not architectural accidents. Do not modify Android in this experiment.

- Work on one independently testable vertical slice per PR, starting with the first unblocked issue. Use stable Rust, a pinned toolchain and committed Cargo.lock. Two crates: portable core and Windows executable.
- Windows 10 22H2 x64 and Windows 11 x64 required; 1809 desirable. Use documented Win32 controls and system visual styles, native keyboard/accessibility/DPI behavior, and Russian UI. No heavy GUI framework. Investigate system dark mode without inventing custom rendering.
- Keep service state and typed API in core; Win32 UI owns presentation and its message loop. One shared async runtime; no blocking networking, parsing or disk I/O on UI thread. Disable only in-flight actions as appropriate; discard stale completions.
- Direct HTTP first; WebView2 only on demand. No browser process for routine background checks. Use trusted origins and legitimate authenticated requests, respect MFA and server expiry.
- Versioned JSON settings and public data, atomic file replacement, bounded reads, DPAPI-protected account-scoped private files. No database unless profiling justifies reopening ADR 0006. No plaintext secrets, cookies, student IDs or private records in diagnostics or fixtures.
- Lazy service initialization; power-aware coalesced background synchronization, no busy waits, unnecessary polling or wake-from-sleep. Measure before fixing intervals.
- TDD for business rules and parsers; use sanitized fixtures. CI never needs real accounts. Run cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked, cargo test --workspace --locked and cargo build --release --locked; follow CI and local Windows validation instructions.
- Profile release builds throughout. Record actual performance evidence in docs/performance/; human-test UX on the existing Windows 10 computer. No separate weak-hardware or Compose Desktop benchmark required. Do not claim compatibility or correctness solely from compilation.
- Preserve standalone distribution; signed update manifests and user-confirmed installation only. No unsigned update fallback. Never put signing keys in source or PR jobs.
- Significant architectural deviations require a documented ADR and user decision when they materially alter agreed constraints. Record limitations, failed checks and unverified live service/UI behavior in PRs. No scope expansion to campus map, Linux or Android migration.

See [development workflow](docs/development-workflow.md) for build/release policy. If requirements conflict, resolve against the accepted contracts and latest ADRs rather than guessing.
