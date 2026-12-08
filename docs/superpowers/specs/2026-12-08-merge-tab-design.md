# Merge a tab into another tab as panes (TUI)

Date: 2026-12-08. Status: approved (short design).

## Intent

Every space has tabs. The user wants to take a whole tab and merge it into another tab of the same space, so its panes become panes (splits) of the target tab. The engine already supports the move (`pane.move` with `--tab`, `--split right|down`, `--target-pane`, see `src/app/api.rs` and `src/server/headless/tests/pane_move.rs`); this is TUI work.

## Goals

- Tab context menu (`src/client/shell/context_menu.rs`, `open_tab_context_menu`) gets "Merge into tab ▸" listing the other tabs of the same space (by label/number). Picking one moves every pane of the source tab into the target tab, then the empty source tab is gone.
- Placement: the source tab's panes go in as one block split to the right of the target tab's focused pane, keeping their relative layout as well as the engine allows (if the engine can only move pane by pane, move them in order: first pane split right of the target's focused pane, each next one split relative to the previously moved one following the source layout direction; note what was possible).
- After the merge, focus the target tab with the moved panes visible, and the previously focused pane of the source tab focused.
- Running programs/agents in moved panes keep running (no restart): it is a move, not a close + reopen.
- Hidden when the space has only one tab.
- Keyboard path: a keybinding action `merge_tab` opening the same tab picker for the current tab (no default key unless an obvious free slot exists), listed in keybind help.

## Non-goals

- Merging across spaces or sessions.
- Drag and drop of tabs (could come later).
- Changes to Adinverse Studio.

## Anti-goals

- Losing or restarting a pane's process.
- A half-merged state left silently: if a move fails midway, stop, keep what moved, and show an error toast naming the tab.

## Left to the builder

- Exact menu wording style (follow existing menu labels), tests (menu presence rules, merge sequencing with a fake/headless server following existing tests), naming.
