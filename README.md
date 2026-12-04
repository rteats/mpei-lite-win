# MPEI Lite Win

Experimental low-overhead Windows desktop companion to [MPEI Lite Android](https://github.com/rteats/mpei-lite). Rust, native Win32, Windows 10/11 x64. Planned features: Schedule, BARS, university Mail, settings, diagnostics, notifications and updates. Campus map excluded.

**Status:** native foundation. The shell opens to Schedule with BARS and Mail tabs, settings, and diagnostic export. University services are planned for later milestones.

On Windows x64, run `cargo run --locked -p mpei-lite-win` or build the standalone executable with `cargo build --release --locked`. The app stores its settings and diagnostic files in `%LOCALAPPDATA%\MPEI Lite Win`. Use **Приложение → Настройки** to export a diagnostic ZIP, and **Проверить отзывчивость** in Schedule to simulate slow network and disk work.

Start with [experiment requirements](docs/experiment.md), [implementation plan](docs/implementation-plan.md), [open issues](https://github.com/rteats/mpei-lite-win/issues) and [agent instructions](AGENTS.md). Detailed behavior: [Schedule](docs/schedule-contract.md), [BARS](docs/bars-contract.md), [Mail](docs/mail-contract.md), [storage/lifecycle](docs/storage-lifecycle-contract.md). [Performance protocol](docs/performance/README.md), [development workflow](docs/development-workflow.md), [architecture decisions](docs/adr), [glossary](GLOSSARY.md).

Development and native validation take place on Windows; no Android migration is part of this experiment.
