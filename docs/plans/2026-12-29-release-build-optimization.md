# Release build optimization

## Goal and constraints

Reduce GitHub Actions build time and Apple Silicon package size. Preserve the
existing application behavior, offline regression suite, signing format, updater
public key, release asset names, and tag/version validation. Add no dependencies.

## Plan

1. Record the existing binary size and release build measurements.
2. Use size optimization and symbol stripping for release builds. Keep the default
   codegen parallelism and panic strategy; avoid cross-crate LTO for this pass.
3. Run tests, Clippy, app packaging, and signed-update verification with the same
   release profile and arm64 target.
4. Build master to populate a default-branch dependency cache for later tags. Keep
   signing and publishing restricted to tag builds.
5. Run the existing workspace regressions, strict Clippy, formatting, workflow and
   shell validation. Verify actual bundles and compare sizes against the baseline.

## Baseline

The previous session measured the same source revision (`ceed7ef`) locally:

| Configuration | Binary bytes | Build time |
| --- | ---: | ---: |
| Default release | 28,037,072 | 110.70 s |
| Release with symbol stripping | approximately 22.4 MB | 134.65 s |
| Release with `opt-level = "z"` and symbol stripping | 17,875,952 | 79.96 s |

These runs used existing local caches and are not controlled cold-build benchmarks.
The baseline binary is also preserved in a local tar archive (9,780,108 bytes), so
its exact size can be checked without rebuilding it. Local timing is directional;
the next Actions run must establish the hosted-runner improvement.

## Verified result

Both executables were packaged with the same current resources, Info.plist,
ad-hoc signing, gzip archive command, and UDZO DMG command. The baseline
executable was recovered from the original archive. Sizes below are measured
after bundle signing, which changes the executable size.

| Artifact | Before (bytes) | After (bytes) | Reduction |
| --- | ---: | ---: | ---: |
| Bundled executable | 27,874,192 | 17,772,144 | 36.24% |
| Update archive | 9,659,454 | 7,220,939 | 25.24% |
| DMG | 10,693,836 | 7,954,386 | 25.62% |

Validation completed locally on Apple Silicon:

- `cargo test --locked --release --target aarch64-apple-darwin --workspace`: 116
  passed, four opt-in tests ignored (three live services and the production-signed
  release check). Existing regressions include macOS Vision OCR and app replacement.
- Strict release/arm64 Clippy with all targets and `--no-deps`, formatting,
  Actionlint 1.7.12 with ShellCheck 0.12.0, and ShellCheck on all shell scripts passed.
- The real workflow version-check block was run with a mock Cargo command under
  macOS `/bin/bash`: master and a matching tag passed, a mismatched tag exited
  before tests. The check uses an explicit exit because this Bash version does
  not exit on a failing `[[ ... ]]` with `-e`.
- Release packaging, strict ad-hoc signature validation, and DMG verification passed.
  The packaged app remained running for five seconds with an isolated data directory.
- The exact ignored signed-release test remains discoverable through the release
  profile and target used by the workflow, without recompiling a debug dependency set.

No hosted workflow was triggered, no production signing credentials were used,
and no commit, tag, push, or release was created. Runtime performance has not been
benchmarked; size optimization disables loop vectorization. Existing dependency
future-compatibility warnings for `block` and `proc-macro-error2` remain.

References: [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html),
[rust-cache options](https://github.com/Swatinem/rust-cache#cache-details), and
[GitHub cache scope](https://docs.github.com/en/actions/using-workflows/caching-dependencies-to-speed-up-workflows#restrictions-for-accessing-a-cache).
