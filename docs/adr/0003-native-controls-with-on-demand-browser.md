# Use native controls with an on-demand browser fallback

**Status:** The Win32-only presentation clause is superseded by [ADR 0009](0009-gpui-shared-presentation.md). This ADR still governs on-demand browser use. The accepted Windows release keeps native Win32 controls while GPUI feasibility and parity are tested.

## Original decision

Use traditional Win32 system controls for the desktop shell, with custom drawing only where necessary. Direct HTTP is the default for university service interactions; WebView2 is permitted when authentication or other genuinely browser-dependent functionality requires it, and must not be initialized for ordinary schedule viewing.

The Win32 baseline trade-off is a Windows-specific presentation layer in exchange for low overhead and conventional desktop interactions. Mature portable libraries are preferred for service logic where appropriate; dependency minimization must not compromise correctness or security.
