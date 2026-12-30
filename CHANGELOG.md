# Changelog

## 0.1.0 — 2026-12-30

- Consolidate the real workspace at the repository root and preserve the former nested workspace outside it.
- Repair strict Clippy findings and remove the unconnected viewport pick-ID callback.
- Add regression coverage for the viewport macro API and pass 135 workspace tests.
- Add crate metadata, Apache-2.0 license files, and packageable version requirements for path and Git dependencies.
- Add current API, architecture, accessibility, rendering, and publication-readiness documentation.
- Add Windows CI, dependency security checks, issue templates, Dependabot, and a tag-driven GitHub release workflow.
- Update vulnerable transitive `zbus` and `zvariant` dependencies to fixed compatible releases.
- Add editable feature and architecture diagrams, social preview artwork, and preserve the supplied logo.
- Validate release build, rustdoc, and both GPU smoke examples on Windows with Intel UHD Graphics.
- Push the verified `main` branch and change the configured GitHub repository to public under owner approval. Crates.io publication is not configured.
