# MPEI Lite for Windows

Standalone Windows x64 app for public MPEI timetables, built with GPUI. No MPEI account is required. BARS and university Mail are not in the current release.

[Download MPEI-Lite-Win.exe](https://github.com/rteats/mpei-lite-win/releases/download/latest/MPEI-Lite-Win.exe), open it, and search for your group. Select it to see the timetable. The first download is not Authenticode-signed; see the [release notes and notices](https://github.com/rteats/mpei-lite-win/releases/tag/latest).

Already using the released app? Press **Ctrl+U** to check for a signed update. Choose **Update** if one is available, or **Later** to keep your current version.

In Schedule, **Ctrl+C** copies the selected time slot. To copy just one lesson, open its details and click **Копировать** or press **Ctrl+Shift+C**.

## Development

- [Build and test the GPUI Schedule app](docs/gpui-public-schedule.md). Local builds do not use the live updater by default.
- [Project requirements](docs/experiment.md), [implementation plan](docs/implementation-plan.md), [open issues](https://github.com/rteats/mpei-lite-win/issues) and [agent instructions](AGENTS.md).
- [Contracts: Schedule](docs/schedule-contract.md), [BARS](docs/bars-contract.md), [Mail](docs/mail-contract.md), [storage and lifecycle](docs/storage-lifecycle-contract.md).
- [Performance](docs/performance/README.md), [development workflow](docs/development-workflow.md), [architecture](docs/adr), [glossary](GLOSSARY.md).
- [MPEI Lite Android](https://github.com/rteats/mpei-lite) is a separate project.
