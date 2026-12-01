---
name: browser-automation
description: Driving websites with the built-in headless browser (forms, clicking, scraping, screenshots)
---

# Browser automation (via `browse`)
- Give Jev one clear goal per `browse` call with the exact data you need back ("open X, search for Y, return the first 5 result titles and URLs").
- Jev works from snapshots: every interactive element has a [ref]. Refs change after navigation — re-snapshot.
- For forms: type into each field by ref, then submit (Enter or the submit button). Verify by reading the resulting page.
- For data: ask Jev to use `eval` with a small JS expression when the page has structured content (tables, lists).
- Screenshots save to a path in the working directory; mention the path to the user.
- Logins, CAPTCHAs, payments: stop and ask the user.
