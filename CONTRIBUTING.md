# Contributing to ContextFlow

Thanks for helping. Bug reports, ideas and pull requests are all welcome.

## Reporting a bug

[Open a bug report](../../issues/new?template=bug_report.yml). The most useful
thing you can attach is a diagnostics report: in the app, **Settings →
Advanced → Save diagnostics report…** (or paste the output of
`contextflow doctor`). It holds versions, the health check, your settings and
the end of today's log; logs never contain window titles, addresses or notes.
Read it before you attach it.

Security problems go privately instead: see [SECURITY.md](SECURITY.md).

## Building

You need Windows 10 or 11, [Rust](https://rustup.rs) 1.90+ with the MSVC
toolchain, and [Node.js](https://nodejs.org) 22.

```powershell
cd app
npm ci
npm run build       # the Tauri crate embeds app/dist, so build it first
cd ..
cargo build --workspace
```

Run the desktop app with `cd app; npm run tauri dev`, or just the interface
with sample data (no Rust, nothing touches your desktop) with
`npm run preview:mock`.

To reclaim disk space from old builds, run `cargo clean` (or delete
`target\debug` to keep release installers in `target\release\bundle`).

More in [app/README.md](app/README.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Before you open a pull request

Run what CI runs:

```powershell
powershell -File scripts\check.ps1
```

That is: the interface build and tests, the browser extension test,
`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`
and `cargo test --workspace`. `cargo test` also regenerates the TypeScript
bindings in `app/src/bindings`: commit them if they changed.

If `cargo test` fails with "Access is denied" on
`target\debug\contextflow-browser-host.exe`, Chrome or Edge is running that
helper. Close the browser and run the tests again.

**Never test against your real desk.** Use the tests, `--dry-run`, a separate
database (`--db C:\temp\test.db`) or `npm run preview:mock`. A real restore
starts and moves programs, and Focus rules can close them. The manual
checklist in [docs/TESTING.md](docs/TESTING.md) says how to try things safely.

## Guidelines

* Keep pull requests to one change, and say why it is needed.
* Add a test for a bug fix or new behaviour where it can be tested.
* Follow the [safety principles](README.md#safety-principles): never change a
  Git repository, never store credentials or cookies, never close a program
  the user didn't ask to close, and report every restore step's outcome.
* Write user-facing text plainly: say what happens, not how it is implemented.
* Note user-visible changes under **Unreleased** in [CHANGELOG.md](CHANGELOG.md).

## License

By contributing, you agree that your contributions are dual licensed under
[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), like the rest of the project.
