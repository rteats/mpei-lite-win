# Mail behavior contract

Reference: Android revision [70d3683](https://github.com/rteats/mpei-lite/tree/70d3683f5f12125f6272311ecbbef29a86c3e62c). Relevant sources include OwaNativeLogin, OwaMailRepository, OwaMailFolders, OwaComposeProtocol, OwaRecipientDirectory, MailComposeController, MailViewModel and MailNotifications.

- Traditional three-pane layout: folders, message list and reading pane, resizable dividers and persistent selection.
- Port existing university OWA protocol; direct HTTP first, browser authentication fallback only as needed. Investigate alternatives only if reliability or efficiency warrants it.
- Dynamic folder discovery, Inbox, Sent, Drafts, Deleted, Junk and supported custom folders; paginate and load on demand, never download the whole mailbox at startup.
- Native RichEdit for ordinary messages with safe content conversion; explicit sanitized HTML view via WebView2 when needed. No scripts, arbitrary network requests, or automatic remote images from message content.
- Separate native compose window, preserving recipient suggestions, To/CC/BCC, subject, body and attachments. One main application instance still applies.
- Automatically persist account-scoped drafts securely; warn if an attached file is missing or moved.
- Native open/save dialogs, drag-and-drop, associated application opening and configurable download location. Async transfer with progress for large files.
- Disable Send while in flight; distinguish confirmed success, confirmed failure and uncertain delivery. Never automatically retry an ambiguous send; inspect Sent when possible before offering a retry.
- Immediate cached search and server search where supported, pagination and explicit offline coverage limits.
- Account-specific new-mail checkpoint; first sync establishes baseline; native notifications separately toggleable from BARS, click opens message; privacy setting can hide sender and subject. Follow ADR 0005 for background cadence.
- One active university mailbox and one active BARS account; secure switching/logout; no general-purpose multi-account mail client.

## Acceptance examples

- A send timeout after server acceptance does not automatically send twice.
- A draft survives restart and never appears under a different mailbox.
- Changing folders during an outstanding request cannot populate the wrong folder.
- Untrusted HTML cannot execute scripts or load tracking images by default.
- First successful sync does not notify for all existing messages.
- Mail remains usable without WebView2 where the direct HTTP and native reading paths suffice.

Native RichEdit fidelity, server-side search, push availability and Windows notification activation require implementation-time validation.
