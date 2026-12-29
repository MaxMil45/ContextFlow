# Security policy

ContextFlow starts programs, runs a workspace's start and stop commands, talks
to a browser extension and serves a per-user pipe, so security reports matter.

## Reporting a vulnerability

Please **don't open a public issue**. Report it privately through
[GitHub's private vulnerability reporting](../../security/advisories/new)
(the **Security** tab → **Report a vulnerability**).

Include what an attacker can do, the steps to reproduce it and the version
(`contextflow --version`). The aim is to reply within a week. Once a fix is
released, the advisory is published with credit to you unless you'd rather not.

## Supported versions

Only the latest release gets security fixes.

## What is in scope

Examples of what we want to hear about:

* Another user or a website getting ContextFlow to start a program, run a
  command or read saved workspaces (the pipe, the native-messaging host, the
  extension, desktop icons, imported workspaces).
* An imported workspace or config file that runs something without approval.
* Saved data leaking where it shouldn't: exports, backups, diagnostics
  reports, logs or error messages carrying environment values, passphrases,
  private window titles or pictures of windows. Also a picture taken while
  pictures are off, or of a window that is excluded, has a hidden title or
  blocks being captured.
* Weaknesses in export encryption (AES-256-GCM, Argon2id).

A program you yourself added to a workspace, or a start command you wrote and
approved, running as written is expected behaviour.
