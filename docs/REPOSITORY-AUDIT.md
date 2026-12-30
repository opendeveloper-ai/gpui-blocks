# Repository audit

This audit covers workspace manifests, source and public facades, macro expansion, examples, tests, rendering and asset paths, dependency graph, documentation, Git state, and release infrastructure. Final code validation is recorded in [VALIDATION-REPORT.md](VALIDATION-REPORT.md).

## Findings and corrections

| Severity | Finding | Affected area | Correction and evidence |
|---|---|---|---|
| Critical | The actual workspace manifest and crates were nested under the requested repository root. | Workspace manifest and all crates | Consolidated the real workspace at the repository root, preserved the original nested workspace outside it, and passed root formatting, metadata, check, test, Clippy, release, docs, and GPU smoke validation. |
| High | The public viewport picking callback accepted an ID but was not connected to the renderer. | Viewport builder, renderer, and macro facade | Removed the unconnected callback API and added a macro regression test. The full workspace test suite passes. |
| High | Workspace metadata declared `MIT OR Apache-2.0` without license text. | Workspace and crate manifests | Set workspace metadata to `Apache-2.0`; the Apache license text is present at the root and in all five crate roots. `cargo package --workspace --list --allow-dirty` lists it for every crate. |
| High | GPUI frame output, offscreen WGPU readback, and native surface rendering could be confused. | GPUI adapter and viewport renderer | Documentation distinguishes these paths. GPU smoke examples passed on Intel UHD Graphics; live GPUI native-surface behavior remains unverified. |
| Medium | Strict Clippy reported twelve findings across viewport and backend code. | Asset pipeline, glTF validation, editor, renderer, and widgets | Rewrote the flagged patterns without lint suppressions. Full workspace strict Clippy passed. |
| Medium | A facade test retained an obsolete argument after the scene-editor API cleanup. | `ui_blocks` facade tests | Removed the stale argument. All 135 workspace tests passed. |
| Medium | Crate manifests lacked consistent repository and package metadata. | All five crate manifests | Added descriptions, repository/homepage/README URLs, keywords, and categories. Cargo metadata and package listing passed. |
| Medium | The README and guides did not consistently distinguish implemented behavior from planned or unverified behavior. | Project documentation | Updated project and API docs to match audited behavior. Release and documentation builds passed. |
| Medium | Neither initial local tree contained Git history. | Git state and release workflow | Initialized `main`, configured `origin`, created conventional commits, pushed the verified branch, and changed the repository to public with owner approval. |
| Medium | The GitHub Security workflow identified vulnerable transitive `zbus` and `zvariant` versions. | Dependency security review | Updated the lockfile to fixed compatible releases; the Security workflow passed on the released source commit. |

## Confirmed implementation coverage

- Five workspace crates provide the facade, core values and signals, procedural macros, GPUI Kit adapter, and 3D viewport.
- Macro validation and expansion behavior have regression tests.
- Scene tests cover hierarchy, IDs, transforms, mutation revisions, picking, and editor operations.
- The renderer provides offscreen targets, cached GPU resources, a surface lifecycle wrapper, readback, and scene rendering.
- The full workspace check, 135 tests, strict Clippy, release build, and docs build passed on Windows with Rust 1.95.0.
- Both GPU smoke examples passed on an Intel(R) UHD Graphics adapter.

## Not verified

- macOS and Linux builds or runtime behavior.
- Live GPUI window surface resize/minimize/restore and native WGPU surface presentation.
- Screen-reader behavior on supported operating systems.
- Malformed-input fuzzing, performance benchmarks, device-loss recovery, and GPU memory-pressure behavior.
- A local dependency advisory scan, crates.io publication, or consumer integration from published packages.

## Current release state

The code validation and package archive checks are green, the Apache-2.0 license text is present in every crate, and the verified `main` branch is pushed. The GitHub repository is public. See [publication readiness](PUBLICATION-READINESS.md), [release guide](RELEASE.md), and [validation report](VALIDATION-REPORT.md).
