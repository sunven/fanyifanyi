# The Screenshot Translation session owns the window handoff

## GPUI migration

The lifetime and handoff decisions below still apply after ADR-0007 and ADR-0008.
GPUI passes the capture and text directly in Rust; query fields, local storage,
JavaScript cancellation, hidden-child readiness and the native ownership registry
describe the earlier Tauri implementation. `Capture` now owns a private temporary
directory, shared with the reader through `Arc`. The screenshot module calls GPUI
windows directly, without a separate window seam. Successful reader creation is
followed by history scheduling and selection closure in the same synchronous update;
failure retains the selection for retry. Cancellation invalidates pending results,
while native OCR may finish using its own capture reference. Closing the main
window now hides or minimizes it and keeps screenshot windows and tasks alive;
the old close-all behavior below does not apply to GPUI.

## Original decision

Screenshot Translation keeps two handoffs: the selection window receives the capture through query fields, and the Translation Overlay receives its text, capture reference, and selection bounds through one-time local storage. Both stay inside the session module. Callers start a capture, reveal the selection window, submit a CSS rectangle, cancel, discard the capture, or read the overlay content or prepare its measured layout. They do not see scale, physical size, logical origin, storage keys, or label prefixes. They do not show, focus, or destroy the selection window.

The rectangle operation turns that CSS rectangle into a physical image region, asks the OCR adapter for text, runs Screenshot Translation, creates the Translation Overlay hidden, and waits for the child to measure its content and report readiness before showing and focusing it. The overlay keeps readable selection bounds or expands within the monitor work area. On success the session transfers capture ownership to the overlay before destroying the selection window. On failure it leaves the selection window up and lets the failure through. The session does not choose the words for that failure. Vision's Y-axis flip stays in the OCR adapter, on the screenshot-to-text seam from ADR-0001. A change to how a selection becomes an overlay has one locality.

The session also owns the lifetime around that handoff. Reveal runs from the selection window, because only that window can tell that it is visible: show the selection window, show the app window, then focus the selection window. Cancel stops waiting for OCR or translation in JavaScript and voids late results. It releases the capture and destroys the selection window. If a hidden Translation Overlay is still being created, cancel immediately hides the selection window and cleans the child before destroying its parent. A Translation Overlay that is already displayed is not rolled back. Native OCR or provider work may still complete in the background; cancellation does not promise to interrupt those native operations. The selection surface receives recognizing, translating, and opening progress stages and keeps cancellation accessible in its loading layer. Closing the app window destroys selection windows and Translation Overlays before the app window itself. The app window only binds and unbinds that close. The Translation Overlay still closes itself. Native window destruction releases its capture, so switching to the original remains possible after the selection window closes. A screenshot-specific native store tracks the owning window: cleanup by a former owner is a no-op, failed handoffs leave the selection owning the file for retry, and destroying the app window releases every registered capture. Image loading does not delay readiness; a failed original image leaves the translation usable. The selection surface only draws the rectangle, the Selection Toolbar, loading, and a reported failure. A rectangle too small to offer the toolbar is simply not submitted; the session does not reject it. There is no separate window seam. The session calls platform windows directly.

Desk Translation remains the name for typed translation. The app window is not Desk Translation.

## Considered Options

- One channel for both windows, either all query fields or all local storage: rejected because the existing handoff is not what has been breaking.
- Exporting the scale conversion and the overlay rectangle as their own operations: rejected because tests would keep missing the join, and the selection window would still learn physical coordinates.
- Moving Vision's Y-axis flip into the session: rejected because the OCR adapter owns Vision's coordinate space.
- Leaving show, focus, and destroy in the selection surface: rejected because the flash, the overlay lifetime, and the loading state each had to be fixed in a different caller.
- A new window seam with a platform adapter and a test adapter: rejected because callers would learn another interface, and the platform fake already sits inside the session tests.
- Letting a submit finish after cancel and still open the Translation Overlay: rejected because that join is where a late result leaks out of the session.
- Rolling back a Translation Overlay that cancel lost the race to: rejected because the overlay is already the result the user is reading.
- Teaching the session the toolbar's minimum size: rejected because that threshold only decides whether the Selection Toolbar is drawn.

## Consequences

- Tests for reveal order, destroy on success, keeping the window on failure, cancel voiding an in-flight submit, and app-window close live on the session. The selection surface tests loading, painting a reported failure, and that Escape cancels. The app window tests only that close is bound and unbound. Overlay layout and readiness tests live on the session; view switching, scrolling, and image failure tests live on the component. Native store tests cover ownership transfer and cleanup races.
- No new glossary entry. The session module keeps its name in this ADR.
