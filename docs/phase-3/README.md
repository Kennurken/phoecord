# Phase 3. After v1.0: plan for people

The work plan after the v1.0 release, written 04.12.2026 at Nanda's request. Goal: PDSTheme's full functionality inside PhoeCord's setup, credited in the program and on the site.

> This is the plan for people. The spec, the step-by-step tasks and the ledger are in [`ai/`](ai/). If this file and [`ai/spec.md`](ai/spec.md) disagree, the spec wins.

## Status

04.12.2026. Phase 3 starts after the v1.0 release (Phase 2). **Done:** none. **In review:** 3.1.1. **Open:** 3.1.2–3.1.5.

## What we get

- **A user** opens the setup's themes tab and builds a theme the way PDSTheme does it: six editors, a live Discord preview, presets, a palette randomizer, projects saved and opened as `.pds.json`, a background image and custom CSS. The result is saved as a PhoeCord theme and applied to Electron clients as CSS and to Phoenix through the theme engine.
- **PDSTheme's author** is credited in the setup, on the site and in the licence notices.

## Decisions

- PDSTheme ([github.com/PrikolProvider/PDSTheme](https://github.com/PrikolProvider/PDSTheme), MIT) goes into the setup after the release, credited in the program and on the site (ruling, 2026-11-28, Phase 2 ledger).
- It is Phase 3, task 3.1; ken owns the UI and the RE, Nanda everything else (ruling, 2026-12-04); 3.1.3 moved to ken (ruling, 2026-12-04); 3.1.1 moved to ken (ruling, 2026-12-04).
- It is a port to Rust and egui, not a bundled Python + Qt app.
- Phoenix has no CSS: a theme's values map onto the 2.3.1 token palette; what has no token (blur, background image, custom CSS) is Electron only until 3.1.4 lets Phoenix draw it.

Decisions from Phases 1 and 2 carry forward (GPL-3.0-or-later; every developer does the RE for his own tasks; one task per PR, the whole task; rebase-merge, every commit kept).

**Not doing in Phase 3:** bundling Python, PySide6 or Qt; shipping PDSTheme's UI sounds before their licence is known.

## Open questions

1. **UI sounds.** PDSTheme states no licence for its UI sounds. Ship them, replace them or leave them out? (3.1.5)
2. **Phoenix coverage.** Which of blur, background image and custom CSS can Phoenix draw at all? (3.1.4)

## Who does what

| | Nanda | ken |
|:---|:---|:---|
| Area | credits and licences | the theme core in Rust (3.1.1, ruling 2026-12-04); the UI and the RE: the themes tab, editors and live preview; saving as a PhoeCord theme and the Phoenix token mapping (3.1.3, ruling 2026-12-04); his own RE in his own Ghidra |
| Tasks | 3.1.5 | 3.1.1, 3.1.2, 3.1.3, 3.1.4 |

**A PR delivers a whole task**: one PR per task that meets the task's "done when". Nanda merges with **Rebase and merge** after green CI; every PR keeps all its commits.

## Tasks

Details, files and "done when" in [`ai/plan.md`](ai/plan.md). **This table is the only place task status is tracked**; `ROADMAP.md` and `ai/plan.md` carry no checkboxes.

### Stage 3.1. PDSTheme in the setup

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **3.1.1** | Theme core in Rust: PDSTheme's CSS generator (`pds/cssgen.py`), the 8 presets, the palette randomizer, `.pds.json` projects read and written, the background image embedded in the CSS | ken | 🚧 code done, PR open: `crates/phoecord-installer-gui/src/pds/`; the CSS of the 8 presets and 6 `.pds.json` fixtures matches PDSTheme's byte for byte (expected files written by PDSTheme's own Python, `scripts/pds_fixtures.py`); files PDSTheme saved open, save back unchanged and give the same CSS; unknown fields kept |
| **3.1.2** | The setup's themes tab: the six editors (general, typography, colours, background, shapes, effects), the live Discord preview, presets and randomizer buttons, open and save `.pds.json`, custom CSS on top, CSS export | ken | ⏳ |
| **3.1.3** | Saving as a PhoeCord theme: CSS for Electron clients (the `phoecord theme` path), the values mapped onto the 2.3.1 token palette for Phoenix, what has no token reported as Electron only | ken | ⏳ |
| **3.1.4** | Phoenix RE for what has no token: blur, background image, custom colours outside the palette; hooks or a "cannot" answer per item | ken | ⏳ |
| **3.1.5** | Credits and licences: PDSTheme's MIT notice in `NOTICE` and `LICENSES/`, a line in the setup's Credits section, a `THANKS` entry on the site (en + ru); the UI sounds' licence settled before any ship | Nanda | ⏳ |

Order: 3.1.1 → 3.1.2 and 3.1.3 (in parallel) → 3.1.5. 3.1.4 can start any time after v1.0; 3.1.3 lists as Electron only whatever 3.1.4 has not landed.

## Risks

- **A port, not a copy.** About 1,500 lines of CSS generator plus QML editors are rewritten; the output must match PDSTheme's for the same project, or `.pds.json` files from PDSTheme will look different.
- **Vencord CSS drift.** PDSTheme targets Vencord / Vesktop class names; Discord changes them, and the CSS breaks on Electron clients.
- **Phoenix has no CSS.** Some of a theme may never reach Phoenix; the user must see which parts are Electron only.
- **Licences.** PDSTheme is MIT, compatible with GPL-3.0-or-later with its notice kept; its UI sounds have no stated licence; its JetBrains Mono Nerd Font is OFL-1.1 (the setup already has its own font).

## Living docs and publications

- [`docs/CHANGELOG.md`](../CHANGELOG.md): an "Unreleased" line in every PR.
- [`docs/CODE_MAP.md`](../CODE_MAP.md): every new file, config key and env variable.
- [`ARCHITECTURE.md`](../ARCHITECTURE.md): if the theme format or the theme engine changes.
- `NOTICE`, `LICENSES/`, `site/src/lib/credits.ts`: 3.1.5.

## How to start

Read [`AGENTS.md`](AGENTS.md), then [`ai/spec.md`](ai/spec.md) and your task in [`ai/plan.md`](ai/plan.md). Branch from a fresh `main`.

## Where things are

| What | Where |
|:--|:--|
| Installer GUI (the setup) | `crates/phoecord-installer-gui/src/` |
| Setup tabs | `crates/phoecord-installer-gui/src/tabs/` |
| Setup Credits section | `crates/phoecord-installer-gui/src/tabs/settings.rs` |
| Theme engine (Phoenix) | `crates/phoecord-loader/src/theme/` |
| Theme tokens | `crates/phoecord-loader/src/theme/tokens.rs` |
| Built-in themes | `themes/` |
| Site credits | `site/src/lib/credits.ts` |
| Upstream | [github.com/PrikolProvider/PDSTheme](https://github.com/PrikolProvider/PDSTheme) |
