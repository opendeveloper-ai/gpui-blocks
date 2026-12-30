# Release

## Release gates

Before creating a public release:

1. Obtain maintainer approval for the license and add its exact text. No license file is currently present.
2. Finish the complete validation suite and record GPU/surface results and remaining limits.
3. Review the staged diff, package metadata, source notices, secrets, generated files, and crate package contents.
4. Ensure the target GitHub repository and branch history are understood; never force-push or replace remote history.
5. Update `CHANGELOG.md`, workspace/crate versions, and release notes together.

## GitHub release

The release workflow is tag-driven and is intended to run formatting/check/test/Clippy/doc gates before creating a GitHub Release. It does not publish crates or binaries automatically. The workflow must be reviewed against the actual default branch and repository permissions before a tag is pushed.

## GitHub social preview

After the repository exists on GitHub, open **Repository → Settings → General → Social preview**, choose **Edit**, upload [`assets/social-preview.png`](../assets/social-preview.png), and save. The file is a 1280 × 640 PNG below 1 MB. The image is prepared in this repository; it is not set in GitHub settings until an owner uploads it there.

## crates.io readiness

Crates.io publication is not configured or authorized. The facade depends on the workspace crates, so release order and version requirements must be decided before publishing. Inspect each crate with `cargo package --list`; verify license files and metadata, ensure path dependencies resolve to published crate versions, and test consumers against the chosen release. Do not run `cargo publish` as part of this release path.

