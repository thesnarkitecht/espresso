---
name: onboarding
description: Getting oriented in an unfamiliar codebase or repository
---

# Onboarding to a codebase
1. `ls`, then read README, AGENTS.md/CONTRIBUTING, and the manifest (package.json, Cargo.toml, pyproject, go.mod).
2. Find the entry points (main, bin, server start, CLI parser) and the build/test commands.
3. `git log --oneline -20` for recent direction; `git ls-files | head -200` for shape.
4. Grep for the domain words from the user's request to find the relevant modules fast.
5. Build and run the tests once to know the baseline before changing anything.
6. Summarize what you learned in a few lines before acting.
