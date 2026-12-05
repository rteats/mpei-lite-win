# Protect BARS WebView2 sessions without retaining its browser profile

## Decision

Use the existing serialized current-user DPAPI vault, not a persistent
WebView2 user-data directory or a second HTTP cookie jar. A verified
WebView2 import atomically replaces the academic snapshot and optional
browser session in the same opaque account scope. Existing native
records remain readable and browser data is not interpreted as a native
HTTP session or saved password. First BARS open reads disk asynchronously
and does not start WebView2 or a network request for a browser account.

The browser STA uses Microsoft's supported
[Win32 CookieManager API](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2cookiemanager)
to read a bounded set of exact BARS host cookies only after verified Main
and Summary. On manual refresh, restore compatible unexpired cookies
into a new isolated InPrivate profile before navigating to the official
menu. Keep the cookie path, expiry and HttpOnly; require Secure and at
least SameSite=Lax. Session-only cookies stay session-only in WebView2;
the app can reopen them from DPAPI until the server rejects the session.
No profile databases, passwords, DOM storage or browser history are
serialized. There is no automatic login or repeated MAX submission.

A verified refresh can renew cookies and the snapshot. Transient errors,
unknown pages, parser rejection, access denial and rate limiting do not
erase the last verified snapshot. Confirmed expiry retires the cookies
but leaves the snapshot and freshness timestamp. The authenticated student
must match the active snapshot, in addition to the pre-existing Main and
Summary identity/semester checks; users must log out before switching
accounts or transports.

## Cleanup and limits

Keep the existing independent STA/watchdog, process-exit event and profile
lease. Continue tearing down WebView2 after import, cancellation or tab
change. Logout writes the existing durable cleanup marker before deleting
both the protected scope and any residual ephemeral profile directories.
If either cleanup fails, the worker stays quarantined across restart and
normal exit does not silently acknowledge success. No browser is started
to perform cleanup. A stuck directory left by interruption is retried
under the lease; no process is killed by the application.

The browser is still only loaded by explicit BARS interaction. The hosted
tests use a real runtime and a synthetic session-only cookie; they cannot
establish how long an authorized BARS session lasts, whether the server
requires additional browser-local state, or whether every authorized
account can refresh without MAX on the live service. If a valid session
cannot be restored from cookies alone, retain the protected snapshot and
use the official interactive sign-in, not a bypass or native HTTP replay.
