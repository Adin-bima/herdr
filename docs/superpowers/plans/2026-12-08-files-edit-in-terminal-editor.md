# Files viewer: edit in a terminal editor — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `e` in the Files viewer opens the viewed file in `$VISUAL`/`$EDITOR`/`micro`/`nano` inside a herdr pane; on exit the viewer comes back on the same file, reloaded, scroll kept.

**Architecture:** The client resolves the editor (client env, so the "No editor found" notice is immediate) and sends a new endpoint method `pane.edit_file { pane_id, editor, path }`. The server reuses the zoomed overlay pane machinery of `pane.edit_scrollback` (`App::spawn_overlay_argv_command`): argv = `editor + [path]`, cwd = file's folder; it closes on exit and restores focus/zoom. The response returns the new pane (`ResponseResult::PaneInfo`). While editing, the client stashes the viewer (so the editor overlay takes the viewer's columns too) and restores + reloads it once that pane id is seen in a snapshot and then gone.

**Tech Stack:** Rust, ratatui client shell (`src/client/shell/`), app API (`src/app/api/`), schema (`src/api/schema/`).

**Spec:** `docs/superpowers/specs/2026-12-08-files-edit-in-terminal-editor-design.md`

## Global Constraints

- Every cargo command: `/home/adin/Workspaces/klickers/altara-run/heavy env CARGO_BUILD_JOBS=2 cargo …`; scoped `cargo test <filter>`; one full `cargo test` at the end; no profile changes.
- Key: `e` (free in the viewer: used keys are Esc q Tab m j k g G arrows Page/Home/End).
- Editor order: `$VISUAL`, else `$EDITOR`, else `micro`, else `nano`; first whose program is found on `PATH` (or exists, when it contains `/`).
- Path passed as one argv element, absolute; cwd = file's parent. No shell string.
- Notices (exact): `No editor found: set $EDITOR or install micro`, `Binary file: not opened in an editor`.
- Viewer stays read-only. Mention fragment and selection flows unchanged, also after reload.
- Commits: English, no AI attribution, local only.
- API name neutral (`pane.edit_file`), new method frozen additively in the shape test (do not rewrite `tests/fixtures/endpoint-method-shapes-v1.json`).

## Review Focus

- Selecting lines after a reload must give fragments for the reloaded content (file grew/shrank) → Task 3 test `selection_and_mention_after_editor_reload`.
- File shrank below old scroll/cursor/anchor → clamp, no panic, selection dropped → Task 1 test `reload_clamps_scroll_and_drops_selection`.
- `$EDITOR` with arguments (`code --wait`) → split on whitespace, program resolved, args kept → Task 1 test `editor_resolution_order_and_args`.
- Editor pane exits before the client ever sees it in a snapshot → viewer would stay stashed; escape hatches: opening any file, closing the viewer/panel, or an error response restores it → Task 3 test `edit_error_response_restores_viewer`.
- Focus moving to the editor pane changes the root key (non-git folder) → root sync frozen while editing → Task 3 test `root_does_not_follow_the_editor_pane`.

---

### Task 1: Viewer helpers (editor resolution, argv, text sniff, reload, status)

**Files:**
- Modify: `src/client/shell/file_viewer.rs`
- Test: `src/client/shell/tests/files_panel.rs`

**Interfaces:**
- Produces:
  - `pub(super) fn resolve_editor(visual: Option<&str>, editor: Option<&str>, find: impl Fn(&str) -> Option<PathBuf>) -> Option<Vec<String>>` — first candidate whose first word `find` resolves; returns `[resolved program path, args…]`. Empty/blank vars skipped.
  - `pub(super) fn find_on_path(program: &str) -> Option<PathBuf>` — contains `/` → `is_file`; else first `PATH` dir with `dir.join(program).is_file()`.
  - `pub(super) fn default_editor() -> Option<Vec<String>>` — `resolve_editor(env VISUAL, env EDITOR, find_on_path)`.
  - `pub(super) fn editor_argv(editor: &[String], file: &Path) -> Vec<String>` — editor then the file path as one element.
  - `pub(super) fn is_text_file(path: &Path) -> std::io::Result<bool>` — no NUL in the first `BINARY_SNIFF_BYTES`.
  - `FileViewer.status: Option<String>` — one-line notice drawn in the header after title+fragment (overlay0 style); cleared on the next viewer key.
  - `FileViewer::reload(&mut self)` — re-read like `load`, keep `scroll`/`cursor` clamped to the new line count, `anchor = None`, `status = None`.

- [ ] **Step 1: Failing tests** `editor_resolution_order_and_args` (VISUAL wins; VISUAL not found → EDITOR; both unset → `micro`; micro missing → `nano`; none → `None`; `"code --wait"` → `["/bin/code","--wait"]` with a fake `find`), `editor_argv_keeps_the_path_as_one_argument` (path with spaces and `;` stays one element, last), `is_text_file_detects_binary`, `reload_keeps_scroll_and_picks_up_new_content`, `reload_clamps_scroll_and_drops_selection`.
- [ ] **Step 2:** run `cargo test files_panel` → fails to compile (missing items).
- [ ] **Step 3:** implement the items above.
- [ ] **Step 4:** `cargo test files_panel` → pass.
- [ ] **Step 5:** commit `feat(files): editor resolution and viewer reload helpers`.

### Task 2: `pane.edit_file` endpoint method

**Files:**
- Modify: `src/api/schema/panes.rs` (params), `src/api/schema.rs` (operation `PaneEditFile(PaneEditFileParams) => "pane.edit_file", true, true;` after `PaneEditScrollback`), `src/api/schema/operations.rs` (expected client-shell list), `src/app/api.rs` (dispatch), `src/app/api/panes.rs` (handler + tests), `src/app/custom_commands.rs` (spawn helper), `src/server/headless/client_views.rs` (same three `matches!` lists as `PaneEditScrollback`), `src/server/client_commands.rs` (freeze digest like `pane.clear`).

**Interfaces:**
- Produces: `pub struct PaneEditFileParams { pub pane_id: String, pub editor: Vec<String>, pub path: String }` (plain serde + JsonSchema derive like `PaneLinkActivateParams`); `Method::PaneEditFile`.
- Server: `App::handle_pane_edit_file(&mut self, id: String, params: PaneEditFileParams) -> String`. Order: pane focused check (same as edit_scrollback → `stale_pane_target`); `editor` empty or `path` not absolute → error `invalid_params`; spawn via `spawn_overlay_argv_command(&argv, Some(parent), env, vec![])` with `argv = editor + [path]`, register runtime/terminal exactly like `open_focused_scrollback_in_editor`; respond `ResponseResult::PaneInfo { pane }` for the new pane (`pane_info`), spawn failure → `edit_file_failed`.

- [ ] **Step 1: Failing tests** in `src/app/api/panes.rs`: `api_edit_file_rejects_a_pane_that_is_no_longer_focused`, `api_edit_file_rejects_relative_paths_and_empty_editors` (both → `invalid_params`, `overlay_panes` empty); in schema tests: `pane_edit_file_request_round_trips` (`method == "pane.edit_file"`, `path` one string).
- [ ] **Step 2:** run `cargo test edit_file` → compile fail.
- [ ] **Step 3:** implement; add to lists; run the shape test, put the printed digest into the freeze line.
- [ ] **Step 4:** `cargo test edit_file`, `cargo test client_commands`, `cargo test operations`, `cargo test client_views` → pass.
- [ ] **Step 5:** commit `feat(api): pane.edit_file opens a file in an editor overlay pane`.

### Task 3: Client `e` key, edit session, return to viewer

**Files:**
- Modify: `src/client/shell/files_panel.rs` (`FilesPanel.edit: Option<FileEditSession>`, `FilesPanel.editor: fn() -> Option<Vec<String>>` defaulting to `default_editor`), `src/client/shell/files_actions.rs` (key, start/finish), `src/client/shell/state.rs` (`PendingEndpointKind::FileEdit`), `src/client/shell/actions.rs` (result handling), snapshot hook next to `sync_files_root` call.
- Test: `src/client/shell/tests/files_panel.rs`

**Interfaces:**
- Consumes: Task 1 helpers, Task 2 `Method::PaneEditFile`, `ResponseResult::PaneInfo { pane }` (`pane.pane_id`).
- Produces: `pub(super) struct FileEditSession { viewer: FileViewer, pane_id: Option<String>, seen: bool }`.
- `e` in viewer: content `Notice` or not → check `is_text_file(path)` (read error → open anyway, editor handles it); binary → `viewer.status = Binary…`; `(files.editor)()` None → `status = No editor…`; else stash viewer into `edit`, `files_layout_changed`, push `PaneEditFile { pane_id: snapshot.focused_pane_id, editor, path: absolute }` with kind `FileEdit`. No focused pane → no-op.
- Result: Ok(PaneInfo) → `edit.pane_id = Some(id)`; Err → restore viewer (generic error notice still shows).
- Snapshot: pane id present → `seen = true`; seen and absent → restore viewer, `reload()`, focus `Viewer`, layout changed. Root sync skipped while `edit.is_some()`. Opening a file, closing the viewer or the panel drops the session (viewer from session discarded / replaced).

- [ ] **Step 1: Failing tests**: `e_opens_the_file_in_the_resolved_editor` (request method `PaneEditFile`, argv editor from stub fn, absolute path, viewer stashed, `layout().file_viewer` empty), `e_without_an_editor_shows_a_notice`, `e_on_a_binary_file_shows_a_notice`, `editor_exit_restores_the_reloaded_viewer` (feed `handle_endpoint_result` Ok PaneInfo, snapshot with pane, rewrite file, snapshot without pane → viewer back, new content, scroll kept, focus Viewer), `selection_and_mention_after_editor_reload` (after the cycle file has 40 lines; Shift+Down select lines 35-36 → fragment `#L35-36`; context menu mention pastes `@src/main.rs#L35-36`), `edit_error_response_restores_viewer`, `root_does_not_follow_the_editor_pane`.
- [ ] **Step 2:** run `cargo test files_panel` → fail.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** `cargo test files_panel` → pass; `cargo clippy` on touched crate if cheap.
- [ ] **Step 5:** commit `feat(files): edit the viewed file in a terminal editor`.

### Task 4: Final verification and report

- [ ] full `cargo test` once; fix fallout.
- [ ] write `/home/adin/Workspaces/klickers/altara-run/prompts/herdr-files-edit-micro.report.md`.
