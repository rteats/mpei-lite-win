# Issue #4: native BARS authentication

Base: the published timetable release, commit `f2f7683`, version `2026.12.05.34001`. The [release](https://github.com/rteats/mpei-lite-win/releases/tag/latest) described that commit and its asset metadata matched the release's SHA-256 digest when the branch was cut.

## Behavior and boundaries

- The portable core uses the same native-TLS backend as Schedule, with redirect and replay policy controlled by BARS. It has a fixed HTTPS origin, a narrow path allowlist, bounded payloads and an RFC cookie jar. A credential or code POST is never replayed on a 307/308; a rejected code can be retried only as a new user operation with the returned form. MAX code delivery is a separate GET and respects rate limits.
- A deputy goes through the student-only menu and listing. The own-student link must be unique; a different, duplicate or untrusted student ID stops the flow before following it. Main and Summary must refer to the same student, and both must parse before replacing academic records. Profile, disciplines, activity kinds, grades and attendance are extracted as data, not saved as raw HTML. When Main is verified but Summary is temporarily unavailable, renewed cookies can be saved without replacing the last complete snapshot.
- The Win32 controls, actor, protected vault reads and HTTPS client are lazy. There is no separate runtime or background refresh timer. A generation prevents stale UI completions; disk operations are serialized, and explicit local logout clears the active scope and drains before exit. Cancellation stops in-flight HTTP, not an already completed server action or a disk operation that has started.
- The private vault only publishes one verified account at a time. The active pointer is DPAPI-protected; random directory names and protected envelopes are bound to their scope and file purpose. Records and session are committed together; the opt-in password is separate, and reuse requires a user action. Temporary and final files contain only ciphertext. Account changes unpublish the old scope before authentication; expiry removes the session but not the complete cached snapshot. Explicit logout clears the local files, not a server-side session established elsewhere.
- No BARS credentials, codes, cookies, identities, private HTML, HAR or academic records enter diagnostics. Tests use fictional values; the release smoke holds a loopback proxy connection before any HTTPS exchange with the university.

## WebView2 decision

At the pinned [Android revision](https://github.com/rteats/mpei-lite/tree/70d3683f5f12125f6272311ecbbef29a86c3e62c), the current BARS screen uses its native authentication ViewModel and does not create a WebView. The portable tests reproduce the reference's form and route behavior, including the intermediate post-MFA landing. There is no demonstrated case here requiring a Windows browser, so this draft does not load or package WebView2.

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
