# Roadmap

## Release gates in progress

- Finish root consolidation validation and remove the nested workspace only after root checks and tests pass.
- Complete strict Clippy, release, rustdoc, GPU, native surface, and GPUI window checks.
- Obtain a license decision and add the selected license files and notices.
- Complete dependency advisory and package-content review.
- Publish maintained documentation and CI/release infrastructure.

## Planned

- Verify Linux and macOS builds and desktop dependencies.
- Add screen-reader and keyboard-only integration checks for supported platforms.
- Add malformed asset fuzz targets and sustained import/resource tests.
- Improve device-loss handling and explicit GPU memory budgeting.
- Evaluate a supported direct GPUI/WGPU surface-sharing path without claiming zero-copy until verified.
- Extend glTF scene support beyond static triangle geometry if maintainers prioritize it.

## Current scope

The scene model, editor data structures, asset import paths, and renderer features listed in the README already exist in source. Planned work above is not implemented or release-verified.

