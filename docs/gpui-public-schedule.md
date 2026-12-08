# GPUI public Schedule

Build the actual Schedule client from the repository root:

```text
cargo build --manifest-path experiments/gpui-smoke/Cargo.toml --release --locked --features public-schedule --bin mpei-gpui-schedule
```

Open the app, type a group name or code, choose a result, and use the week buttons or Page Up and Page Down. The app uses the existing unauthenticated Schedule API. Today or Home
uses the current Moscow week, even if the app has stayed open overnight. A failed week request offers Retry; an empty valid week isn't treated as a failed request. There is no request until search or week selection, and no dummy timetable or fixtures in the public UI. The program restores its last selected group at the next launch. If its current
week was loaded successfully before, the cached timetable appears while the app
refreshes. A failed refresh keeps lessons readable and shows the previous
retrieval time in Moscow time. A previously viewed historical week in the
Schedule retention window opens directly from the saved copy, without waiting
for a request. Upcoming weeks you have already viewed within the retention
window also stay readable while refreshing and when the refresh fails.
An uncached week still uses the service. Use Refresh or Ctrl+R
to check the open timetable without changing weeks. A locally built
application is not a published release.

CI builds without the public feature for the UI tests. Its `--schedule-wire-test` mode sends bounded invented JSON through the existing parser without network access, and uses the same search UI, selection, and stale request handling. The normal fixture mode and its tests are unchanged. The public feature disables fixture selection, the fixture updater, and trace output. Hosted CI links but does not run the public executable or contact the university.

## In-app Windows updates

A designated Windows build embeds its independent Moscow release version (`MPEI_GPUI_RELEASE_VERSION`) and 32-byte Ed25519 **public** key as 64 hex digits (`MPEI_GPUI_UPDATE_PUBLIC_KEY_HEX`). Configure these at build time only, with the public Schedule feature. The private key never goes into app builds, PR jobs, assets, or source. Without a trusted build configuration there is no live update. The test-only build feature is excluded from distribution.

The app reads the fixed repository's rolling release assets `update.json`, `update.json.sig` (64 raw signature bytes), and `MPEI-Lite-Win.exe`. It authenticates and bounds metadata before fetching the executable, verifies its digest and size, and allows explicit **Later** or **Update**. The app copies itself as an update worker into a unique staging directory beside the installed executable. The worker verifies the candidate again and waits on the original process before atomic replacement. It keeps a backup until the new process acknowledges its compiled version; if it cannot start, the worker restores and reopens the prior executable. If the folder is unwritable, the current app stays open or is reopened without changing its bytes. Unexpected or interrupted recovery leaves the backup rather than guessing.

The app stores Schedule preferences and public timetable snapshots in its own local app-data folder, separate from Win32. Protected signing, publication, real client verification, and the initial download remain separate from fixture CI.

### Rolling download cutover

The owner selected GPUI as the only maintained Windows download in #45.
The cutover retires automatic Win32 publication. Do not create a Win32
archive download or replace the current bundle before GPUI is verified.
The GPUI updater still restores the previous executable if an update fails.

Build with only `public-schedule`. Set `MPEI_GPUI_RELEASE_COMMIT` to the exact
source commit in addition to the public key and release version. A partial
trust configuration is a build error; a build without trust has no updater.
The three values are embedded together so the signer can reject a binary that
doesn't match the intended source, version, or trust anchor. Only approved build
provenance establishes where the executable actually came from.

On the protected signing computer, seal each independently versioned build:

```text
python3 experiments/gpui-smoke/gpui-release-assets.py --executable PATH_TO_EXE --version VERSION --commit SOURCE_COMMIT --public-key PUBLIC_KEY_HEX --key-file PROTECTED_PEM --output NEW_DIRECTORY
```

This creates only `MPEI-Lite-Win.exe`, `update.json`, and `update.json.sig`,
and verifies the detached signature against the independently supplied public
key before writing the bundle. Keep the key file off the build computer,
repository, CI pull requests, chats, and artifacts. The initial download is
not Authenticode-signed; do not bypass SmartScreen.

GPUI is the only Windows release. During the first rollout the versioned
starter was kept to test the signed update from the real feed. Temporary
transaction backups are not an additional Win32 download.

### Publish a sealed update

Verify the bundle without contacting GitHub first:

```text
python3 experiments/gpui-smoke/gpui_publish.py --bundle BUNDLE --version VERSION --commit SOURCE_COMMIT --public-key PUBLIC_KEY_HEX
```

Only an authenticated, authorized release executor may add `--apply`. Run
one publication at a time, from the exact current main commit after Win32
publication has been retired. The publisher checks the sealed bundle again,
then verifies all staged asset hashes before moving any canonical asset.
It serves the signed manifest last: a reader seeing partly replaced assets
cannot install an update. If an API request is interrupted, rerun with the
same verified bundle. Previous bytes are temporary transaction assets, not
a maintained Win32 download.

For first acceptance only, run the first GPUI publication with
`--retain-starter`. Publish the newer signed build normally. The generated
GPUI test executable stays available at its versioned filename while the
ordinary download and updater point at the newer build. Verify the app finds,
installs, and opens that newer build with consent before sending a test link.

The **Publish signed GPUI release** workflow runs on pushes to this repository's
`main` branch. A manual run on `main` remains available for recovery. Only a
manual run can opt into a retained starter. It builds on Windows with the public repository variable
`GPUI_UPDATE_PUBLIC_KEY_HEX`. Only the protected `gpui-release` environment
supplies `GPUI_UPDATE_PRIVATE_KEY_PEM` to the separate signing step. Set the
environment to allow deployments from main only before storing the key. PRs,
non-main refs (including tags), and other repositories cannot publish. Do not copy the
private key into a repository variable, chat, or a PR artifact.
