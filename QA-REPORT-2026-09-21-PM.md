# Typheme editor QA — 2026-09-21 (~21:20 Asia/Jerusalem)

Product bar: stable, fast, useful text editor. No unexpected behavior.

## Method
- User screenshots + reports (empty-line Down stuck, no scroll, subpar performance)
- Code audit of release-age sources on WIN-TOITAPBUS1B (`target/release/typheme.exe` 20:54; `editor_canvas.rs` 20:51)
- `cargo test -p typheme-editor`: 35 unit + 10 qa_bidi_click_drag — all green
- Layout probe example: empty-line `move_vertical` advances in shaped docs
- Cannot drive Windows GUI remotely from Grok Bot; live click-through left to SEM/user on PC

## Confirmed High (filed on Engineering Tasks)

1. **Editor not scrollable** — no `Scrollable`, no wheel handler, canvas fills pane and clips. `chrome.rs` editor_pane + `editor_canvas.rs`.
2. **Caret can leave viewport** — Page/arrows move caret by Y with no scroll-into-view; caret vanishes below fold → feels “stuck”. https://app.notion.com/p/3e2c7efdd4398196bdb3cd2ffc812fca
3. **Empty-line Down (user)** — still High for live app; unit space improved (empty `caret_stops` + harness green). Likely compounded by (1)(2). https://app.notion.com/p/3e2c7efdd43981a78503e34920be4ee4
4. **Performance** — every text change clears cache → full `rasterize` (reshape + swash); draw can `shape()` 4+ times/frame; rasterize shapes twice. https://app.notion.com/p/3e2c7efdd43981f288cffee9f8c80cef

## Previously filed / still relevant
- Nav harden epic (Home/word/undo were gaps; **current tree wires** Home/End, Ctrl+arrows word, Undo/Redo, double/triple-click — verify in GUI)
- Preview zoom UI exists in chrome now
- BiDi selection paint / past-EOL looking OK in harness

## Med / residual
- Down from empty line uses hit_test at x=0 → on RTL next line often lands at visual left (logical EOL), not line start — jarring
- Drag uses `position_from` vs click `position_in` — edge case when leaving bounds
- No editor mouse-wheel message at all
- Multi-cursor still future Must
- Soft-wrap sticky-x only “rough” in harness

## Recommended fix order (matches SEM batch)
1. Empty-line / caret_stops completeness + vertical move correctness
2. Editor scroll + scroll-into-view on caret move
3. Paint/shape caching (incremental or dirty-rect; avoid full swash every key)
4. Then chrome polish

## Negative evidence (good)
- Mixed HE/EN hit round-trip, selection paint ≥85%, soft-wrap sticky-x, empty doc / far-below clamp — harness green
