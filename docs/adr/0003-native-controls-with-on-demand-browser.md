# Use native controls with an on-demand browser fallback

Use traditional Win32 system controls for the desktop shell, with custom drawing only where necessary. Direct HTTP is the default for university service interactions; WebView2 is permitted when authentication or other genuinely browser-dependent functionality requires it, and must not be initialized for ordinary schedule viewing.

The trade-off is a Windows-specific presentation layer in exchange for low overhead and conventional desktop interactions. Mature portable libraries are preferred for service logic where appropriate; dependency minimization must not compromise correctness or security.
