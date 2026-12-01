---
name: refactor
description: Restructuring or cleaning up code without changing behaviour
---

# Refactor safely
1. Make sure tests exist and pass before touching anything; add a characterization test if they don't.
2. Move in small steps: rename, extract, inline, move. Run tests after each.
3. Keep behaviour identical: same errors, same validation, same outputs. Moved code keeps its error handling.
4. Use the codebase's existing patterns; don't introduce a new abstraction for one caller.
5. Grep for every reference when renaming (code, tests, docs, config, string lookups).
6. Delete dead code you made dead. Don't mix refactors with feature changes in one commit.
