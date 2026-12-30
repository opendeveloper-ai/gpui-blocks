# FAQ

## Does the GPUI viewport render a scene by itself?

No. The widget accepts frame streams and interaction callbacks. The application owns WGPU setup, scene rendering, frame scheduling, readback, and publication to `ViewportFrameStream`.

## Does an offscreen render prove native surface rendering?

No. `GpuOffscreenTarget` and `WgpuSurfaceLifecycle` are separate paths. A live caller-owned surface test is required.

## Which formats can be imported?

OBJ, PNG, JPEG, and a bounded subset of glTF 2.0/GLB static geometry. See [assets](ASSETS.md) for subset details and host responsibilities.

## Does the library load files or resolve glTF URIs?

No. Applications read files, apply permissions, and supply bytes, including external buffer mappings.

## Is this an official GPUI or GPUI Kit project?

No. It is an independent toolkit using the GPUI ecosystem.

## Is it published on crates.io?

The project has a GitHub release. Crates.io publication is not configured; see the [publication-readiness report](PUBLICATION-READINESS.md).

## What operating systems are supported?

Windows 11 is the local audit environment. Linux and macOS have not yet been validated, so they are not claimed as supported by this repository audit.

