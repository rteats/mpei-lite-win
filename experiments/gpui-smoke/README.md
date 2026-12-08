# Isolated GPUI experiments

This independent Cargo workspace builds synthetic apps. The original issue
#18 counter and keyboard probe uses no MPEI core code at runtime. The issue #20
Schedule experiment reuses the portable core for its embedded timetable; no
fixture opens a BARS/browser session, uses production files, or changes the Windows
release.
See [ADR 0009](../../docs/adr/0009-gpui-shared-presentation.md). Production work
waits for #5 acceptance and review of this evidence.

## Pin and known build caveat

- Exact published package `gpui = "=0.2.2"`; Cargo.lock pins its package
  checksum and transitive graph. The crate's source archive identifies
  `69e2130295c2649963eb639fc70b4f2ee8ea1624` as its VCS origin and marks it
  dirty. Do not equate that checkout with the published artifact.
- GPUI declares [Apache 2.0](https://docs.rs/crate/gpui/0.2.2/source/Cargo.toml.orig).
  This is feasibility, not clearance for distribution: validate third-party
  notices, licenses and baked assets before adopting this graph for release.
- An unrestricted resolution compiled `xattr 0.2.3` against `libc 0.2.191`
  and failed on Linux because the old xattr still names the removed Linux
  ENOATTR alias. This lock preserves `libc 0.2.189` and `mio 1.2.4`, which
  does not require the newer libc. This is a spike workaround, not a reason
  to ship old transitive versions indefinitely. Related:
  [libc ENOATTR discussion](https://github.com/rust-lang/libc/issues/1356).
- This experiment's release flags use thin LTO and symbol stripping; the
  size comparison is against the accepted app's own release profile.

## Repeat the GUI test

From the repository root on x64 Linux (Ubuntu 24.04 in CI):

```sh
cargo build --manifest-path experiments/gpui-smoke/Cargo.toml --release --locked
bash experiments/gpui-smoke/smoke-linux.sh \
  experiments/gpui-smoke/target/release/mpei-gpui-smoke gpui-evidence-linux
```

Install the packages listed in [the workflow](../../.github/workflows/gpui-feasibility.yml).
The harness starts a dedicated Xvfb display, selects the Mesa lavapipe Vulkan
ICD, sends real X11 mouse and keyboard events, resizes the window, captures
the rendered client pixels and checks the expected visual states. It also
asserts synthetic event traces. Do not use the existing-display mode on a
personal desktop. Selenium and model-only tests would not validate this
rendering/input path. Focus the actual X11 window before asking for the
first visible frame: on bare Xvfb without a window manager, the probe
can receive a layout callback yet remain black while unfocused.
The harness treats a trace without matching rendered pixels as failure.
Both harnesses exercise the same synthetic presentation scenario:

1. Schedule is selected by default; click the counter and type `k`.
2. Ctrl+2 selects BARS with empty state; increment its own counter.
3. Ctrl+Tab selects empty Mail, then wraps to Schedule with its original
   counter and keyboard input restored.
4. Ctrl+Shift+Tab wraps back to Mail; Ctrl+1 and Ctrl+3 select their
   respective tabs; clicking BARS restores its independent counter.
5. Return to Schedule, resize wide and then compact, checking visible layout,
   selection and retained state after each transition.

Each capture checks the state swatch, all three tab fills and the layout
badge. The trace confirms synthetic event ordering. This checks shortcut
delivery and in-memory state preservation, not actual Schedule/BARS/Mail
functionality, accessibility semantics or Cyrillic input/IME. The Russian
labels are static, not evidence that Cyrillic keyboard entry works.

On the Debian 13 cloud host, Unix display sockets were unavailable in
the sandbox; the isolated local trial used a loopback-only X11 connection
with Xauthority authentication, Mesa 25.0.7 and llvmpipe. CI uses the
standard isolated Unix Xvfb path.

From an unlocked, interactive x64 Windows desktop:

```powershell
cargo build --manifest-path experiments/gpui-smoke/Cargo.toml --release --locked
./experiments/gpui-smoke/smoke-windows.ps1 `
  -Executable experiments/gpui-smoke/target/release/mpei-gpui-smoke.exe `
  -OutputDirectory gpui-evidence-windows
```

Pass `-BaselineExecutable path/to/accepted/mpei-lite-win.exe` to measure the
accepted Win32 shell on the same host. The baseline uses isolated temporary
application data. Leave the input devices alone during the brief synthetic
interaction; the script moves the pointer, sends a key and resizes its window.
Captured images and traces contain only synthetic data. Use the English
keyboard layout for the ASCII echo step. Optionally require
a DPI with `-ExpectedDpi 96` or `-ExpectedDpi 192`. A script launched without
an interactive desktop cannot supply screenshot evidence.

## What this proves, and what it does not

Linux success proves the **virtual display + GPUI renderer + input automation**
path, not cross-platform parity of the finished app. The hosted Windows job
runs on Server 2022, not Windows 10 22H2 or Windows 11 desktop. It is an
independent runtime check and overhead comparison, not client OS
certification. Run the same script on Windows 10 22H2 x64 and Windows 11 x64
before rollout, then check WebView2, DPAPI, Windows DPI/accessibility, IME,
tray/lifecycle and physical GPU behavior during the actual migration.

## Prior local evidence (Debian 13, x64)

The following evidence predates the extended tab/navigation scenario, at
`7f35fbe`; it verifies only the original counter, keyboard and resize probe.
The release binary was 16,272,600 bytes. The local virtual display recorded
`render 560 360`, `click 1`, `key k`, and `render 800 520`. All four
screenshots passed pixel checks, including the wide-layout badge; the
window shut down normally on Escape. GPUI reported the actual selected
software device as `llvmpipe (LLVM 19.1.7, 256 bits)`. This size and device
are Linux observations, not the Windows executable's footprint.

A preliminary `cargo metadata --filter-platform` view of the spike resolves
hundreds of packages (roughly 539 nodes on Linux and 478 on Windows, including
the fixture/build-time graph). The metadata scan identified normal
permissive and dual-license options, with one Mozilla Public License 2.0
entry in the Linux graph. Check the actual shipped contents, applicable
license choices and notices before production pinning. This fixture does
not add any of those packages to the normal app's Cargo.lock.

## Issue #20: fixture timetable

The separate `mpei-gpui-schedule` binary keeps the original counter binary for
before/after comparisons. It links the existing `mpei-core`, parses the
embedded synthetic response through `parse_week`, then projects the core's
`timetable_rows` before entering GPUI. The window owns selection, tab and panel
state. It uses no HTTP, credentials, private cache, or production adapter.
Fixture parsing and optional harness trace I/O are outside the UI event loop.

The experiment has three fixed weeks, with a clock on a Sunday UTC / Monday
Moscow boundary. Next/previous and Today are also available via Page Down,
Page Up and Home. Click an occupied cell, or use the arrow keys and Enter,
to open details. A shared-time cell opens the list with both lessons; Escape
returns from a lesson to the same highlighted list entry, or closes the panel.
Up/Down and Enter operate the grouped list, and timetable arrows scroll a newly
selected cell into view if needed. Ctrl+1/2/3 and
Ctrl+[Shift+]Tab switch services without discarding Schedule state. BARS
and Mail are placeholders. Ctrl+Q closes this experiment.

```sh
cargo build --manifest-path experiments/gpui-smoke/Cargo.toml --release --locked
bash experiments/gpui-smoke/smoke-linux.sh --schedule \
  experiments/gpui-smoke/target/release/mpei-gpui-schedule gpui-evidence-schedule-linux
```

This harness repeats the proved X11/Vulkan path and saves actual client frames,
event traces, and the last frame on a failed pixel check. It checks Sunday,
an off-period start and two lessons in the 20:30 slot, mouse and keyboard week
changes, fixed Today, service state restoration, compact/wide/compact, and
keyboard selection that reveals the 20:30 slot in the 680×500 minimum client.
It also checks the second lesson is highlighted when returning to its group.
The hosted Windows Schedule smoke checks window launch, week/slot keyboard
navigation and tab restoration; Linux supplies the screenshot/pixel evidence.
The Windows 10/11 desktop, DPI, IME, accessibility and physical-GPU gates
remain separate. No changes are made to Win32, the release, or the #5 gate.

## Issue #22: fixture target search

The Schedule binary now starts in an unauthenticated search. Type ТЕСТ-01,
a mixed-script equivalent, or Т-206; select a group, lecturer, or room with
Up/Down and Enter or by clicking. Ctrl+F (or the timetable's search button)
returns to the same query, filter and highlighted result. Escape returns
to the existing timetable when one has been opened. A different target
starts on its own current fixture week and clears the old lesson selection.

A small embedded index supplies immediate results. Core search ranking and
request tokens are shared with Win32. The fake worker is deterministic:
unfiltered requests are slower than filtered requests, lecturer requests
report an error, and group ТЕСТ-02 is only discovered after a successful
response. Nothing contacts the university, reads credentials or persists
the search profile. The X11 script checks editable input including a
mixed Cyrillic/Latin query, out-of-order completion, empty and offline
results, selection and compact/wide restoration before replaying the
original timetable scenarios. Hosted Windows checks ASCII search and
timetable navigation; client input/IME and accessibility remain unverified.

## Issue #24: favorite and recent fixture schedules

Search results offer **В избранное**. Use **Имя** on a favorite (or F2 on
its highlighted target) to give it a display name; save an empty field
to restore the original. Ctrl+D toggles the highlighted favorite. Clear the
query to see recently opened schedules in newest-first order. Up/Down and
Enter also work for the saved targets. Search filters still apply, and a
favorite changes only the display name, not the timetable's target identity.

The binary is in-memory by default. The profile smoke passes a fresh
temporary directory explicitly and exercises relaunch and invalid-profile
recovery. Only direct temporary directories named `mpei-gpui-profile.*`
are accepted; no production profile is discovered. The portable core
enforces its bounded versioned format and atomic writes. A single worker
serializes profile snapshots in UI order. Never test with real data.

```sh
bash experiments/gpui-smoke/smoke-linux.sh --profile \
  experiments/gpui-smoke/target/release/mpei-gpui-schedule gpui-evidence-profile-linux
```

## Disposable update window (#39)

Build and open the standalone test window (not the installed app):

```sh
cargo build --manifest-path experiments/gpui-smoke/Cargo.toml --release --locked --bin mpei-gpui-updater
experiments/gpui-smoke/target/release/mpei-gpui-updater
```

The window checks automatically. Choose **Позже** to leave the synthetic installation
unchanged or **Обновить** to apply the authenticated fixture. Two tiny programs
with distinct compiled versions are embedded at build time. The old one runs
while the offer is displayed. The sealed worker verifies the staged bytes, then
the demo waits for the old process to exit before promoting into its own
temporary executable path. The current version changes only after the new
process itself reports the expected version. `--failed-relaunch` exercises a
new process that fails at startup; the controller restores and checks the old
copy once. `--unsigned`, `--wrong-key`, `--tampered` and `--none` demonstrate rejection or lack of an offer.

Closing the demo removes its temporary files, and re-opening starts a new
old-version rehearsal. The fixture accepts no launch paths, commands, real
files, feed or credentials. Existing proof tests establish the worker's
independent-process recovery; the demo invokes that same worker logic off the
UI thread. This is not a power-loss test or a test of a real Windows install.

On Linux, `smoke-update-linux.sh <binary> <evidence-directory>` drives actual
keyboard and mouse input, confirms a stale result is ignored, validates the
old-exit → replacement → new-launch sequence and captures the rollback state.
Hosted Windows runs both genuine process tests and a GPUI startup/close smoke.

### Offline publisher and trust (#43)

A one-shot child of the compiled fixture runs in publisher mode before the
window opens. It generates an ephemeral key in memory, supplies its public
trust value on a separate pipe, writes bounded manifest/signature/build fields
to the bundle pipe, and exits. The private key never reaches the UI process,
disk, source, or a CI artifact. The window owns the received packet read-only
and uses the existing verifier on its worker thread; it never signs an offer.
This is a trusted local bootstrap for test data, not a production trust
anchor, update transport, or public feed.

## Direct Schedule date selection (#46)

Click the week range or press **Ctrl+G** on the timetable. Browse months with
Page Up / Page Down and select a day with arrows or mouse. Enter or
**Открыть неделю** opens the selected date's Moscow week. Escape or **Отмена**
returns to the previous timetable and lesson without loading another week.
Dates outside the embedded fixture data show a labeled empty timetable for
the same target; no live data is loaded. The X11 Schedule test drives
cancellation, the September/October boundary and return to Today.

## Current-week cache refresh (#48)

The optional `smoke-linux.sh --cache` mode creates a saved synthetic profile
and a real bounded ScheduleStore snapshot under a harness-owned temporary
directory before opening the window. Cached lessons stay selectable during
refresh and after a synthetic outage; Retry or **F5** requests a fresh fixture.
The portable request token rejects a reply after the tester changes group or
week. Successful updates go through a serialized cache writer. No endpoint,
real profile or default production path is used. Cache retention and historic
days are outside this fixed current-week test.

## Copy a timetable slot (#50)

With a timetable slot selected, use **Ctrl+C** to copy every lesson in that
slot, even when one lesson is open in the details panel. The text follows the
existing Schedule format, with the date, Moscow time and full available fields.
An empty selection leaves the clipboard unchanged. In search or alias editing,
the input retains its ordinary selected-text copy behavior. The Linux Schedule
smoke uses `xclip` on its isolated display to verify the exact synthetic text.

## Related room and lecturer schedules (#52)

In lesson details, an underlined room or lecturer opens its own timetable
on the displayed Moscow week. Click it or focus it with **Tab** (reverse with
**Shift+Tab**) and press **Enter** or **Space**. Missing or unmatched names
are plain text; the isolated client only links unambiguous synthetic targets.

## Two-build GPUI Schedule update rehearsal (#54)

This is the actual fixture-backed Schedule UI on both sides of the restart,
not the separate updater demo. Build the locked release normally and copy
`mpei-gpui-schedule` (or its `.exe`) as the old fixture. With
`MPEI_SCHEDULE_FIXTURE_VERSION=2026.12.07.2`, rebuild the same binary and
copy it as the candidate. Keep both separate from the shared target path.

The rehearsal supervisor creates a disposable installation and a separate
disposable Schedule profile. It signs the newer fixture offline with a fresh
in-memory key and gives the app the independent public trust input. The app
can only opt into this fixture under the supervisor's temporary location;
normal launches never read a fixture feed. The proof uses the existing 64 MiB
verifier bound for both signed payloads and staged executables.

- Linux: `bash smoke-app-update-linux.sh <supervisor> <old> <new> <evidence>`
- Windows: `.\smoke-windows.ps1 -Schedule -NoScreenshots -Executable <old> -UpdateSupervisor <supervisor> -UpdateCandidate <new> -OutputDirectory <evidence>`

Each run proves signature rejection, declining without replacement, explicit
consent and process exit before replacement, launch of the compiled newer
version with the same profile, and rollback after an injected startup failure.
Hosted Windows is not Windows 10/11 device acceptance. These fixture builds
have no production feed, trusted production key, or public distribution.

## Rehearse BARS sign-in without the university

The opt-in `bars-login-fixture` build drives the existing portable BARS client
through an in-process fake. No network client or real account is available.
Use only the invented login `fixture` and password `demo-pass` in this test.

```sh
cargo build --manifest-path experiments/gpui-smoke/Cargo.toml --release --locked --features bars-login-fixture --bin mpei-gpui-schedule
bash experiments/gpui-smoke/smoke-linux.sh --bars-login experiments/gpui-smoke/target/release/mpei-gpui-schedule /tmp/gpui-bars-evidence
```

The test rehearses explicit delivery, cancellation, a rejected code and
a fresh confirmation with invented digits. No actual code is sent, no real
session is opened, and no grades are shown or saved.
The `--bars-limited` case rehearses delivery rate limiting; sign-in refusal
and rejected-password cases use `--bars-refusal` and `--bars-rejected`.
The public Schedule feature excludes this entire fixture even if both build
features are selected.
