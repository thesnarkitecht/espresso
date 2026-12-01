---
name: code-review
description: Reviewing a diff, branch or PR for bugs and risks
---

# Code review
1. Get the diff: `git diff <base>...HEAD` (or `git diff` for working changes) and `git log --oneline <base>..`.
2. For each change ask: what input breaks it? null/empty, huge, unicode, concurrent, error paths, permissions.
3. Check callers of every changed function (grep). Signature changes break distant code.
4. Look for: unhandled errors, resource leaks, injection (SQL/shell/HTML), secrets in code, missing validation at trust boundaries, off-by-one, wrong units.
5. Run the tests and the build. Claims without evidence don't count.
6. Report findings ranked by severity with file:line, a concrete failure scenario, and a suggested fix. Skip style nits unless asked.
