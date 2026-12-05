# Issue #4: native BARS authentication

Base: the published timetable release, commit `f2f7683`, version `2026.12.05.34001`. The [release](https://github.com/rteats/mpei-lite-win/releases/tag/latest) described that commit and its asset metadata matched the release's SHA-256 digest when the branch was cut.

## Behavior and boundaries

- The portable core uses the same native-TLS backend as Schedule, with redirect and replay policy controlled by BARS. It has a fixed HTTPS origin, a narrow path allowlist, bounded payloads and an RFC cookie jar. A credential or code POST is never replayed on a 307/308; a rejected code can be retried only as a new user operation with the returned form. MAX code delivery is a separate GET and respects rate limits.
- A deputy goes through the student-only menu and listing. The own-student link must be unique; a different, duplicate or untrusted student ID stops the flow before following it. Main and Summary must refer to the same student, and both must parse before replacing academic records. Profile, disciplines, activity kinds, grades and attendance are extracted as data, not saved as raw HTML. When Main is verified but Summary is temporarily unavailable, renewed cookies can be saved without replacing the last complete snapshot.
- The Win32 controls, actor, protected vault reads and HTTPS client are lazy. There is no separate runtime or background refresh timer. A generation prevents stale UI completions; disk operations are serialized, and explicit local logout clears the active scope and drains before exit. Cancellation stops in-flight HTTP, not an already completed server action or a disk operation that has started.
- The private vault only publishes one verified account at a time. The active pointer is DPAPI-protected; random directory names and protected envelopes are bound to their scope and file purpose. Records and session are committed together; the opt-in password is separate, and reuse requires a user action. Temporary and final files contain only ciphertext. Account changes unpublish the old scope before authentication; expiry removes the session but not the complete cached snapshot. Explicit logout clears the local files, not a server-side session established elsewhere.
- No BARS credentials, codes, cookies, identities, private HTML, HAR or academic records enter diagnostics. Tests use fictional values; the release smoke holds a loopback proxy connection before any HTTPS exchange with the university.

## Original WebView2 decision (before authorized transport testing)

At the pinned [Android revision](https://github.com/rteats/mpei-lite/tree/70d3683f5f12125f6272311ecbbef29a86c3e62c), the current BARS screen uses its native authentication ViewModel and does not create a WebView. The portable tests reproduce the reference's form and route behavior, including the intermediate post-MFA landing. There is no demonstrated case here requiring a Windows browser, so the original version did not load or package WebView2. See the later correction below.

Reconsider only if an authorized live flow reproducibly requires browser interaction. If that happens, require explicit opt-in, check the installed runtime only then ([Microsoft runtime detection](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution#detect-if-a-webview2-runtime-is-already-installed)), allow only verified HTTPS navigations, and keep the environment isolated and short-lived. Missing runtime must not block native login or cached records. A denial, expired session, unknown identity or malformed academic page is not a reason to bypass the direct-client checks.

## User-authorized live validation still required

On the target Windows laptop, use accounts you're authorized to test, enter credentials only in the native UI, and share outcomes without screenshots containing records or any sensitive artifacts. No local Windows desktop was connected for this pass.

- At 100% and 200%, check tab focus, Russian text, password masking, code submission, Cancel/Retry, and readability at the minimum window size.
- Test ordinary student sign-in and refresh; test deputy own-student navigation separately. Confirm the snapshot matches what the official portal shows without including either identity in notes.
- Test MAX delivery, one incorrect code followed by a valid one, and any alternate legitimate landing encountered. Do not induce rate-limiting or attempt access to a group/student you do not manage.
- Restart with a valid session and with no network. Verify cached freshness, successful retry, expiry sign-in requirement, renewed session cookies on restart, saved-password opt-in/off behavior, sign-in with a different authorized account, and logout followed by restart.
- Record only classifications and timings if a page shape, charset, identity or TLS/proxy failure appears. No real BARS flow, server-side session lifetime, conditional access policy, or Windows 10/11 laptop compatibility is claimed by mocked CI.

On each display scale, close other instances and use the same release profile as the timetable baseline:

```powershell
cargo build --release --locked
powershell -NoProfile -File scripts/Test-Desktop.ps1 -ScheduleProfile
```

Record warm shell and cached Schedule timings, idle memory, and whether BARS creates no controls or vault on Schedule startup. The smoke also times opening an empty BARS tab. Compare runs on the same laptop, with the same resolution, scale and scratch data; hosted Windows measurements are not a substitute.

## Review corrections

- Account cleanup now records a non-private intent beside the vault before touching protected files. Failed deletion of the active pointer, account files, or a saved password keeps the old scope hidden across restart and blocks sign-in and normal exit until **Повторить удаление** succeeds. Schedule-only startup still initializes no BARS controls or client; exit checks the intent without starting HTTPS. If the file system cannot store the intent at all, the app leaves the vault untouched and blocks normal exit in that instance; a forced termination cannot make an unwritable marker durable.
- A new academic snapshot must have matching, concrete semester labels on Main and Summary, with populated report rows or explicit no-data markers inside the expected sections. Duplicate headings, loading stubs and missing semesters are not evidence of an empty period. Named disciplines with unposted marks are still valid.
- Refresh restores the persisted session if the in-memory client is missing or unusable. Local vault, clock, cookie or client-initialization errors do not become confirmed remote expiry or erase the saved session. Only an authenticated refresh observing actual reauthentication or loss of the server session clears it; valid cached records remain available.

## Diagnosing a live failure

Reproduce the failure once, wait for the BARS operation to finish, then open **Приложение → Настройки → Сохранить диагностический архив**. The Settings path field can be selected and copied. The archive's bounded runtime journals now include typed BARS entries with operation, duration, HTTP status where observed, allowlisted route category, network failure classification, and parser or protected-storage outcome. The exporter drains completed entries even if another step is in flight. It never includes credentials, verification codes, cookies, account or student identifiers, URLs, headers, HTML, academic data, or raw exception messages. Diagnostics were added without changing the authentication protocol; fresh evidence is still needed to identify the live failure.

## Login-page 403 investigation (baseline `3b16227`)

Authorized Windows testing returned HTTP 403 in 51 ms during **login-form retrieval**, with no saved session and before sending credentials. Chromium loaded the BARS login page for the user. Per [HTTP semantics](https://www.rfc-editor.org/rfc/rfc9110.html#name-403-forbidden), this is a refusal of the request, not evidence that the password or MAX code was rejected. It does not reveal who applied the rule. A normal HTTPS proxy rejection during CONNECT is separate: the synthetic loopback test returns CONNECT 403 and reqwest reports a connection failure, with no login-page HTTP status. That does not rule out a managed gateway returning an HTTP response after TLS is established.

| Initial request | Windows at `3b16227` | Pinned Android reference |
| --- | --- | --- |
| URL and credentials | Fresh HTTPS GET to the BARS root with trailing slash; no cookies, credentials, query, Origin, Referer, or Ajax header | Same initial URL and application-level separation of GET from credentials; begins with a cleared cookie jar |
| Request headers | Accepts HTML and XHTML. No app-set User-Agent; reqwest gzip feature is off | [BarsHttpClient.kt](https://github.com/rteats/mpei-lite/blob/70d3683f5f12125f6272311ecbbef29a86c3e62c/app/src/main/java/com/rteats/mpeineo/data/BarsHttpClient.kt) additionally lists XML and a wildcard at lower preference. [OkHttp's bridge](https://github.com/square/okhttp/blob/parent-4.12.0/okhttp/src/main/kotlin/okhttp3/internal/http/BridgeInterceptor.kt) supplies its own User-Agent and transparent gzip |
| Proxy | The locked Windows feature tree disables reqwest's OS system-proxy discovery. HTTPS_PROXY/ALL_PROXY and NO_PROXY environment configuration still applies | The app does not set a proxy override; [OkHttp 4.12.0](https://github.com/square/okhttp/blob/parent-4.12.0/okhttp/src/main/kotlin/okhttp3/OkHttpClient.kt) uses the platform proxy selector. [Chromium](https://chromium.googlesource.com/chromium/src/+/HEAD/net/docs/proxy.md) can use Windows settings, PAC and browser policy |
| Protocol | reqwest 0.13.5 with `native-tls-no-alpn`; HTTP/2 feature off. Windows Schannel, ordinary certificate validation | OkHttp defaults to HTTP/2 and HTTP/1.1, with platform TLS/ALPN where available |
| Denial | Stops on the denied GET, without retries or credential submission | Reference enables connection-failure recovery but does not document any permission to retry HTTP 403 |

Verified build features with `cargo tree --locked -e features -i reqwest --target x86_64-pc-windows-msvc` and the [reqwest feature reference](https://docs.rs/reqwest/0.13.5/reqwest/#optional-features). Differences in headers, HTTP version, proxy path, browser state, redirects or gateway rules are plausible but not isolated by Chromium success. The archive had no issuer or policy evidence. Neither the [official BARS help](https://bars.mpei.ru/bars_web/Open/Help/Help) nor the reviewed university guidance documents a required User-Agent, header list, proxy mode or HTTP/2 policy for an unofficial Windows client. The university [strongly discourages third-party mobile clients](https://mpei.ru/Structure/uchchast/icc/ddiisas/Pages/callboard/bars_st3.aspx); that guidance does not establish a universal browser-only server rule or explain this 403.

**Changes:** The app explains that the initial page was denied and no username/password were sent. The journal adds the observed HTTP response version and presence-only HTTPS proxy/environment-exclusion flags, not proxy selection or receipt attribution. These flags never contain endpoints, credentials or exclusion values. No URI, headers, proxy configuration, HTTP version policy, TLS checks, retry or authentication flow changed. No live probes or WebView2 were added.

**Next evidence:** Use the official site in the working browser. If a native client is desired, ask BARS support whether it is permitted and, if so, which access or proxy requirements apply. For comparison, confirm only whether the browser used the same path and network/proxy policy, and optionally its HTTP protocol and login-page status. Do not send headers, proxy URLs, cookies, credentials or a HAR. The university lists BARS support on its official help page and accepts requests from MPEI mailboxes.

## Controlled transport follow-up

An authorized fresh Android login completed through MAX on the same Wi-Fi
without a VPN; Windows Chromium can load the login form. Still, the Windows
app's confirmed refusal is before credentials. Successful native Android
sign-in rules out a blanket browser requirement for that observed flow. It
does not identify the reason for the Windows 403 or establish that both
devices had the same effective route.

**Windows proxy decision.** The locked
[hyper-util 0.1.21 matcher](https://docs.rs/crate/hyper-util/0.1.21/source/src/client/proxy/matcher.rs)
behind [reqwest's `system-proxy`](https://docs.rs/crate/reqwest/0.13.5/source/Cargo.toml.orig)
reads the current user's enabled static Windows Internet Settings
(`ProxyEnable`, `ProxyServer`, `ProxyOverride`) after reading proxy environment
settings. It is not complete Windows proxy discovery: it does not evaluate
PAC/WPAD, and copies a static server string into both HTTP and HTTPS slots
rather than parsing per-scheme settings. Enabling it in the shared reqwest
dependency would also change Schedule proxy discovery. It is not enabled for
this experiment. No proxy override, resolver change or direct fallback was
added. For a meaningful follow-up, first establish whether the Windows
network actually uses manual proxy, setup script or auto-detection
([Windows proxy configuration](https://learn.microsoft.com/en-us/windows/client-management/mdm/networkproxy-csp)).
Report only the type, not addresses or scripts. If managed, use the
administrator-approved route, and confirm any needed proxy support as a
separate change rather than trying alternate paths after a denial.

**Windows diagnostic artifact.** In PR #15's Windows Actions run, download
`bars-transport-diagnostic` and verify the included SHA-256 sums. The
baseline executable is the normal locked build; the other is an opt-in
`cargo build --release --locked --features bars-transport-diagnostics` build.
Neither is published as the rolling release. It is an unsigned development
build, not an update to install over an existing copy. Close running copies.
For an authorized fresh-session test, use an empty disposable
`LOCALAPPDATA` directory in a dedicated PowerShell process. Do not copy
existing BARS state into it. These commands start the app; they do not
perform a login or make a BARS request:

```powershell
$env:LOCALAPPDATA = Join-Path ([IO.Path]::GetTempPath()) ('mpei-bars-local-' + [guid]::NewGuid())
$env:MPEI_BARS_HTTP_PROFILE = 'http2'
Start-Process -FilePath '.\MPEI-Lite-Win-diagnostic.exe' -Wait
```

Open the BARS tab and sign in manually only with an authorized account.
Pick one profile for a planned comparison; no profile is selected or
retried in response to a refusal. Stop on a 403, rate-limit response or
challenge you are not authorized to complete. Export diagnostics via
Settings and report only the login form entry's profile, numeric status,
observed protocol, elapsed time, outcome and configuration-presence flags.
No live tests were run by CI. Do not send a HAR, proxy details, credentials,
codes, cookies or academic data. If a test reaches successful login, use
Logout to clear protected test data; the disposable directory is separate
from normal app data.

| Executable / profile | Difference from diagnostic `baseline` | Synthetic observation | Authorized BARS observation |
| --- | --- | --- | --- |
| Normal / `baseline` | No ALPN in the regular build; HTTP/1.x | Existing proxy CONNECT refusal has no HTTP response status/protocol | Previous 403 before credentials; protocol was not captured in `3b16227` |
| Diagnostic / `baseline` | ALPN advertises only HTTP/1.1 in the feature-enabled executable | HTTP/1.1 403 | Pending |
| Diagnostic / `accept` | HTML `Accept` matches pinned Android; AJAX value unchanged | HTTP/1.1 403 with only HTML preference changed | Pending |
| Diagnostic / `user-agent` | Real `MPEI-Lite-Win/<version>` identity, not OkHttp or a browser | HTTP/1.1 403 with only application identity changed | Pending |
| Diagnostic / `gzip` | Advertise/decode gzip, enforcing the existing decompressed body bound | HTTP/1.1 200, decoded body; oversized synthetic body rejected | Pending |
| Diagnostic / `http2` | Native TLS ALPN offers HTTP/2 and HTTP/1.1 | HTTP/2 403 over loopback TLS | Pending |
| Diagnostic / `standard` | All four standard interoperability options, same proxy policy | HTTP/2 403 over loopback TLS | Pending |

`baseline` is the diagnostic build's fallback for unset or unknown profile
names. Profile names are exported as fixed enum values. The reported HTTP
version is the **observed** response version, not a feature flag; absence
of a status/protocol means no HTTP response was observed. Origin, TLS
certificate/hostname checks, limits and terminal 403 handling are all
unchanged. A status difference across authorized runs is evidence, not proof
of a particular access policy or permission to work around one.

## Explicit WebView2 sign-in

Authorized Windows testing saw HTTP/1.0 403 before native credentials even
with the HTTP/2 candidate; Chromium authenticated over HTTP/1.1 and Windows
proxy settings were off. The successful official browser sequence started
at `/bars_web/Auth/Menu` and redirected to the login form with ReturnURL.
The browser option starts at that official URL without building or editing
ReturnURL, setting request headers or transferring cookies. It does not
replace native login or launch after a native 403. No automated test touches
the live service.

On an authorized Windows computer, download the **bars-webview-diagnostic**
artifact from this draft's Windows Actions run and check its SHA-256 sums.
Use the normal/baseline executable for live testing (or the diagnostic
executable with `MPEI_WEBVIEW_SYNTHETIC` unset); it is an unsigned dev build.
Open the БАРС tab and choose **Вход через WebView2**. If the existing native
account is still present, first use its normal logout if you want to clear it.
The app requires an up-to-date Microsoft Edge WebView2 Runtime. It does
not install the runtime automatically.

1. **First check the page without signing in.** The app opens a separate
   modeless **БАРС — Вход** window. While it loads, resize or open Settings
   in the main window to check responsiveness. Confirm the official login
   form is visible. If startup stalls, leave the main app running for the
   30-second watchdog, then export diagnostics from Settings. For 403 or
   429, stop and export diagnostics without retrying. Report only the
   sanitized BARS stages and outcomes, not credentials or a HAR.
2. If the expected form loads, manually enter your own authorized account
   and complete MAX through the official page. Do not send a HAR or any
   personal data to this project.
3. When the site's authenticated page or role menu is shown, switch back
   to the main window and use **Загрузить оценки**. WebView2 navigates the official student flow and
   Summary in the same authenticated context. A deputy student's list must
   resolve to exactly one student and any redirect to Main must match.
   Main and Summary must validate for the same student and semester before
   the native record view is updated. Official navigation, form submission,
   MAX delivery and rate limiting remain site-controlled. No script fills
   forms, reads authentication cookies or sends a code.
4. Closing the browser, changing tabs, or completing an import closes the
   browser session. Verified records are saved to the active DPAPI scope.
   **Обновить через WebView2** restores a compatible saved session into a
   fresh private profile, opens the official menu and imports automatically
   if the server still accepts the session. **Войти через WebView2** takes
   you through the official flow again when a session is unavailable or
   expired. Use **Выйти** before switching to another account or login
   method. No personal Edge profile is used. Missing/old runtime and failed
   initialization are reported without silently switching transports.

The Android reference's deferred interactive access and verified student
routes are retained. Unlike its WebView, this control does not tweak its
User-Agent, open external schemes or bridge JavaScript messages into Rust.
The host restricts navigation and requested resources to official HTTPS
scope, denies certificate exceptions, downloads, popups and permissions,
uses a unique user-data directory plus InPrivate mode, disables autofill
and password saving, and closes the controller before directory cleanup.
A navigation generation and current-source check discard stale DOM results.
HTTP 403 and 429 stop the session rather than replaying requests. The
five-minute local guard on reopening after a 429 supplements, not
overrides, the site's limits. The existing journal only records allowlisted
browser stage/route, status and outcome; it does not export HTML, script
payloads, codes, URLs, credentials or profile paths.

CI's synthetic WebView uses only an in-app offline HTML fixture. Startup
on Schedule, idle native BARS, WebView process startup, and browser
process teardown are measured separately. Local live login-page, MAX,
ordinary/deputy and real-data rendering are not claimed verified until
tested on Windows.

### Initialization hang at 81f625d

The old WM_COMMAND path ran the WebView2 environment loader inline on
the main window's STA. The environment callback performed controller
creation inline; the controller callback called policy setup, sizing and
initial navigation generically under one error handler. Main window layout
and browser close also entered synchronous COM calls, and the old
watchdog was a WM_TIMER on the same thread. Thus a stalled SDK call
could prevent painting, cancellation, timeout reporting and other main
messages. The authorized report does not name which COM call stalled on
that machine. The synthetic regression injects a stall at controller
creation to reproduce that class of freeze; this is not attribution of
the original hardware stall to that exact call.

The new STA is created only on explicit WebView2 selection, and owns
all browser COM pointers, the modeless window and its Win32 message
pump. No parent/owner links attach the two input queues. Init callbacks
enqueue completions and return before the next stage; window procedures
schedule layout/close instead of entering COM reentrantly. Shell commands,
updates and cancellation cross threads via a wake event and posted
messages, never synchronous calls into the browser. The independent
watchdog records the last initialization call or pending callback with
elapsed time, then releases the native UI even if COM is still blocked.
Diagnostics use only typed stages/outcomes and numeric HRESULTs. A paused
or unresponsive STA is not forcibly terminated and may keep its own
window until it returns; no new browser starts while the old worker owns
the session. The user can exit the main app without waiting on it.
There is no automatic browser relaunch.

Unique per-session profile directories under the app's per-user
`browser-private-v1` directory are durable cleanup intent, not reusable
profiles. When a controller existed, cleanup waits on the browser STA for
WebView2's [BrowserProcessExited event](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/process-related-events#handle-main-browser-process-exited),
which covers release of child processes and the data folder. It retries
briefly on transient Windows file locks and leaves unconfirmed cleanup
for recovery rather than reusing the profile. On restart or retry, browser open takes a file lease and removes known
leftovers before a fresh profile can open. Locked leftovers block a
new browser and remain for retry; restarting never restores a browser
session. The app does not search arbitrary temporary directories for the
untracked profiles of builds before this repair.

Hosted CI uses synthetic offline HTML only. The WebView smoke tests
probe the main window during a blocked controller call, cancel before
controller creation, verify the independent watchdog in the exported
journal, exit while the browser thread is blocked, reopen after a locked
profile is released, verify missing-runtime and browser-process failure,
and check that the actual browser viewport grows with the modeless
window. The official page and physical Windows DPI/keyboard checks still
require an authorized local run: try keyboard focus/Tab in the sign-in
form, moving/resizing the browser, cancel while it loads, and reopening
after successful local cleanup.

### Academic extraction after successful WebView2 sign-in

Authorized Windows testing at merge preview 5811aa1 confirmed initialization,
HTTP 200 on the official login page and the student's Main page, and clean
shutdown. Five Main observations returned `malformed_records`; Summary was
never requested. Native HTTP still returned 403. No transport, login, MAX,
certificate, navigation trust, or DPAPI behavior is changed in this follow-up.

The pinned Android `BarsHtmlParser` and `BarsPageScripts` use the rendered
semester label, recognize a preceding heading for each discipline block, and
map activity fields by row kind without requiring every row to have four
columns. The desktop parser now accepts a concrete scoped widget label when
a selected option is a placeholder, observes the current option rather than
its original HTML attribute, and rejects conflicting concrete semester
evidence. It counts only direct row cells, ignores embedded/collapsed detail,
recognizes legitimate ungraded score rows and retains the native lecturer,
grade and assessment fields. The Summary checks keep the Android compact
header filtering while requiring usable report body rows or an explicit
empty period, a concrete matching semester, and the same verified student.

The WebView adapter receives a tagged JSON value directly from ExecuteScript.
It creates an inert internal DOM snapshot with scripts and input values removed.
A bounded 400 ms recheck (up to eight additional observations) allows the
same document to populate its AJAX tables; it neither reloads nor reauthenticates
and discards stale completions. No raw HTML, URLs, names, semester values,
grades or identifiers reach the journal. Under `browser_extraction`,
`extraction.problem` distinguishes script, size, semester, container, activity
and report errors; `extraction.structure` records only bounded counts and
fixed semester outcomes. Counts are saturated at 255, and `activity_widths`
buckets row sizes 1, 2, 3, 4 and 5+. `retrying` denotes another local DOM
observation, not a network request.

The original authorized DOM is not needed for this work and was not collected.
The differences are reproduced with synthetic markup, not proof that one
particular mismatch caused the live failure. Revalidate on an authorized
Windows account with **Вход через WebView2** then **Загрузить оценки**; on
failure share only the sanitized diagnostic archive, not account data or HTML.


### Protected WebView2 cache and manual refresh

[ADR 0008](adr/0008-protected-webview2-session.md) documents the browser
persistence decision. At CI merge commit `12c59b0`, authorized Windows
testing confirmed the existing WebView2 sign-in and import: Main and
Summary both returned HTTP 200 and verified on their first observation
(12 and 11 ms respectively); nine discipline blocks and headings and
both reports were recognized, semester evidence agreed, and browser
cleanup succeeded. Those results predate session persistence.

For the new unsigned build, import once on an authorized account, close
the app, disconnect or go offline, and open БАРС again: the cached
records and original Moscow timestamp should display without WebView2.
Reconnect while the session is still valid. **Обновить через WebView2**
should finish without entering credentials or MAX again and close the
browser automatically. On genuine expiry, the cached timestamp should
stay unchanged and the button should switch to sign-in. Test ordinary
and deputy accounts separately, and sign out before switching; no
previous records or credentials should remain. If refresh fails on an
otherwise valid session, export only the Settings diagnostic archive.
The new journal stages record cookie restore/export outcomes, not
cookie names, values, student identification or URLs.
