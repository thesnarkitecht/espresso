---
name: ship-it
description: Building a new app, CLI, service or feature end-to-end and getting it running
---

# Ship it
1. Understand: restate the goal in one line. Read what already exists (onboarding) before writing.
2. Smallest complete version: pick the stack the project already uses; standard library first; no speculative options.
3. Get it running end-to-end early (walking skeleton), then fill in.
4. Each non-trivial piece of logic gets one test; run it.
5. Verify like a user: run the real command / open the real page / hit the real endpoint.
6. Document how to run it (README section or `--help`).
7. Commit in logical steps if the project is a git repo.
