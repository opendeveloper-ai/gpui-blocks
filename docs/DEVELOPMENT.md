# Development

## Workspace setup

Use the root `Cargo.toml` at the repository root and the pinned Rust 1.95.0 toolchain. The workspace contains `gpui-blocks`, `ui_core`, `ui_macro`, `ui_backend`, and `ui_viewport3d`. Keep `Cargo.lock` at the root and avoid unverified dependency upgrades; GPUI Kit is pinned to a source revision and WGPU is pinned exactly.

## Local workflow

```powershell
cargo fmt --all
cargo check --workspace --all-targets --all-features
cargo test --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

Use focused package commands while iterating, then run the full suite. Keep GPU hardware tests separate from normal unit tests and record the adapter/backend. See [testing](TESTING.md).

## Project conventions

- Keep GPUI types inside `ui_backend`; keep `ui_core` renderer-neutral.
- Add public API documentation and tests for new behavior.
- Validate input and use typed errors at parser, scene, and GPU boundaries.
- Keep application file access, WGPU scheduling, and viewport frame production application-owned.
- Avoid unsafe code and do not suppress Clippy warnings without a specific, documented reason.
- Update the changelog, relevant docs, and validation report with user-visible changes.

## Workspace files

`target`, historical backup directories, and diagnostic artifacts are local outputs. They are retained on this machine for traceability but should not be committed as project source. The final `.gitignore` excludes them.

