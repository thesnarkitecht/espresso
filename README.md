```
   ( (
    ) )
  ┌─────┐   espresso
  │     │┐  a light, strong agent CLI
  └─────┘   jev does the grunt work
```

**espresso** is a small Rust terminal agent for Linux (~7 MB, one binary) that runs any model on [OpenRouter](https://openrouter.ai), including the `openrouter/auto` decision model. Its main model is the *barista*. Next to it works **Jev**, a fast second agent that does the automation. Jev:

- chooses which memory, skills and tools go into the barista's system prompt
- picks a super skill (a playbook) for the request
- checks every shell command before it runs
- drives the built-in headless browser
- learns new skills from finished work, the way Hermes does

## Install

```sh
curl -fsSL https://git.snarkitecht.coffee/thesnarkitecht/espresso/raw/branch/main/install.sh | sh
espresso setup     # two things: the barista's key and jev's key (can be the same)
espresso           # open the bar
```

The GitHub mirror works too: `curl -fsSL https://raw.githubusercontent.com/thesnarkitecht/espresso/main/install.sh | sh`. To build from source: `cargo install --git https://git.snarkitecht.coffee/thesnarkitecht/espresso`

Prebuilt binaries cover Linux x86_64 and aarch64 (static musl).

## The loop

```
 user prompt ──▶ jev pours: memory · skills · tools ─┐
             └─▶ jev picks a super skill ────────────┼─▶ system prompt + style card ─▶ barista
                                                     │        (core: read · write · edit · bash
 tool_search ◀── "all other tools" + skills library ─┘         + whatever jev poured)
                                                                        │
              ┌──── generate success criteria ("shots") ◀──────────────┘
              ▼
   pull the shot (tool calls) ──▶ taste it (review & fix bugs) ──▶ next shot ─┐
              ▲     │ bash commands are vetted by jev: safe? yes / no         │
              └─────────────────────────────────────────────────────────────┘
                                         │
                         jev distills ──▶ new / refined skills + memory
```

- **Core tools** are always on: `read`, `write`, `edit`, `bash`, `tool_search`. This minimal core is borrowed from Pi.
- **Other tools** (`browse`, `fetch`, `remember`, `skill`) are switched on when Jev pours them in, or when the barista finds them with `tool_search`.
- **Shots:** before working, the barista writes 1–5 verifiable success criteria. It completes each one with tool calls ("pulls" it), then reviews it ("tastes" it) by actually running and checking the result, fixing bugs until it passes.
- **Command checks:** Jev reviews every shell command. It approves project-local work. Anything destructive, history-rewriting or outside the project needs your yes (`-y` / `/yolo` skips the checks).
- **Browser:** built in. espresso drives Chrome over the DevTools protocol and uses your installed Chrome/Chromium, or downloads one to `~/.espresso/browser` on first use. Jev runs it as a sub-agent through the `browse` tool.
- **Learning:** after a task with real tool work, Jev decides whether there's a reusable procedure. If so it writes `skills/<name>/SKILL.md`, rewrites a skill that turned out wrong, and saves durable facts to memory.

## The bar

The interactive mode is a chat. The conversation scrolls on top, with your messages highlighted and replies rendered as light markdown. Live panes sit underneath, and the chat bar is pinned to the bottom:

```
 › add a --json flag to the export command
  ▸ shots 2 criteria
  ▸ read src/export.rs
  ▸ edit src/export.rs
╭─ terminal cargo test ───────────────╮╭─ jev ──────────────╮╭─ shots ────────────╮
│running 7 tests                      ││poured 2 memory · …  ││● flag parses       │
│test result: ok. 7 passed            ││✓ safe: cargo test   ││◐ output is json    │
╰─────────────────────────────────────╯╰────────────────────╯╰────────────────────╯
────────────────────────────────────────────────────────────────────────────────────
☕ ›
 ◠ caffeinating… tasting
```

While it works, the line under the input cycles *brewing · caffeinating · dripping · energizing · drinking*.

`/logging` opens a **logs** pane that shows everything as it happens (model calls, tool calls, Jev's decisions). The same log is always written to `~/.espresso/espresso.log`. The panes turn off automatically when output is piped or the window is small, and `--no-tiles` turns them off by hand.

## Models

Any OpenRouter model id works. `espresso setup` gives you a menu and checks the id against OpenRouter's live model list. `espresso models <search>` lists ids with context size and price.

- `openrouter/auto` is OpenRouter's decision model: it picks a model for each request. The model it actually used shows in `/logging`.
- `a,b,c` is a fallback chain: OpenRouter tries `a`, then `b`, then `c`.
- Jev can use a separate key and endpoint (`jev_api_key`, `jev_base_url`), so a cheap, fast model can do the routing.

## Bundled skills

These ship inside the binary and Jev pours them in when they're relevant.

- **Skills:** git-commit, debugging, testing, code-review, web-research, refactor, onboarding, browser-automation
- **Super skills:** ship-it, fix-it, deep-research

To override one, drop a folder with the same name into `~/.espresso/skills/` or `./.espresso/skills/`.

## Usage

```
espresso                 open the bar (interactive)
espresso "task…"         pull one shot and exit (also reads stdin)
espresso setup           set barista + jev keys/models and starter files
espresso doctor          check keys, models and browser
espresso skills          list the skills library
espresso memory          show what espresso remembers
espresso models [query]  browse OpenRouter models (ids, context, price)
espresso update          update to the latest release

-m, --model <id>   barista model (default anthropic/claude-sonnet-5.5; openrouter/auto, or a,b,c fallbacks)
-j, --jev <id>     jev model     (default google/gemini-3.8-flash)
-y, --yolo         skip jev's command checks
    --no-tiles     plain output
```

Commands in the bar: `/logging` `/yolo` `/model [id]` `/jev [id]` `/skills` `/memory` `/clear` `/exit`.

## Your files (`~/.espresso`, overridable per project in `./.espresso`)

| path | what |
|---|---|
| `config.json` | `api_key`, `model`, `jev_api_key`, `jev_model`, `base_url`, `jev_base_url` |
| `style.md` | the style card: house voice for the barista |
| `memory.md` | one fact per `- ` line |
| `skills/<name>/SKILL.md` | skills Jev can pour in. Frontmatter `name` and `description`. Extra files in the folder are listed for the model to read |
| `super-skills/<name>/SKILL.md` | playbooks. Jev picks at most one per request |

`AGENTS.md` / `ESPRESSO.md` in the working directory are added to the system prompt. Environment overrides: `OPENROUTER_API_KEY`, `ESPRESSO_MODEL`, `ESPRESSO_JEV_MODEL`, `ESPRESSO_JEV_API_KEY`, `ESPRESSO_HOME`, `ESPRESSO_CHROME`. Any OpenAI-compatible endpoint works through `base_url`.

## License

MIT
