# Release

## Current release state

- Workspace validation passed on Windows with Rust 1.95.0; see [validation report](VALIDATION-REPORT.md).
- The approved Apache-2.0 license is included at the repository root and in all five crate roots.
- The verified `main` branch is pushed to the configured GitHub repository.
- The repository is public after the owner-approved visibility change.
- The verified CI run passed; vulnerable transitive `zbus` and `zvariant` dependencies were updated in the lockfile. Confirm the Security workflow passes before creating the tag.
- No crates.io publication or binary release has been configured.

## GitHub release

The release workflow is tag-driven and runs formatting, check, tests, Clippy, and docs gates before creating a GitHub Release. It does not publish crates or binaries automatically. Keep the tag version aligned with the workspace version and update `CHANGELOG.md` before tagging.

## Crates.io readiness

`cargo package --workspace --list --allow-dirty` lists the Apache-2.0 license file for each crate. Package publication, ownership, name availability, and consumer installation from crates.io have not been tested. The facade depends on workspace crates, so release order and dependency version requirements must be decided first. Do not run `cargo publish` without a separate maintainer decision.

## Social preview

The prepared 1280 × 640 image is [`assets/social-preview.png`](../assets/social-preview.png). Set it in GitHub → Repository → Settings → General → Social preview, then upload and save. The image is in the repository; it is not set in GitHub settings until an owner uploads it there.
