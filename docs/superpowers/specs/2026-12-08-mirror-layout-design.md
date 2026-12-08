# Mirror layout: swap the space sidebar and the Files panel

Date: 2026-12-08. Status: approved (short design).

## Intent

Today the space sidebar is on the left and the Files panel (with its file viewer next to it) is on the right. The user wants to flip them left/right, like Adinverse Studio's mirrored layout, so the files side sits where the sidebar was and vice versa.

## Goals

- One setting flips the layout: sidebar on the right, Files panel on the left, file viewer next to the Files panel (between it and the panes), panes in the middle.
- Default stays as today (not mirrored).
- Config: `ui.mirrored = false` in the herdr config (follow how `tab_bar_position` / `toggle_files` were added: model, defaults, config reference JSON, docs).
- Runtime toggle: keybinding action `toggle_mirror` (pick a free default only if the keybinding scheme has an obvious free slot, otherwise no default key), listed in keybind help. Toggling at runtime does not need to rewrite the config file unless herdr already has a mechanism for persisting UI toggles; note which.
- Everything that depends on side keeps working when mirrored: mouse hit areas (sidebar toggle, resize handles, files panel rows, viewer selection), keyboard resize of the files panel (grow/shrink direction must feel right on the other side), collapsed sidebar, mobile/narrow layouts.

## Non-goals

- Mirroring anything else (tab bar, toasts, pane order).
- Changes to Adinverse Studio.

## Anti-goals

- Breaking the default (non-mirrored) layout or its tests.
- Losing the file / code-block mention feature of the viewer.

## Left to the builder

- Where the flip is applied (one place in layout computation preferred: compute as today, then mirror x-coordinates of sidebar / files / viewer / panes), naming, tests (layout tests for both modes, hit-test tests for the moved areas, following `src/client/shell/tests/`).
