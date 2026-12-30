# Roadmap

## Completed

- Consolidated the real Cargo workspace at the repository root and moved the original nested workspace outside it after root checks passed.
- Passed formatting, metadata, workspace check/tests, strict Clippy, release build, and rustdoc generation on Windows.
- Passed offscreen and scene GPU smoke examples on Intel UHD Graphics.
- Added the approved Apache-2.0 license file to the root and all five crate roots.
- Pushed the verified `main` branch with CI, security, issue, and release infrastructure.
- Changed the GitHub repository to public after the approved license files were pushed.
- Published the `v0.1.0` GitHub Release after CI and Security passed on its source commit.

## In progress

- Keep the GitHub CI and Security workflow runs green on supported changes.
- Set the prepared social preview in repository settings.
- Review future dependency advisories and decide whether crates.io publication is in scope.

## Planned

- Verify Linux and macOS builds and desktop dependencies.
- Add screen-reader and keyboard-only integration checks for supported platforms.
- Add malformed asset fuzz targets and sustained import/resource tests.
- Improve device-loss handling and explicit GPU memory budgeting.
- Evaluate a supported direct GPUI/WGPU surface-sharing path without claiming zero-copy until verified.
- Extend glTF scene support beyond static triangle geometry if maintainers prioritize it.

## Current scope

The scene model, editor data structures, asset import paths, and renderer features listed in the README already exist in source. Planned work above is not implemented or release-verified.
