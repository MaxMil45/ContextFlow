## What this changes

<!-- One change per pull request. What does it do, and why is it needed? Link the issue: "Fixes #123". -->

## How it was tested

<!-- Tests added or changed, and anything tried by hand (with --dry-run or a separate --db, never on your real desk). -->

## Checklist

- [ ] `powershell -File scripts\check.ps1` passes (fmt, clippy, Rust tests, interface and extension tests)
- [ ] Regenerated TypeScript bindings in `app/src/bindings` are included, if they changed
- [ ] User-visible changes are noted under **Unreleased** in `CHANGELOG.md`
- [ ] Docs (`README.md`, `docs/COMMANDS.md`) are updated, if behaviour or commands changed
