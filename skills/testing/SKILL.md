---
name: testing
description: Writing and running tests, finding the project's test command
---

# Testing
- Find the runner before writing anything: `package.json` scripts, `Cargo.toml` (`cargo test`), `pyproject`/`pytest.ini`, `go test ./...`, `Makefile`, CI config in `.github/workflows`.
- Match the existing test style, location and naming. Don't add a new framework.
- One behaviour per test; name it after the behaviour. Cover the edge case that motivated the change.
- Run only the relevant tests while iterating (`cargo test name`, `pytest -k name`, `npm test -- name`), then the full suite once at the end.
- A test that never failed proves nothing: confirm it fails without the fix when practical.
- Never delete or weaken a failing test to get green; report it instead.
