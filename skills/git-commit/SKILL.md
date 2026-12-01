---
name: git-commit
description: Committing, branching and writing good commit messages
---

# Git commit
1. `git status` and `git diff --stat`; read the actual diff before writing the message.
2. Stage deliberately (`git add <paths>`), never blanket-add generated files, `.env`, keys or large binaries.
3. Subject: imperative, under 60 chars, no trailing period ("Add retry to fetch tool"). Body: why, not what.
4. One logical change per commit. Split unrelated changes with `git add -p`-style path staging.
5. Never rewrite pushed history or force-push unless the user explicitly asks.
6. On the default branch, create a feature branch first if the user works with PRs.
