# Phase 3: implementation plan

**Goal:** PDSTheme's full functionality inside PhoeCord's setup, credited in the program and on the site.
**Spec:** [`spec.md`](spec.md) · **Ledger:** [`ledger.md`](ledger.md) · **For people:** [`../README.md`](../README.md)

Tasks are grouped by stage. Each has files, steps and "done when". Statuses and owners are in the "Tasks" table of [`README.md`](../README.md), the only place status is tracked. Every task PR also does the living-docs steps from `docs/AGENTS.md`; they are not repeated below.

## Areas

| Area | Owner | Files |
|:---|:---|:---|
| UI: the themes tab, editors, preview | **ken** | `crates/phoecord-installer-gui/src/tabs/` |
| RE: Phoenix drawing what has no token | **ken** | `crates/phoecord-loader/src/hooks/`, `crates/phoecord-loader/src/locators/`, `signatures/` |
| Theme core | **ken** | `crates/phoecord-installer-gui/src/pds/` (theme core module) |
| Saving as a PhoeCord theme, token mapping | **ken** | `crates/phoecord-loader/src/theme/` |
| Credits and licences | **Nanda** | `NOTICE`, `LICENSES/`, `crates/phoecord-installer-gui/src/tabs/settings.rs`, `site/src/lib/credits.ts` |

## Stage 3.1. PDSTheme in the setup

### 3.1.1. Theme core in Rust (ken)

**Files:** a new theme core module in `crates/phoecord-installer-gui/src/` (a crate of its own if the CLI needs it)

- A project model matching PDSTheme's `.pds.json`; read and write it, unknown fields kept.
- Port `pds/cssgen.py` to Rust: the same CSS for the same project.
- Port the 8 presets and the palette randomizer.
- Embed the background image in the CSS as PDSTheme does.
- Ported files carry the PDSTheme / PrikolProvider / MIT header.
- Tests: each preset and a few `.pds.json` fixtures from PDSTheme produce the same CSS as PDSTheme (expected CSS kept as fixtures).

**Done when:** the fixtures pass and a `.pds.json` saved by PDSTheme opens, round-trips and generates the same CSS.

### 3.1.2. The setup's themes tab (ken)

**Files:** `crates/phoecord-installer-gui/src/tabs/` (a new themes tab), `.ftl` files

- A themes tab with the six editors: general, typography, colours, background, shapes, effects.
- A live Discord preview redrawn from the project model of 3.1.1.
- Preset picker, randomizer button, open and save `.pds.json`, custom CSS field, CSS export.
- Strings in English and Russian.

**Done when:** every PDSTheme editor control has a counterpart in the tab, the preview follows every change, and open / save / export work.

### 3.1.3. Saving as a PhoeCord theme (ken)

**Files:** the theme core of 3.1.1, `crates/phoecord-loader/src/theme/`

- Save the project as a PhoeCord theme: the CSS for Electron clients (the `phoecord theme` path) and a `theme.toml` of 2.3.1 tokens for Phoenix.
- A mapping from PDSTheme's values to tokens; values with no token listed as Electron only, shown in the tab.
- Whatever 3.1.4 lands is drawn on Phoenix and drops off the Electron-only list.

**Done when:** a saved theme applies on an Electron client as CSS and on Phoenix through the theme engine, and the tab lists what is Electron only.

### 3.1.4. Phoenix RE for what has no token (ken)

**Files:** `crates/phoecord-loader/src/hooks/`, `crates/phoecord-loader/src/locators/`, `signatures/`

- ken's own RE in his own Ghidra: how Phoenix could draw a background blur, a background image and colours outside the token palette.
- For each item: a hook and its signatures, or a written "cannot" with the reason (in the ledger).
- Phase 2's RE rules apply.

**Done when:** each of blur, background image and colours outside the palette is either drawn on Phoenix from a saved theme or answered "cannot" in the ledger.

### 3.1.5. Credits and licences (Nanda)

**Files:** `NOTICE`, `LICENSES/`, `crates/phoecord-installer-gui/src/tabs/settings.rs`, `site/src/lib/credits.ts`

- PDSTheme's MIT notice in `NOTICE` and its licence text in `LICENSES/`.
- A PDSTheme line in the setup's Credits section, next to the repository link.
- A `THANKS` entry on the site's credits page, English and Russian.
- PDSTheme's UI sounds: ask its author for their licence; ship them only with a known licence, otherwise leave them out.

**Done when:** the notice, the Credits line and the site entry are in, and the UI sounds are either licensed and shipped or left out with the reason in the ledger.
