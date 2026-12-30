# Assets

## Built-in import paths

- OBJ geometry through `ObjImporter` and `AssetCatalog::import_obj`.
- PNG and JPEG image decoding into validated RGBA8 texture data.
- glTF 2.0 JSON and GLB binary-container geometry through `GltfImporter`.
- Application-defined mesh import through `MeshImporter` and `AssetFormat::CustomMesh`.
- Bounded asynchronous jobs through `AssetImportService` for OBJ, images, and glTF/GLB.

glTF import is geometry ingestion. It accepts triangle primitives, FLOAT positions/normals/texture coordinates, and unsigned 8/16/32-bit indices. It supports interleaved accessors, data URIs, GLB BIN chunks, and external buffers supplied by the host. Sparse accessors, non-triangle modes, scene-node hierarchy/transforms, material and texture references, skins, skeletal animation, and morph targets are not imported.

## Host responsibilities

Import APIs accept bytes and metadata. They do not open files, show dialogs, resolve URIs, download data, or grant filesystem permissions. The host reads external glTF buffers and passes their URI-to-byte mapping. `AssetImportService` returns prepared records; the host commits them to an `AssetCatalog` on its application thread and decides when to upload them to the GPU.

## Safety bounds

The current implementation limits encoded requests to 256 MiB per synchronous catalog import, caps worker-service reserved encoded input at 512 MiB, and constrains OBJ attributes/expanded vertices and polygon face corners. Image decoding bounds each edge to 16,384 pixels and total output to 16,777,216 pixels (64 MiB RGBA8). glTF input and aggregate buffers are bounded by importer constants. These are rejection limits, not recommended asset sizes.

Worker count is 1–8 and queue capacity is bounded. Cancellation prevents publication but cannot preempt a decoder that is already processing. Fuzz testing has not yet been performed.

