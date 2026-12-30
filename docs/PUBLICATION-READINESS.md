# Publication readiness

This report records the state of the five workspace crates. No crate has been published to crates.io.

## Package review

| Crate | Version | Package review |
|---|---:|---|
| `gpui-blocks` | `0.1.0` | Facade crate; README, source, examples, and both license texts are listed. |
| `ui_core` | `0.1.0` | Core values, signals, accessibility, and shared abstractions; both license texts are listed. |
| `ui_macro` | `0.1.0` | Procedural macro crate; tests and both license texts are listed. |
| `ui_backend` | `0.1.0` | GPUI Kit adapter and widget layer; both license texts are listed. |
| `ui_viewport3d` | `0.1.0` | Viewport, rendering, scene, and asset support; both license texts are listed. |

`cargo metadata --no-deps --format-version 1`, `cargo package --workspace --list --allow-dirty`, and `cargo package --workspace --no-verify --allow-dirty` completed successfully. The workspace declares repository/homepage URLs, descriptions, keywords, categories, README paths, and `MIT OR Apache-2.0` license metadata. Both license files appear in every crate's package listing, and all five local crate archives were created. The `--no-verify` option skips consumer verification; no crate was published to crates.io.

## Dependencies and validation

The workspace lockfile is checked in and the pinned Rust 1.95.0 toolchain passes check, tests, strict Clippy, release build, and documentation generation. The final test run passed 135 tests. Both GPU smoke examples passed on Intel(R) UHD Graphics.

`cargo tree -d --workspace` reports multiple transitive versions in the dependency graph, including versions brought through the pinned GPUI Kit graph. No direct version change was made during this audit. A local advisory scan has not run because `cargo audit` is unavailable; the GitHub Security workflow is configured to install and run it.

## Release gates

- **License:** maintainer approved `MIT OR Apache-2.0`; `LICENSE-MIT` and `LICENSE-APACHE` are present at the root and in all five crate roots.
- **GitHub visibility:** the verified `main` branch is pushed. The repository is private; the owner approved changing it to public after license addition. The visibility change is pending.
- **Crates.io:** package publication, ownership, name availability, and consumer installation from crates.io have not been tested. No automatic publish workflow is configured.
- **Dependency security:** local `cargo audit` is unavailable. The GitHub Security workflow's first run is pending.
- **Cross-platform support:** only Windows 11 with Rust 1.95.0 was validated locally. macOS and Linux are not claimed as verified.
- **GPU presentation:** offscreen and scene smoke examples passed; live native surface presentation through a GPUI window remains unverified.

Do not run `cargo publish` until CI and security checks pass and path dependencies resolve to the intended released crate versions.
