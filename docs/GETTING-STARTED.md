# Getting started

## Prerequisites

- Rust 1.95.0. `rust-toolchain.toml` pins the workspace toolchain and requests `rustfmt` and Clippy.
- Git and access to the pinned GPUI Kit Git revision in the Cargo manifest.
- A desktop environment for the GPUI showcase.
- A WGPU adapter for GPU smoke examples. Headless/offscreen availability depends on the host driver and backend.

Windows 11 is the environment exercised during this audit. Linux and macOS are not yet verified.

## Build the workspace

```powershell
git clone https://github.com/opendeveloper-ai/gpui-blocks.git
cd gpui-blocks
cargo check --workspace --all-targets --all-features
cargo test --workspace --all-targets --all-features
```

The project is not published to crates.io. A Git dependency should be used only after the repository is available and the dependent workspace crates and license are release-ready.

## Run examples

```powershell
cargo run -p gpui-blocks --example showcase
cargo run -p ui_viewport3d --example editor-workflow
cargo run -p ui_viewport3d --example asset-import-workflow
```

The showcase opens a GPUI window. Its viewport has no frame producer attached, so it demonstrates the adapter and pointer callbacks rather than live 3D drawing. The editor and asset examples are command-line workflows.

## GPU examples

```powershell
cargo run -p ui_viewport3d --example gpu-smoke --release
cargo run -p ui_viewport3d --example scene-smoke --release
```

These request a WGPU adapter, render to an offscreen target, read pixels back, and verify expected output. They do not test a native surface or GPUI's window compositor. See [testing](TESTING.md) and [rendering](RENDERING.md).

## Troubleshooting

- If adapter creation fails, inspect installed graphics drivers and available WGPU backends. The examples report the adapter/backend on success.
- If GPUI cannot open a window, verify the desktop session and platform dependencies.
- If a glTF file uses external buffers, supply the referenced URI-to-bytes mapping to the importer; the library does not read files or resolve URIs.
- If the viewport displays “Waiting for the first WGPU frame,” publish a readback frame to its `ViewportFrameStream` from an application-owned render loop.

