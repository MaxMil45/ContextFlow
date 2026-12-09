# Changelog

All notable changes to ContextFlow are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Licence files (MIT and Apache-2.0), contributing guide, security policy,
  code of conduct, issue and pull request templates, and Dependabot updates.

### Fixed

- The README's command for building the installer had a broken path.

## [0.1.0]

The first version: everything in the [README](README.md).

- Save and restore workspaces: apps, window positions across screens, Chrome
  and Edge tabs (pinned tabs, tab groups and browser profiles), VS Code,
  Visual Studio, JetBrains and File Explorer folders, and Windows Terminal tabs.
- One-key switching (Ctrl+Alt+W) with auto-save of the workspace you leave,
  quick capture (Ctrl+Alt+X), notes, park and resume, and a timeline.
- Desktop app with themes, capture review, history and compare, Focus rules
  that close distracting programs, and start and stop commands per workspace.
- Command-line interface (`contextflow`) and desktop icons that switch with a
  double-click.
- Immutable, hash-verified snapshots in SQLite, encrypted exports, backups and
  a health check.
- Per-user Windows installer.

[Unreleased]: https://github.com/MaxMil45/ContextFlow/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/MaxMil45/ContextFlow/releases/tag/v0.1.0
