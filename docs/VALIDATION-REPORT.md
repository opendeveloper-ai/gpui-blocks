# Validation report

Final validation ran from the workspace root with the pinned Rust 1.95.0 toolchain on Windows 11.

## Results

| Command | Result | Evidence |
|---|---|---|
| `cargo fmt --all -- --check` | Passed | Exit 0 locally and in GitHub Actions CI run [52719399823](https://github.com/opendeveloper-ai/gpui-blocks/actions/runs/52719399823). |
| `cargo metadata --format-version 1` | Passed | Exit 0. Cargo 1.95 resolves the workspace without a `--workspace` flag. |
| `cargo check --workspace --all-targets --all-features` | Passed | Exit 0 locally and in CI run [52719399823](https://github.com/opendeveloper-ai/gpui-blocks/actions/runs/52719399823). |
| `cargo test --workspace --all-targets --all-features` | Passed | 135 tests passed; 0 failed in CI run [52719399823](https://github.com/opendeveloper-ai/gpui-blocks/actions/runs/52719399823). Example targets also compiled. |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | Passed | Exit 0 with warnings denied in CI run [52719399823](https://github.com/opendeveloper-ai/gpui-blocks/actions/runs/52719399823). |
| `cargo build --workspace --release` | Passed | Exit 0 locally and in CI run [52719399823](https://github.com/opendeveloper-ai/gpui-blocks/actions/runs/52719399823). |
| `cargo doc --workspace --all-features --no-deps` | Passed | Exit 0 in CI run [52719399823](https://github.com/opendeveloper-ai/gpui-blocks/actions/runs/52719399823). |
| `cargo package --workspace --no-verify --allow-dirty` | Passed after package metadata repairs | All five crate archives were created locally; the Apache-2.0 license file appears in each crate's file list. `--no-verify` skips consumer verification, and no package was published. |
| `cargo run -p ui_viewport3d --example gpu-smoke --release` | Passed | Exit 0; adapter reported as Intel(R) UHD Graphics. |
| `cargo run -p ui_viewport3d --example scene-smoke --release` | Passed | Exit 0; adapter reported as Intel(R) UHD Graphics. |

The GPU examples validate the implemented offscreen and scene-rendering paths on this adapter. They do not verify live native-window surface presentation through GPUI.

## Repairs verified by this run

- Fixed strict Clippy findings in viewport and backend code without lint suppressions.
- Removed the unconnected `Viewport3D::on_pick` callback API and added a macro regression test.
- Updated a stale facade test call to match the current two-argument scene-editor API.
- Moved generational slot-reuse coverage to a local arena instance so parallel signal tests cannot interfere with it.
- Confirmed all workspace targets, all features, release artifacts, generated API docs, and GPU smoke examples build and run.

## Remaining checks

- macOS and Linux builds were not run.
- Live GPUI native window and surface lifecycle behavior was not exercised.
- Screen-reader behavior, malformed-input fuzzing, performance benchmarks, device-loss recovery, and GPU memory-pressure behavior were not tested.
- The initial GitHub Security workflow found vulnerable transitive `zbus` and `zvariant` releases. The lockfile was updated, and the Security workflow passed on released source commit `87175f9` in run [52719399752](https://github.com/opendeveloper-ai/gpui-blocks/actions/runs/52719399752).
- The first tag-triggered release workflow run found a faulty version-lookup field in the workflow. The lookup is fixed on `main`; release `v0.1.0` was published after the release source passed CI and Security.
- Crates.io package publication was not attempted.
