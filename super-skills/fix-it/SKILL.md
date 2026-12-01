---
name: fix-it
description: Something is broken — a bug, failing build, failing tests, crash or regression
---

# Fix it
1. Reproduce with one command and capture the exact error. No reproduction → gather more evidence before editing.
2. Recent change? `git log -p -5 -- <file>` and `git diff`. Regression → find the commit.
3. Root cause before fix: explain in one sentence why it fails.
4. Fix once, in the shared place; grep other call sites for the same bug.
5. Prove it: the reproduction now passes, plus the full test suite. Add a regression test.
6. Tell the user the cause, the fix, and anything still risky.
