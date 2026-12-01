---
name: browser-automation
description: Driving websites with the built-in headless browser (forms, clicking, scraping, screenshots)
---

# Browser automation (the `browser` tool)
- `open` a URL, then read the snapshot: page text plus interactive elements with refs.
- To click or type, describe the element in plain words: `{"action":"click","target":"the Sign in button"}`. Jev (a decision model) picks the matching element. If Jev isn't sure, it returns the closest candidates; retry with a `ref` from the snapshot.
- Forms: `type` into each field (`target` + `text`), then `submit: true` or click the submit button. Read the resulting snapshot to confirm.
- Structured data: `eval` a small JS expression (e.g. `[...document.querySelectorAll('h2')].map(e=>e.innerText)`).
- `screenshot` saves a PNG in the working directory; tell the user the path.
- Logins, CAPTCHAs and payments: stop and ask the user.
