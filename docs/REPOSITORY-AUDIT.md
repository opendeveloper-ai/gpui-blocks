# Repository audit

This audit covers workspace manifests, source and public facades, macro expansion, examples, tests, rendering and asset paths, dependency graph, documentation, and release infrastructure. The final validation results are recorded in [VALIDATION-REPORT.md](VALIDATION-REPORT.md).

## Findings and corrections

| Severity | Finding | Affected area | Correction and evidence |
|---|---|---|---|
| Critical | The actual workspace manifest and crates were nested under the requested repository root. | Workspace manifest and all crates | Consolidated the workspace manifest, lockfile, crates, assets, docs, and GitHub configuration at the required root. Root formatting, metadata, check, test, Clippy, release, docs, and GPU smoke commands passed. |
| High | The public viewport picking callback accepted an ID but was not connected to the renderer. | Viewport builder, renderer and macro facade | Removed the unconnected callback API and added a regression test for macro input. The full workspace tests pass. |
| High | Workspace package metadata declared `MIT OR Apache-2.0`, but no license text existed. | Workspace and crate manifests | No license file was added. Maintainer approval is still needed before selecting or publishing a license. |
| High | GPUI frame output, offscreen WGPU readback, and native surface rendering could be confused. | GPUI adapter and viewport renderer | Documentation now describes the three paths separately. GPU smoke examples passed on Intel UHD Graphics; a live GPUI surface was not tested. |
| Medium | Strict Clippy found twelve issues across the viewport and backend crates. | Asset pipeline, glTF validation, editor, scene renderer and widgets | Rewrote the flagged patterns without suppressions. Full workspace strict Clippy passed. |
| Medium | A facade test retained an obsolete argument after the scene-editor API cleanup. | `ui_blocks` facade tests | Removed the stale argument. All 135 workspace tests passed. |
| Medium | Crate manifests lacked consistent repository and package metadata. | All five crate manifests | Added descriptions, repository/homepage/readme, keywords and categories. Workspace metadata completed successfully. |
| Medium | The README and documentation did not consistently distinguish implemented behavior from planned or unverified behavior. | Project documentation | Reworked the README and feature guides to match the audited APIs. Release build and documentation generation passed. |
| Medium | Neither initial local tree contained Git history, and the remote was empty during inspection. | Git state and release workflow | Initialized a new local `main` history, configured `origin`, and pushed the verified branch. The remote is currently private. The original nested workspace is preserved outside the project root. |
| Medium | A local advisory scan could not be run because `cargo audit` was unavailable. | Dependency security review | Added a CI security workflow. A local advisory database scan remains outstanding. |

## Confirmed implementation coverage

- Five workspace crates provide the facade, core values and signals, procedural macros, GPUI Kit adapter, and 3D viewport.
- Macro validation and expansion behavior have regression tests.
- Scene tests cover hierarchy, IDs, transforms, mutation revisions, picking, and editor operations.
- The renderer provides offscreen targets, cached GPU resources, a surface lifecycle wrapper, readback, and scene rendering.
- The full workspace check, 135 tests, strict Clippy, release build, and docs build passed on Windows with Rust 1.95.0.
- Both GPU smoke examples passed with an Intel(R) UHD Graphics adapter.

## Not verified

- macOS and Linux builds or runtime behavior.
- Live GPUI window surface resize/minimize/restore and native WGPU surface presentation.
- Screen-reader behavior on supported operating systems.
- Malformed-input fuzzing, performance benchmarks, device-loss recovery, and GPU memory-pressure behavior.
- A local dependency advisory scan, crates.io package contents, or publication.

## Release gate

The code validation is green. The GitHub repository is currently private. A license decision and owner-approved public visibility are still required before public release. See [release guide](RELEASE.md), [security policy](SECURITY.md), and [validation report](VALIDATION-REPORT.md).
