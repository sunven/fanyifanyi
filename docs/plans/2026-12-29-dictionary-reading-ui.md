# Dictionary reading surface

## Scope and direction

Polish the dictionary result pane in the existing native GPUI app. Preserve the
two-pane shell, brand colors, complete dictionary content, section order, query
behavior, and original plain-text copying. Add no dependencies or network calls.

- Product: a quick English/Chinese reference beside the user's reading.
- Character: quiet, precise, bookish.
- World: the typography and grouping of a printed dictionary.
- Moments: a prominent headword with separate pronunciation; readable senses
  and phrase/translation pairs.
- Signature: restrained green part-of-speech labels and fine section rules.

## Audit

- Headword, pronunciation, headings, and definitions share almost the same type.
- A long sense blends its part of speech into the paragraph.
- Large blank lines separate sections without a useful internal rhythm.
- Phrase headwords and translations compete on the same line.
- Long lines approach or pass the right edge of the reading pane.

## Implementation and checks

1. Lock the presentation boundary with regression tests for all five dictionary
   sections, multiword English entries, Unicode, absent pronunciation, and fallback
   responses. Existing request/copy tests protect plain-text behavior.
2. Apply the nine unslop passes in order within this pane: consistent spacing;
   existing neutral/green colors; existing icons; existing labels; a display
   headword and smaller body; grouped reading layout; semantic word-class labels
   and dividers; real dictionary content; no decorative animation.
3. Use the existing selectable TextView for reading text. Keep the copy action
   bound to the untouched service result. Constrain width and allow vertical scroll.
4. Verify native screenshots, long definitions, narrow panes, copy output, existing
   workspace regressions, formatting, strict Clippy, and the application build.

The installed visual-verdict skill is deprecated. Use its replacement's JSON
verdict schema for local visual reviews and retain results under
`.omx/state/dictionary-ui/ralph-progress.json`; this is a local review, not an OMX
runtime activation or screenshot-cloning task.

Design method: unslop by Damir Sokolovsky (@heydamir), CC BY 4.0.

## Delivered treatment

- `crates/app/src/dictionary.rs` contains the presentation parser and reading
  surface. It reuses the existing selectable native TextView, escapes service
  text, and leaves request handling and the complete plain-text Copy source intact.
- The headword uses Georgia at 32/40px. Pronunciation uses 14/20px, body text
  15/24px, and section/word-class labels 12px. Existing theme colors supply
  the neutral surface, hairlines, secondary text, and green accent.
- Content sits directly on the result pane with its existing 20px inset,
  24px section gaps, and 16px row gaps. Phrase headwords and translations occupy separate lines.
  The scroll surface is keyed by query so a new word starts at the top.
- `crates/app/src/main.rs` selects this surface for recognized dictionary results;
  other results keep the existing input presentation. No dependencies were added.

## Initial verification results

Native GPUI screenshots were captured with Orca in a background preview app using
an isolated `FANYIFANYI_DATA_DIR`, the actual edited renderer, and a fixed
`anything` entry with a long Chinese definition and two phrases. A temporary
example copied the application shell and seeded its initial Requests state; its
source was removed after verification, and the owned preview process was stopped.
The installed user application was left running.

- Window: 800 × 592 points, Retina scale 2. Result pane widths: 400 and 328 points.
- Three populated views: normal width, narrow width, and narrow scrolled to the
  final phrase. Long definitions wrap inside the reading surface, and both
  phrase translations and the bottom edge remain reachable.
- Local artifacts: `target/dictionary-ui-preview/standard.png`, `narrow.png`,
  and `narrow-scrolled.png`. Verdicts are saved under
  `.omx/state/dictionary-ui/ralph-progress.json`.
- Six new parser/escaping regressions pass. The workspace run passes 121 tests
  with four existing opt-in tests ignored when the unrelated OCR test is excluded.
- The unmodified platform test
  `screen::tests::recognizes_wide_screenshot_text_with_vision` fails in both the
  full run and a focused workspace retry with macOS
  `TextRecognition.CRImageReaderError` code 1. No OCR/platform files were changed.
- Strict workspace Clippy (`--all-targets --no-deps -- -D warnings`),
  `cargo fmt --all -- --check`, and `git diff --check` pass.
- The final application release build passes.

Commands use `--locked --release --target aarch64-apple-darwin`. The passing
workspace test command adds
`-- --skip screen::tests::recognizes_wide_screenshot_text_with_vision`.
Dark appearance and the vertically stacked window layout were not screenshot-tested.

## Follow-up: remove the card treatment

The user found the extra card border and nested spacing too heavy. Remove the
reading surface's border, radius, background, and inner 20px padding, together
with the extra scroll-edge padding. Keep the existing outer pane inset and
typographic grouping. Reuse the six parser regressions; verify the native window,
application tests, formatting, strict Clippy, and release build.

Removed the card border, radius, background, inner 20px padding, and scroll-edge
padding. Native verification at 800 × 592 points confirms the headword and body
align with the pane heading, long definitions wrap, and section hierarchy remains
clear. Updated screenshot: `target/dictionary-ui-preview/borderless.png`.
All 41 application tests pass (one existing signed-release test ignored), strict
application Clippy, format/diff checks, and the release build pass. The preview scaffolding was removed
and its process stopped.
