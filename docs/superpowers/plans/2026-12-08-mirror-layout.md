# Mirror Layout Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One setting (`ui.mirrored`, runtime action `toggle_mirror`) puts the space sidebar on the right and the Files panel + viewer on the left, with every side-dependent interaction still working.

**Architecture:** `ClientShellState::layout()` computes the layout as today, then `mirror::mirror_layout()` reflects the x of sidebar / files panel / viewer / pane surface around the screen and slides the tab bar and files toggle left by the sidebar width. Renderers keep drawing their separator on the same side; a scratch-buffer helper re-renders the sidebar and viewer one column shifted and moves the separator column to the opposite edge, so the many sidebar hit rects stay correct without touching each renderer. The files panel border, the sidebar/files drag math and the keyboard resize direction branch on `mirrored`.

**Tech Stack:** Rust, ratatui 0.30, serde/toml, client shell in `src/client/shell/`.

**Spec:** `docs/superpowers/specs/2026-12-08-mirror-layout-design.md`

## Global Constraints

- Config key `ui.mirrored`, bool, default `false`; default layout and its tests unchanged.
- Keybinding action `toggle_mirror` under `[keys]`, unbound by default (no obvious free slot; new fork toggles such as `toggle_space_tree` are unbound too), listed in keybind help.
- Runtime toggle persists through the existing client-shell chrome preferences (`ClientChromePreferences`, per endpoint JSON in the state dir), like `files_open`; the config file is never rewritten.
- Not mirrored: tab bar contents, toasts, pane order. The files toggle stays at the tab bar's right end.
- Keep edits out of `file_viewer.rs` and the files editing paths where possible (parallel branch `feat/files-edit-micro`).
- Every cargo command: check `/home/adin/Workspaces/klickers/altara-run/memstatus` says OK, run as `CARGO_BUILD_JOBS=2 /home/adin/Workspaces/klickers/altara-run/heavy cargo ...`; scoped tests per task, one full `cargo test` at the end.
- No AI attribution in commits or code.

## Review Focus

- Collapsed compact sidebar (width 4) mirrored: separator must sit on its left edge, toggle/session button hits stay inside the strip. Test in Task 4.
- Sidebar hidden (collapsed mode `hidden`, width 0) mirrored: pane surface must start at the files columns and reach the right screen edge. Test in Task 3.
- Mobile width (`cols <= mobile_width_threshold`) mirrored: layout identical to non-mirrored. Test in Task 3.
- Viewer too narrow to fit (only panel shown) mirrored: panel at x 0, panes right after it. Covered by Task 3 layout test with viewer closed.
- Live config reload after a runtime toggle: the manual choice wins until preferences are cleared. Test in Task 1.

---

### Task 1: `ui.mirrored` config and shell state

**Files:**
- Modify: `src/config/model.rs` (UiConfig field + Default + defaults test), `src/main.rs` (DEFAULT_CONFIG comment near `tab_bar_position`), `docs/next/website/src/data/config-reference.json` (entry after `ui.tab_bar_position`)
- Modify: `src/client/shell/config.rs` (`ClientShellConfig.mirrored`, `from_config`, `apply_live_config`, `reload_client_config`, `persist_chrome_preferences`), `src/client/shell/state.rs` (config struct field, `ClientShellState.mirrored`, `mirrored_manual`, init), `src/client/shell/preferences.rs` (`mirrored: Option<bool>`)

**Interfaces:**
- Produces: `UiConfig.mirrored: bool`; `ClientShellConfig.mirrored: bool`; `ClientShellState.mirrored: bool`, `ClientShellState.mirrored_manual: bool`; `ClientChromePreferences.mirrored: Option<bool>`.

- [ ] **Step 1: Tests.** In `model.rs` `pane_appearance_defaults_and_parse`: `assert!(!default_config.ui.mirrored)`, add `mirrored = true` to the TOML and `assert!(config.ui.mirrored)`. In `config.rs` tests: `live_reload_applies_client_owned_sections` sets `next.ui.mirrored = true` and asserts `shell.mirrored`. New test `mirrored_preference_overrides_config`: preferences file with `{"mirrored":true}`, default config, `ClientShellState::new` has `mirrored == true` and `mirrored_manual == true`; without the file `mirrored == false`.
- [ ] **Step 2:** Run `cargo test mirrored` — fails to compile (no field).
- [ ] **Step 3:** Implement. State init: `mirrored = preferences.mirrored.unwrap_or(config.mirrored)`, `mirrored_manual = preferences.mirrored.is_some()`. `reload_client_config`: `if !self.mirrored_manual { self.mirrored = self.config.mirrored; }` plus surface invalidation when it changed. Persist `mirrored: self.mirrored_manual.then_some(self.mirrored)`.
- [ ] **Step 4:** `cargo test mirrored` and `cargo test pane_appearance_defaults_and_parse` and `python3 scripts/config_reference_check.py` pass.
- [ ] **Step 5:** Commit `feat(layout): add ui.mirrored setting`.

### Task 2: `toggle_mirror` keybinding

**Files:**
- Modify: `src/config/keybinds.rs`, `src/config/model.rs` (KeysConfig field, overlay, apply_field, copy_effective, Default `BindingConfig::default()`), `src/input/keybindings.rs` (`KeybindAction::ToggleMirror`, resolver table, test), `src/input/keybind_help.rs` (entry "mirror layout"), `src/main.rs` (`# toggle_mirror = ""` comment), config-reference JSON (`keys.toggle_mirror`, default `unset`), `src/client/shell/actions.rs` (dispatch), `src/client/shell/state.rs` or `actions.rs` (`toggle_mirror`)
- Place every new line right after the matching `toggle_space_tree` line (not next to `toggle_files`, which the parallel branch touches).

**Interfaces:**
- Consumes: Task 1 state fields.
- Produces: `ClientShellState::toggle_mirror(&mut self, outcome: &mut ClientShellInput)` — flips `mirrored`, sets `mirrored_manual`, `invalidate_pane_surface()`, `outcome.repaint = outcome.resize = true`, persists preferences.

- [ ] **Step 1: Tests.** `keybindings.rs`: `toggle_mirror_is_unbound_by_default_and_configurable` — default `keybinds.toggle_mirror.bindings.is_empty()`; `[keys]\ntoggle_mirror = "prefix+m"` resolves `prefix` + `m` to `KeybindAction::ToggleMirror` with no diagnostics. New shell test file `src/client/shell/tests/mirror_layout.rs` (register in `tests/mod.rs`): `toggle_mirror_flips_and_persists` — with a temp preferences path, `record_binding(Action(ToggleMirror))` gives `mirrored == true`, `outcome.resize && outcome.repaint`, saved preferences `mirrored == Some(true)`; again gives `false` and `Some(false)`.
- [ ] **Step 2:** `cargo test toggle_mirror` fails.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test toggle_mirror`, `cargo test keybind_help`, config reference check pass.
- [ ] **Step 5:** Commit `feat(layout): add toggle_mirror keybinding`.

### Task 3: Mirror the layout geometry

**Files:**
- Create: `src/client/shell/mirror.rs` (register in `src/client/shell/mod.rs` or wherever shell modules are declared)
- Modify: `src/client/shell/state.rs` (`layout()` applies it)
- Test: `src/client/shell/tests/mirror_layout.rs`

**Interfaces:**
- Produces: `pub(super) fn mirror_layout(layout: ClientShellLayout, cols: u16) -> ClientShellLayout` — returns `layout` unchanged when `mobile_header` is non-empty; otherwise `x' = cols - (x + width)` for `sidebar`, `files_panel`, `file_viewer`, `pane_surface` (empty rects stay default), and `tab_bar.x`, `files_toggle.x` minus `sidebar.width`.

- [ ] **Step 1: Tests** (cols 160, rows 40, files open width 32, viewer open):
  - `mirrored_layout_puts_files_left_and_sidebar_right`: `files_panel.x == 0`, `file_viewer.x == files_panel.right()`, `pane_surface.x == file_viewer.right()`, `pane_surface.right() == sidebar.x`, `sidebar.right() == 160`, widths equal to the non-mirrored layout's, `tab_bar.x == 0`, `files_toggle.right() == sidebar.x`.
  - `default_layout_is_unchanged`: non-mirrored `sidebar.x == 0` and `files_panel.right() == 160`.
  - `mirrored_hidden_sidebar_and_mobile`: collapsed mode hidden → `pane_surface.right() == 160` (viewer closed: `pane_surface.x == files_panel.right()`); width 60 (≤ threshold 64) → mirrored layout equals non-mirrored layout field by field.
  - `mirrored_surface_size_matches`: `surface_size(160, 40)` same in both modes.
- [ ] **Step 2:** `cargo test mirror_layout` fails.
- [ ] **Step 3:** Implement `mirror_layout`; `state.layout()` wraps the existing call: `if self.mirrored { mirror::mirror_layout(layout, cols) } else { layout }`.
- [ ] **Step 4:** `cargo test mirror_layout` and `cargo test files_panel` pass.
- [ ] **Step 5:** Commit `feat(layout): mirror sidebar and files columns`.

### Task 4: Separators and borders on the inner edge

**Files:**
- Modify: `src/client/shell/mirror.rs` (render helper), `src/client/shell/render.rs` (sidebar call site), `src/client/shell/composition.rs` (sidebar call sites in `compose_unavailable`), `src/client/shell/files_render.rs` (panel border side, viewer call)
- Test: `src/client/shell/tests/mirror_layout.rs`

**Interfaces:**
- Produces: `pub(super) fn render_edge_moved(buffer: &mut Buffer, area: Rect, shift: Shift, render: impl FnOnce(&mut Buffer, Rect))`, `enum Shift { Right, Left }`. It renders into a scratch `Buffer::empty(shifted)` where `shifted` is `area` moved one column (Right: x+1, Left: x-1), copies every scratch column inside `area` to the same column of `buffer`, and the one column outside `area` into the vacated edge column (Right: `area.x`; Left: `area.right()-1`). Falls back to direct `render(buffer, area)` when the shift would underflow.
- `render_files_columns(..., mirrored: bool)` new parameter; `render_panel` draws `│` and `hits.border` at `area.right()-1` and uses `inner = Rect(area.x, y, width-1, h)` when mirrored.
- After mirrored sidebar render: `hits.sidebar_divider = Rect(sidebar.x, y, 1, h)` when it was set.

- [ ] **Step 1: Tests** (compose 160×40 mirrored, files open, viewer open via `viewer_state`-style helper, plus sidebar expanded / collapsed):
  - `mirrored_frame_draws_separators_on_inner_edges`: frame column `sidebar.x` is `│` on rows of the sidebar, column `sidebar.right()-1` is not `│`; `files.hits.border.x == files_panel.right()-1` and that column is `│`; viewer border column `file_viewer.right()-1` is `│`; " spaces" header text lies within `[sidebar.x+1, 160)`.
  - `mirrored_sidebar_hits_stay_inside_sidebar`: every `hits.workspaces` rect and `hits.space_search` lies inside `sidebar`; `hits.sidebar_divider.x == sidebar.x`. Collapsed (`toggle_sidebar`): separator at strip x, `hits.session_switcher` and `hits.sidebar_toggle` inside the strip.
  - `mirrored_viewer_selection_and_mention_work`: mouse down/drag on `viewer_body` rows 12→13 selects `(12, 13)` (mirrors `mouse_drag_selects_lines_and_mention_pastes_without_enter`), right click gives the "Mention to agent ▸" menu.
- [ ] **Step 2:** `cargo test mirror_layout` fails.
- [ ] **Step 3:** Implement; sidebar uses `Shift::Right`, viewer `Shift::Left`, panel border via the flag.
- [ ] **Step 4:** `cargo test mirror_layout`, `cargo test files_panel`, `cargo test chrome_context` pass.
- [ ] **Step 5:** Commit `feat(layout): draw mirrored separators on the inner edge`.

### Task 5: Resize directions when mirrored

**Files:**
- Modify: `src/client/shell/mouse.rs` (`set_sidebar_width_from_column`), `src/client/shell/files_actions.rs` (`set_files_width_from_column`, `route_files_resize_mode_key`, `files_resize_key_delta` call)
- Test: `src/client/shell/tests/mirror_layout.rs`

**Interfaces:**
- Sidebar drag mirrored: `width = cols - column` where `cols` is `last_composed_size` cols (fall back to `hits.sidebar_divider.x + sidebar_width` when unknown).
- Files drag mirrored: `width = column + 1 - files.hits.panel.x`.
- Keys mirrored: shift+left / `h` / left in resize mode shrink (move the right edge left), shift+right / `l` / right grow; `<` / `>` unchanged. Implement by negating the arrow delta when `self.mirrored`.

- [ ] **Step 1: Tests:**
  - `mirrored_sidebar_divider_drag_resizes`: compose 106×30 mirrored, down on `hits.sidebar_divider`, drag to `column = 106 - 32` → `sidebar_width == 32`; compose again → `hits.sidebar_divider.x == 106 - 32`.
  - `mirrored_files_border_drag_resizes`: down on `files.hits.border`, drag `+8` columns → `files.width == 40`.
  - `mirrored_shift_arrows_move_the_right_edge`: shift+right → `start + 2`, shift+left ×2 → `start - 2`; `>` still grows.
- [ ] **Step 2:** `cargo test mirror_layout` fails.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test mirror_layout`, `cargo test files_panel`, `cargo test chrome_context` pass.
- [ ] **Step 5:** Commit `feat(layout): mirror resize directions`.

### Task 6: Verification and report

- [ ] Full `cargo test` once (memstatus OK, heavy wrapper); `cargo clippy --all-targets` scoped only if cheap, `cargo fmt --check`.
- [ ] Write `/home/adin/Workspaces/klickers/altara-run/prompts/herdr-mirror-layout.report.md`.
