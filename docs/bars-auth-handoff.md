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
