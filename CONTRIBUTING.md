# Contributing

Thanks for helping improve GPUI Blocks. Read [development](docs/DEVELOPMENT.md), [testing](docs/TESTING.md), and [security](SECURITY.md) before opening a change.

## Before a pull request

- Keep the `ui_core` layer renderer-neutral and place GPUI runtime integration in `ui_backend`.
- Add tests for behavior changes and regression fixes.
- Update public API docs, README guides, and `CHANGELOG.md` when behavior changes.
- Run formatting, workspace checks, tests, and strict Clippy from the root.
- For rendering changes, include adapter/backend and distinguish offscreen results from native surface tests.
- Do not commit build outputs, local backups, generated logs, credentials, or private files.

Open a pull request with a clear summary, motivation, implementation notes, test commands/results, and any platform-specific limitations. Use the provided issue and PR templates.

## License

The workspace metadata currently names `MIT OR Apache-2.0`, but the repository has no license text yet. Do not assume a contribution license until maintainers approve and add the project license.

