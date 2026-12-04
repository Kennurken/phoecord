# Phase 3: ledger

Spec: `docs/phase-3/ai/spec.md` · Plan: `docs/phase-3/ai/plan.md`.

Line format: `YYYY-MM-DD HH:MM | <id> | claimed / paused / resumed / blocked / review / complete | <who> | <text>`, UTC, new lines at the bottom. Decisions: a `Ruling:` line, then `python scripts/gen_decisions.py`.

2026-12-04 04:50 | -     | plan-created | Nanda/Claude | Phase 3 plan pushed to main: PDSTheme in the setup (was "Later (after 1.0)" in docs/ROADMAP.md, ruling 2026-11-28 in the Phase 2 ledger), split into 3.1.1–3.1.5; starts after v1.0
Ruling: PDSTheme in the setup moves to Phase 3 (after v1.0) as task 3.1, owned by ken for the UI and the RE and by Nanda for everything else (owner Nanda, 2026-12-04, "перенеси в этап 3 и назначь на Ken и Nanda. Ken - UI, RE. Nanda - Все иное" (translated: "move it to phase 3 and assign it to Ken and Nanda. Ken: UI, RE. Nanda: everything else")) — why: the owner's call; the task had no owner — risk: none
Ruling: Phase 3 gets its own plan folder, docs/phase-3/, shaped like Phase 2's, committed straight to main (owner Nanda, 2026-12-04, "сразу в main создай этап 3 и папку по аналогии с этапом 2" (translated: "create phase 3 and its folder straight in main, like phase 2")) — why: the owner's call — risk: none
Ruling: 3.1.3 (saving as a PhoeCord theme, the Phoenix token mapping) moves from Nanda to ken (owner Nanda, 2026-12-04, "3 1 3 тоже на ken" (translated: "3.1.3 to ken as well")) — why: the owner's call — risk: none
Ruling: 3.1.1 (the theme core in Rust) moves from Nanda to ken (owner Nanda, 2026-12-04, agreed with ken; no written quote) — why: the owner's call — risk: none
2026-12-04 15:10 | 3.1.1 | claimed | Kennurken | theme core in Rust, branch feat/3-1-1-theme-core
2026-12-04 15:10 | 3.1.1 | review | Kennurken | `crates/phoecord-installer-gui/src/pds/`: `.pds.json` read and written (unknown fields kept), `pds/cssgen.py` ported, the 8 presets and the randomizer, the background image embedded as base64; the CSS of every preset and of 6 `.pds.json` fixtures equals PDSTheme's byte for byte (expected files written by PDSTheme's own Python at ef6e60d, `scripts/pds_fixtures.py`), files PDSTheme saved round-trip unchanged; a one-off check of 500 random projects against PDSTheme matched too
