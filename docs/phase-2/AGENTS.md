# Instructions for AI agents (Claude Code, Cursor): Phase 2

Phase 2 brings PhoeCord to Desktop Phoenix: in-process transport, UI hooks, the theme engine and v1.0. Owner: Nanda.

## Step 0: ask who the developer is

At the start of every new session, before reading code or changing anything, ask:

> Who is the developer: **Nanda**, **ken**, **buslan**, **matvee**, **jinjer** or a contributor?

| Developer | Who | Area | Tasks |
|:---|:---|:---|:---|
| **Nanda** | owner: RE for Nanda's own tasks and a contributor's (ken, buslan and jinjer do their own), decisions, Plugin API, security, release, review and merging | binary inspection, finding functions for Nanda's own tasks and contributors', Plugin API, the Phoenix installer and installer 1.0, signature tables, themes, context menus, optimistic delete, developer docs, v1.0 scope, security audit, release | 2.1.1, 2.1.2, 2.1.5, 2.1.6, 2.1.7; 2.2.1, 2.2.8, 2.2.10; 2.3.2, 2.3.5, 2.3.6, 2.3.11; 2.4.2, 2.4.3, 2.4.4, 2.4.5, 2.4.6, 2.4.7; 2.4.9 (backend); from matvee (2026-11-29): 2.2.6, 2.3.4, 2.3.10, 2.3.14, 2.3.21; 2.3.24 (2026-12-01); RE for every task but ken's |
| **ken** | proxy, transport, wire format, degradation; his own RE in his own Ghidra | proxy behavior, gateway wire, proxy reach, HTTP transport hook, Gateway registry detours, outgoing gateway hook, in-process transport wiring, Canary loader check, degradation, settings tab, top plugins on Phoenix | 2.1.3, 2.1.4, 2.1.8; 2.2.2, 2.2.3, 2.2.4, 2.2.7, 2.2.11; 2.3.3, 2.3.7; 2.4.1, 2.4.8; 2.4.9 (UI), 2.4.10 |
| **buslan** | discovery, tooling, installer, signatures, UI hooks; his own RE in his own Ghidra | signature verification on two builds, the CDN picture hook, FixImagesQuality on Phoenix, chat input, voice and audio, account panel, media, channel and server lists, client behaviour patches, toolbox | 2.2.9; 2.3.8, 2.3.9, 2.3.15–2.3.20, 2.3.23 |
| **matvee** | locators, UI hooks, theme engine; his own RE in his own Ghidra | recon report, gateway fixtures, typed locators, `phoecord check`, theme engine, modals and overlays, user names, themes picker | 2.1.9; 2.2.5; 2.3.1, all closed (2.2.6, 2.3.4, 2.3.10, 2.3.14, 2.3.21 moved to Nanda, 2026-11-29; 2.1.10 to Nanda, 2026-11-30; 2.3.12, 2.3.13, 2.3.22 to jinjer, 2026-12-03) |
| **jinjer** | modals, user names, themes picker; his own RE in his own Ghidra | modals, user names, themes picker | 2.3.12, 2.3.13, 2.3.22 (from matvee, 2026-12-03) |
| **Contributor** | anyone, through a PR that Nanda merges | no task assigned; ask Nanda before taking one | — |

**Checks are after the release** (ruling, 2026-11-29): live runs, other Phoenix builds and real Windows, macOS and Linux machines are all in **2.5.1**, done by Nanda, ken, buslan, matvee and jinjer together after v1.0. Do not hold a task open for a check; finish the code and write what is left to check in 2.5.1's row.

If unsure, stop and ask the human to check `docs/phase-2/README.md`.

## Step 1: read

1. `docs/AGENTS.md`, `CONTRIBUTING.md` and `SECURITY.md`.
2. `ARCHITECTURE.md` (layers, Plugin API, two transports, loader, localization).
3. The last 30 lines of `docs/phase-2/ai/ledger.md`.
4. `docs/phase-2/ai/spec.md`, the source of truth.
5. Your task in `docs/phase-2/ai/plan.md`.
6. `docs/research/phoenix-desktop.md` (sunbird study) and `docs/research/gpui.md` (GPUI study).

## Step 2: work

- Branches: `feat/<short>`, `fix/<short>`, `docs/<short>` from a fresh `origin/main`. One task per PR. **A PR delivers a whole task** (ruling, 2026-12-01): one PR per task that meets the task's "done when"; partial PRs ("part 1", "data side") are sent back unreviewed, unless the part unblocks another task (then the PR says which); only the live run stays in 2.5.1. Nanda merges with **Rebase and merge** after green CI. **Every PR keeps all its commits** (ruling, 2026-11-29): a PR with 10 commits puts 10 commits in `main`, never 1. No PR is squash-merged, `wip` and fixup commits included, so keep commits clean before review. Squash and merge is turned off in the repository settings (2026-11-29).
- Before pushing: `bash scripts/check.sh` (Windows: `powershell -File scripts/check.ps1`).
- Do not change `crates/phoecord-core/src/plugin.rs` unless the task says so and the developer is Nanda.
- `unsafe` only in `crates/phoecord-loader`, each block with a `// SAFETY:` comment.
- Tests never touch the network and never need a Discord token. Gateway tests use fixtures from `tests/fixtures/`.
- User-facing strings through `.ftl` files, never hard-coded.
- Never commit tokens, `ca.key`, `ca.pem`, traffic dumps, Discord client binaries or disassembly of them.
- In the same PR: a line under "Unreleased" in `docs/CHANGELOG.md`, `docs/CODE_MAP.md`, the plugin's row in `docs/PLUGINS.md`, and the status in the task table of `docs/phase-2/README.md` (the only place progress is tracked).
- Everything you write (docs, comments, commits, PRs, ledger lines) is in English.

## Reverse engineering rules (Phase 2 specific)

- **No Discord binaries in the repository.** No executables, DLLs, `.text` dumps, disassembly listings or memory dumps. Signatures and locators describe patterns; the binary itself stays on the developer's machine.
- **No code from sunbird.** sunbird has no licence. `docs/research/phoenix-desktop.md` describes its approaches in our own words; PhoeCord's implementation must be written independently. Names from Discord's binary (function names, crate paths, element ids) are facts about the binary, not sunbird's code.
- **Who does the RE.** **If the developer is ken, buslan, matvee or jinjer:** he does all the RE for his own tasks himself, in his own Ghidra project, decompiler included (ken: ruling 2026-11-29; buslan and matvee: rulings 2026-11-30; jinjer: ruling 2026-12-03; buslan's include the GPUI style setters and event handlers his UI hooks need and 2.3.20's functions, matvee's and jinjer's the hooks of their own tasks). Never hand their RE to Nanda, never write their tasks as waiting on Nanda's RE, never ask Nanda for a Ghidra pass on their behalf; same rules apply (nothing from the binary in the repository, the project stays local). **A contributor:** Nanda finds the functions (ruling 2026-11-27): every address, prologue and type layout found in Ghidra comes from Nanda and goes into the private `phoecord-recon` notes; the task's owner writes the locator, the hook and the code from them, and asks Nanda for a function that is not in the notes instead of searching himself.
- **Ghidra/IDA projects stay local.** The project file, its database and any annotations are not committed. Only the resulting signatures (`.toml`) and typed locators (Rust code in `phoecord-loader`) go into the repository.
- **Signatures are verified unique on the current build and masked on build-specific bytes.** Merge on one build, not held for a second (ruling, 2026-11-29, [issue #232](https://github.com/Nanda070/phoecord/issues/232)): a masked AOB (rel32 targets, RIP-relative displacements, struct offsets in immediates, stack sizes) that is unique on `phoecord check` is enough. A new Phoenix build is an event, not a merge condition: whoever owns the signature re-runs `phoecord check` on it within the 48-hour rule and fixes misses. No build is pulled from the updater ahead of Discord shipping one, but if a newer build is already available there, it is pulled for the check instead of waiting.
- **No access-gate bypass.** PhoeCord does not bypass Phoenix's account gate. Phase 2 starts because Phoenix is officially available.
- **Hook targets are checked, not assumed.** An inline entry hook needs a prologue of whole instructions with no RIP-relative operand and enough bytes for a jump; a function that does not fit is refused, and only the feature that depends on it is disabled.

## Ledger format

One line per event, new lines at the bottom, UTC:

```
YYYY-MM-DD HH:MM | <id> | claimed / paused / resumed / blocked / review / complete | <name> | <text>
Ruling: what was decided (owner Nanda, YYYY-MM-DD, "quote") — why: … — risk: …
```
