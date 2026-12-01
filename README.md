```
   ( (
    ) )
  ┌─────┐   espresso
  │     │┐  a light, strong agent CLI
  └─────┘   jev makes the calls
```

**espresso** is a small Rust terminal agent for Linux (~7 MB, one binary). Two models work together:

- **The barista** is any LLM on [OpenRouter](https://openrouter.ai). It plans, writes code and runs tools.
- **Jev** is [TypeSafe's](https://docs.typesafe.ai) *System One* decision model. Jev doesn't write text. It answers typed questions (yes/no, pick-one) with calibrated probabilities, and espresso's code acts on the numbers. Jev decides what context the barista gets, whether a command is safe, whether work is really done, which element to click, and what's worth learning.

## Install

```sh
curl -fsSL https://git.snarkitecht.coffee/thesnarkitecht/espresso/raw/branch/main/install.sh | sh
espresso setup     # an OpenRouter key for the barista + a TypeSafe key for jev
espresso           # open the bar
```

The GitHub mirror works the same way: `curl -fsSL https://raw.githubusercontent.com/thesnarkitecht/espresso/main/install.sh | sh`. Prebuilt binaries cover Linux x86_64 and aarch64 (static musl). To build from source: `cargo install --git https://git.snarkitecht.coffee/thesnarkitecht/espresso`.

Keys:

- **OpenRouter:** [openrouter.ai/keys](https://openrouter.ai/keys).
- **TypeSafe:** [console.typesafe.ai](https://console.typesafe.ai).

Jev can also go through OpenRouter (`~typesafe/jev-latest`), in which case one key covers both models.

## The loop

```
 user prompt ─▶ jev pours ── a noul per memory fact, skill and tool, plus a playbook choice ─┐
                                                                                             ▼
             system prompt = base + style card + super skill + poured skills/memory ─▶ barista
                 core tools: read · write · edit · bash · tool_search  (+ tools jev poured)
                                                                                             │
              ┌──── barista writes success criteria ("shots") ◀──────────────────────────────┘
              ▼
   pull the shot (tool calls) ─▶ taste it (review & fix) ─▶ jev judges the evidence ─▶ next shot
              │  every bash command: risk list, then jev: reversible? on-task? (both ≥ 0.9 to run)
              ▼
   jev: reusable procedure? new or a refinement? ─▶ barista writes the skill ─▶ jev keeps durable facts
```

- **Pour:** one fan-out System One request. It asks a yes/no question per memory fact, skill and extra tool, plus a choice over the super skills gated by "does this need a playbook?". Anything at 0.7 or above goes into the system prompt.
- **Command safe? yes/no:** a static risk list (sudo, `rm -rf`, force pushes, publishes, deploys, secrets, nested shells) always comes to you. Everything else runs only when Jev rates it at 0.9 or above on both *reversible* and *serves the task*. Otherwise you get `run it? [y/N]`. When nobody is at the keyboard, the command is refused.
- **Shots:** the barista writes 1–5 verifiable criteria, completes each one with tool calls ("pulls" it), then reviews it ("tastes" it). Jev reads the evidence and decides whether it actually passes, so the barista can't just declare victory.
- **Browser:** built in. espresso drives Chrome directly over the DevTools protocol, using your Chrome/Chromium or fetching one on first use. The barista says *what* to click (`"the Sign in button"`) and Jev chooses the element on the page.
- **Learning (Hermes-style):** after real work, Jev decides whether there's a reusable procedure and whether it refines an existing skill. The barista writes it to `skills/<name>/SKILL.md`, and Jev filters which facts are durable enough for memory.

## The bar

It's a clean chat:

- Your messages get a highlighted row.
- Each tool call is a live line: a spinner with the command's output streaming beside it, settling to ✓ or ✗ with its timing.
- Jev's decisions show as small `jev` badges.
- Replies stream in token by token, rendered as markdown: headings, wrapped lists, numbered steps, quotes, links, and code blocks with a gutter.
- Tool lines show what changed (`edit +3 −1`, `write +42 lines`, `read 120 lines`). A failed command shows its exit code and its last output lines.
- Every request ends with a footer: shots passed, tool calls, time, tokens and cost.
- The chat bar is pinned at the bottom. While it works, the status line cycles *brewing · caffeinating · dripping · energizing · drinking*.

```
 › add a --json flag to the export command

   jev  playbook ship-it · skills testing · 2 memories

  2 shots
  ○ export accepts --json
  ○ tests cover the json output

  ◐ 1/2 export accepts --json
    ✓ read   src/export.rs  0.0s
    ✓ edit   src/export.rs  0.0s
    ◝ bash   cargo test  running 12 tests…  3.1s
────────────────────────────────────────────────────────────────────────
☕ › working on it · ctrl-c stops
 ◠ caffeinating…  pulling the shot · shot 1/2 · 3.4s
```

Ctrl-C stops a run and keeps you in the bar. End a line with `\` to keep typing on the next line. The hint line shows the folder and git branch you're in. API errors explain themselves: a refused key, no credits, or an unknown model each say what to do next. Typing `/` shows the commands, and Tab completes them. `/logging` opens terminal · jev · logs panes for when you want to see everything; the same log is always in `~/.espresso/espresso.log`.

## Models

Any OpenRouter model works for the barista. `espresso setup` gives you a menu and checks the id against OpenRouter's live model list. `espresso models <search>` lists models with context size and price.

- `typesafe/jev-router` has Jev pick the model and effort for each request.
- `openrouter/auto` uses OpenRouter's auto router.
- `a,b,c` is a fallback chain.

## Bundled skills

These ship inside the binary, and Jev pours them in when they're relevant.

- **Skills:** git-commit, debugging, testing, code-review, web-research, refactor, onboarding, browser-automation
- **Super skills:** ship-it, fix-it, deep-research

To override one, put a folder with the same name in `~/.espresso/skills/` or `./.espresso/skills/`.

## Usage

```
espresso                 open the bar (interactive)
espresso "task…"         pull one shot and exit (also reads stdin)
espresso setup           keys and models for the barista and jev
espresso doctor          check keys, both models and the browser
espresso skills          list the skills library
espresso memory          show what espresso remembers
espresso models [query]  list OpenRouter models (ids, context, price)
espresso update          update to the latest release

-m, --model <id>   barista model (default anthropic/claude-sonnet-5.5)
-j, --jev <id>     jev model     (default jev-latest; pin e.g. jev-1.14.0)
-y, --yolo         skip jev's command vetting
    --no-tiles     plain output
```

Commands in the bar: `/help` `/clear` `/model [id]` `/jev [id]` `/yolo` `/skills` `/memory` `/logging` `/exit`.

## Your files (`~/.espresso`, overridable per project in `./.espresso`)

| path | what |
|---|---|
| `config.json` | `api_key`, `model`, `base_url` (barista) · `jev_api_key`, `jev_model`, `jev_base_url` (jev) |
| `style.md` | the style card: house voice for the barista |
| `memory.md` | one fact per `- ` line |
| `skills/<name>/SKILL.md` | skills Jev can pour in. Frontmatter `name` and `description`. Extra files in the folder are listed for the model |
| `super-skills/<name>/SKILL.md` | playbooks. Jev picks at most one per request |

`AGENTS.md` / `ESPRESSO.md` in the working directory are added to the system prompt. Environment overrides: `OPENROUTER_API_KEY`, `TYPESAFE_API_KEY`, `ESPRESSO_MODEL`, `ESPRESSO_JEV_MODEL`, `ESPRESSO_JEV_BASE_URL`, `ESPRESSO_HOME`, `ESPRESSO_CHROME`.

## License

MIT
