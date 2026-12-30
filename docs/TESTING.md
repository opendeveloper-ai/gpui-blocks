# Testing

## Formatting and workspace validation

Run from the repository root:

```powershell
cargo fmt --all -- --check
cargo metadata --format-version 1
cargo check --workspace --all-targets --all-features
cargo test --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo build --workspace --release
cargo doc --workspace --all-features --no-deps
```

The current toolchain does not accept `cargo metadata --workspace`; metadata discovers the root workspace automatically. `cargo doc` should be reviewed for missing documentation and broken intra-doc links.

## Unit and integration coverage

The suite covers block and style values, signals/leases, accessibility metadata, macro expansion diagnostics, widget builder output, scene hierarchy and IDs, transforms and camera math, interactions and picking, editor history, import validation, pipeline lifecycle, WGPU configuration and readback layout. Record the exact count from the final run; an earlier root run passed 134 tests before the latest API cleanup.

## GPU smoke tests

```powershell
cargo run -p ui_viewport3d --example gpu-smoke --release
cargo run -p ui_viewport3d --example scene-smoke --release
```

Record adapter name, backend, device type, expected pixel checks, and driver errors. If WGPU cannot acquire an adapter, report the exact environment limitation rather than marking the test passed.

## Native surface and GPUI tests

Offscreen rendering, `WgpuSurfaceLifecycle`, and the GPUI `ViewportFrameStream` are distinct paths. Validate a real surface and a live GPUI window independently: creation, resize, minimize/restore, acquisition errors, input routing, multiple viewport state, and resource release. The current audit has not completed those hardware/window tests.

