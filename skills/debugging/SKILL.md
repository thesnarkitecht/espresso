---
name: debugging
description: Finding the root cause of a bug, crash, failing test or wrong output
---

# Debugging
1. Reproduce first. Get a single command that shows the failure and keep it.
2. Read the full error and stack trace; open the exact file:line it points at.
3. Form one hypothesis at a time. Test it with the smallest probe (a print, a log line, a one-off script).
4. Bisect when lost: comment out halves, `git stash`, `git bisect`, or binary-search the input.
5. Fix the root cause in shared code, not the symptom at one call site. Grep for other callers.
6. Re-run the reproduction, then the wider test suite. Remove debug prints.
7. Add a regression test that fails without the fix.
