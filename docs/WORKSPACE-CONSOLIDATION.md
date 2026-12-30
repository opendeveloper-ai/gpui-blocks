# Workspace root consolidation

The canonical workspace root is the repository root. Its real workspace manifest is `Cargo.toml`; crates, assets, documentation, lockfile, and GitHub configuration are located directly under that root.

The pre-consolidation file mapping, sizes, and SHA-256 hashes are recorded in [CONSOLIDATION-MANIFEST.csv](../CONSOLIDATION-MANIFEST.csv). The original nested workspace was preserved outside the project root after validation. The supplied logo remains in `assets/gpui-blocks.png`.

After formatting, metadata, workspace compilation, tests, strict Clippy, release build, documentation generation, and both GPU smoke examples passed from the root, the former nested workspace directory was moved outside the project root. This preserves the source copy while ensuring the nested directory is not a second project root.

Only the root workspace should be used for Cargo commands and future development.
