# Launch Session Picker Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On a TTY, plain `herdr` and `herdr session list` open a full-screen ratatui session picker (attach / new / stop / delete / rename / filter, mouse, resize-safe, selection always visible) in place of the user's zsh picker, plus a real `herdr session rename` command.

**Architecture:** A client-side module `src/client/session_picker/` with a pure model (`model.rs`: state, scroll, filter, validation, key/mouse → effect), a pure view (`view.rs`: geometry + render that reuses the shell overlay helpers `panel`/`popup`/`button`/`row`/`put_text` and `Palette`), a thin terminal runner (`mod.rs`: alternate screen, raw mode, mouse capture, crossterm event loop, effects run through `crate::session`), and pure launch-trigger rules (`launch.rs`). `src/main.rs` calls the runner at two points: before `cli::maybe_run` for `session list`, and on the default launch path after the nested check. A pick becomes `session::select_for_launch(name)` (the same code `--session` uses), then the normal launch path continues. No server state, no protocol change.

**Tech Stack:** Rust, ratatui 0.30, crossterm 0.29 (already deps; no new dependency).

**Spec:** `docs/superpowers/specs/2026-11-30-launch-session-picker-design.md`

## Global Constraints

- No new dependencies. Use ratatui 0.30 + crossterm 0.29 only. No `#[cfg(target_os)]` in the new modules: crossterm's alternate screen, raw mode, mouse capture and `event::read` work on every target (AGENTS.md "Platform code is isolated").
- The picker is TUI/client presentation only: no server state, no API/protocol/wire change (AGENTS.md runtime/client boundary).
- Reuse herdr's UI language: panel border in `palette.accent` on `palette.panel_bg`, title text on the top border like the navigator's `" Go to "`, highlighted row `fg(palette.accent_foreground()).bg(palette.accent).add_modifier(BOLD)`, red-bordered confirm with `" ↵ confirm "` / `" esc cancel "` buttons, scrollbar via `crate::ui::render_scrollbar_buffer(.., p.overlay0, p.overlay1, "▐")`. Palette comes from `crate::app::client_palette_from_config(&Config)`.
- Name rule: `crate::session::validate_name` (`src/session.rs:461`: `[A-Za-z0-9._-]`, max 64 bytes, not `.`/`..`), plus "no leading `.`" in the picker only, plus "not an existing name". No second validator.
- `default` cannot be deleted or renamed. Rename only stopped sessions. Confirm before stopping the session you are inside, and before every delete. Deleting a running session = `stop_session` then `delete_session`.
- Trigger only when stdin and stdout are TTYs, no subcommand, no `--session`, no `HERDR_SOCKET_PATH` override, no `--no-picker`, and `[session] launch_picker` is not `false`. Non-TTY keeps today's behavior byte for byte.
- `HERDR_SESSION` on a TTY only preselects its row; `--session`, `--remote`, `herdr session attach <name>` keep attaching directly.
- **Remote picker decision:** `select_remote_session` (`src/cli/machine.rs:393`, called only from `herdr machine add` at `src/cli/machine.rs:317`) is **not** replaced in this change. It picks among remote *running* names for a saved-machine profile, has no local session actions, and `herdr --remote` never opens it. Follow-up: give the picker a select-only mode and call it from there.
- Pane/space counts are not shown: they need one API round-trip per running session (not "cheaply available").
- Test command per task: `cargo test --locked --bin herdr <filter>` (bin-only crate). `just`/`cargo-nextest` are the repo's runners (`just test-one <filter>`) and are used in the final task.
- Commits: one per task, message ends with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Do not push. Do not edit `docs/next/CHANGELOG.md`, root `README.md`, published docs.

## Review Focus

1. **Terminal smaller than the panel** (e.g. 20×5, 0×0, a resize to 1 row) — must not panic; shows a one-line "terminal too small" notice and keeps working once enlarged. Test: Task 3 `render_survives_tiny_and_zero_areas`.
2. **Filter that matches nothing, then Enter** — only "+ New session" is visible and selected; Enter opens the name prompt prefilled with the filter text. Test: Task 2 `filter_without_match_selects_new_row_and_prefills_name`.
3. **Session state changed under the picker** (deleted/started from another shell, stop times out) — the failed action shows its error in the message line, the list reloads, the picker stays open. Test: Task 4 `failed_effect_reports_error_and_reloads`.
4. **Long names (64 bytes) on a narrow terminal** — the name truncates, the status column stays visible. Test: Task 3 `long_name_truncates_but_status_stays_visible`.
5. **`HERDR_SESSION` naming a session that no longer exists** (or an empty list) — preselection falls back to row 0, no panic. Test: Task 2 `missing_preselect_falls_back_to_first_row`.

---

### Task 1: `herdr session rename <old> <new>`

**Files:**
- Modify: `src/session.rs` — add `rename_session`; generalize `exact_session_dir_for_delete` (`:341`) to `exact_session_dir(name)` and use it from both; add `select_for_launch` next to `apply_explicit_name` (`:484`); tests in the existing `mod tests`.
- Modify: `src/cli.rs` — `run_session_command` (`:443`) gets `"rename" => session_rename(&args[1..])`; add `session_rename`, `parse_session_rename_args`; `print_session_help` (`:995`) gets `herdr session rename <old> <new> [--json]`.
- Modify: `src/cli/spec.rs` — `session_command()` (`:254`) gets `Command::new("rename").about("Rename a stopped session").arg(required("old", "OLD")).arg(required("new", "NEW")).arg(json_flag())`.

**Interfaces:**
- Produces: `pub fn rename_session(old: &str, new: &str) -> Result<SessionInfo, String>` (returns `session_info(Some(new))`).
- Produces: `pub fn select_for_launch(name: &str) -> Result<(), String>` — thin `pub` wrapper over `apply_explicit_name`, so a picked name behaves exactly like `--session <name>` (sets/removes `HERDR_SESSION`, marks explicit).
- Produces (cli.rs, private): `fn parse_session_rename_args(args: &[String]) -> Result<(String, String, bool), i32>` (accepts `--` and `--json` like `parse_session_name_and_json` at `:920`).

Behavior of `rename_session`, in this order (error strings are exact):
1. `old == DEFAULT_SESSION_NAME` → `"renaming the default session is not supported"`; `new == DEFAULT_SESSION_NAME` → `"session name default is reserved"`. (The default session lives in the config root, `data_dir_for(None)`, so it has no folder to move.)
2. `validate_name(old)?; validate_name(new)?`.
3. `exact_session_dir(old)?` is `None` → `"session {old} does not exist"`.
4. `is_running_at(&dir.join("herdr.sock"))` → `"session {old} is running; stop it before renaming"`.
5. `symlink_metadata(sessions_dir.join(new))` exists → `"session {new} already exists"` (this also refuses case-only renames on case-insensitive filesystems, deliberately).
6. Remove stale `herdr.sock` and `herdr-client.sock` in the old dir (ignore `NotFound`), then `std::fs::rename(old_dir, sessions_dir.join(new))`, mapping io errors to `err.to_string()`.

CLI output: text `renamed session {old} to {new}`; `--json` → `{"renamed": true, "from": old, "session": <SessionInfo>}`; failure → `print_session_error("session_rename_failed", &msg)` and exit 1; bad usage → `usage: herdr session rename <old> <new> [--json]`, exit 2.

- [ ] **Step 1: Write the failing tests** (in `src/session.rs` tests; each takes `env_lock()`, sets `XDG_CONFIG_HOME` to a fresh `std::env::temp_dir().join(format!("herdr-rename-{case}-{}", std::process::id()))`, builds `sessions` under `crate::config::app_dir_name()` like `list_sessions_skips_reserved_default_directory` at `:1139`, and cleans up)

```rust
#[test] fn rename_moves_stopped_session_folder() {
    // sessions/work/state.json exists
    let info = rename_session("work", "play").unwrap();
    assert_eq!(info.name, "play");
    assert!(!sessions.join("work").exists());
    assert!(sessions.join("play").join("state.json").exists());
}
#[test] fn rename_rejects_default_on_either_side() {
    assert!(rename_session(DEFAULT_SESSION_NAME, "x").unwrap_err().contains("default"));
    assert!(rename_session("work", DEFAULT_SESSION_NAME).unwrap_err().contains("reserved"));
}
#[test] fn rename_rejects_existing_target_and_missing_source() {
    assert!(rename_session("work", "play").unwrap_err().contains("already exists")); // both dirs exist
    assert!(rename_session("ghost", "new").unwrap_err().contains("does not exist"));
}
#[test] fn rename_rejects_invalid_names() {
    assert!(rename_session("work", "../x").is_err());
    assert!(rename_session("work", "has space").is_err());
}
#[cfg(unix)] #[test] fn rename_rejects_running_session() {
    // bind a std::os::unix::net::UnixListener at api_socket_path_for(Some("live"))
    assert!(rename_session("live", "other").unwrap_err().contains("is running"));
    assert!(sessions.join("live").exists());
}
#[test] fn rename_clears_stale_socket_files() {
    // sessions/work/herdr.sock exists as a plain file (nothing listening)
    rename_session("work", "play").unwrap();
    assert!(!sessions.join("play").join("herdr.sock").exists());
}
```

And in `src/cli.rs` tests:

```rust
#[test] fn session_rename_parser_accepts_json_and_terminator() {
    assert_eq!(super::parse_session_rename_args(&s(&["a", "b"])).unwrap(), ("a".into(), "b".into(), false));
    assert_eq!(super::parse_session_rename_args(&s(&["--json", "a", "b"])).unwrap().2, true);
    assert_eq!(super::parse_session_rename_args(&s(&["--", "-a", "b"])).unwrap().0, "-a");
    assert!(super::parse_session_rename_args(&s(&["a"])).is_err());
    assert!(super::parse_session_rename_args(&s(&["a", "b", "c"])).is_err());
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test --locked --bin herdr rename`
Expected: compile error, `rename_session` / `parse_session_rename_args` not found.

- [ ] **Step 3: Implement** `exact_session_dir`, `rename_session`, `select_for_launch` in `src/session.rs`; `session_rename` + `parse_session_rename_args` + help line in `src/cli.rs`; the `rename` subcommand in `src/cli/spec.rs`.

- [ ] **Step 4: Run to verify they pass, plus the neighbours**

Run: `cargo test --locked --bin herdr rename && cargo test --locked --bin herdr session && cargo test --locked --bin herdr spec`
Expected: all PASS (spec tests include the clap description walk `assert_command_descriptions`).

- [ ] **Step 5: Commit**

```bash
git add src/session.rs src/cli.rs src/cli/spec.rs
git commit -m "feat: add herdr session rename"
```

---

### Task 2: Picker model (pure state)

**Files:**
- Create: `src/client/session_picker/mod.rs` (for now only `pub(crate) mod model;` — runner comes in Task 4)
- Create: `src/client/session_picker/model.rs` (types + `#[cfg(test)] mod tests`)
- Modify: `src/client/mod.rs` — add `pub(crate) mod session_picker;` beside the other `mod` lines (`:15-40`).

**Interfaces:**
- Consumes: `crate::session::{SessionInfo, validate_name, DEFAULT_SESSION_NAME}`; `crossterm::event::{KeyEvent, KeyCode, KeyModifiers, MouseEventKind, MouseButton}`.
- Produces (all `pub(crate)` in `model.rs`):

```rust
pub(crate) enum PickerSessionStatus { Running, Stopped, Unavailable }
pub(crate) struct PickerSession { pub name: String, pub status: PickerSessionStatus }
impl From<&SessionInfo> for PickerSession   // connection_error → Unavailable, running → Running, else Stopped

pub(crate) struct PickerOptions {
    pub preselect: Option<String>,      // HERDR_SESSION / pane session
    pub inside_session: Option<String>, // Some only inside a herdr pane (HERDR_ENV=1)
    pub attach_allowed: bool,           // false inside a pane unless experimental.allow_nested
}
pub(crate) enum PickerRow<'a> { Session(&'a PickerSession), New }
pub(crate) enum PickerAction { MoveUp, MoveDown, Activate, New, Stop, Delete, Rename, Filter, Quit }
pub(crate) enum PickerMenuItem { Attach, Stop, Delete, Rename }   // right-click menu, this order
pub(crate) enum NamePurpose { New, Rename { from: String } }
pub(crate) enum PickerConfirm { Stop { name: String }, Delete { name: String, running: bool } }
pub(crate) enum PickerMode {
    Browse,
    Filter,
    NameInput { purpose: NamePurpose, input: String },
    Confirm(PickerConfirm),
    Menu { x: u16, y: u16, highlighted: usize },
}
pub(crate) enum PickerMessage { Info(String), Error(String) }
pub(crate) enum PickerHit { Row(usize), MenuItem(PickerMenuItem), ConfirmYes, ConfirmNo }
pub(crate) enum PickerEffect {
    None, Quit, Attach(String),
    Stop(String), Delete { name: String, stop_first: bool }, Rename { from: String, to: String },
}

pub(crate) fn browse_action(key: &KeyEvent) -> Option<PickerAction>;
pub(crate) fn validate_picker_name(name: &str, sessions: &[PickerSession]) -> Result<(), String>;

impl PickerState {
    pub(crate) fn new(sessions: Vec<PickerSession>, options: PickerOptions) -> Self;
    pub(crate) fn visible_rows(&self) -> Vec<PickerRow<'_>>;   // filtered sessions, then New (always last)
    pub(crate) fn selected(&self) -> usize;                    // index into visible_rows
    pub(crate) fn scroll(&self) -> usize;
    pub(crate) fn mode(&self) -> &PickerMode;
    pub(crate) fn filter(&self) -> &str;
    pub(crate) fn message(&self) -> Option<&PickerMessage>;
    pub(crate) fn set_message(&mut self, message: PickerMessage);
    pub(crate) fn set_viewport_rows(&mut self, rows: usize);   // clamps scroll so selection stays visible
    pub(crate) fn replace_sessions(&mut self, sessions: Vec<PickerSession>); // keeps selection by name
    pub(crate) fn select_name(&mut self, name: &str) -> bool;
    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> PickerEffect;
    pub(crate) fn handle_mouse(&mut self, hit: Option<PickerHit>, kind: MouseEventKind, x: u16, y: u16, at: std::time::Instant) -> PickerEffect;
}
```

Rules the implementer cannot infer:
- `browse_action`: Up/`k` → MoveUp, Down/`j` → MoveDown, Enter → Activate, `n` New, `s` Stop, `d` Delete, `r` Rename, `/` Filter, `q`/Esc/Ctrl-C → Quit. Movement wraps (top ↑ goes to New row, New ↓ goes to row 0), matching the zsh picker. Only `KeyEventKind::Press | Repeat` count.
- Scroll invariant after every mutation: `scroll <= selected < scroll + max(viewport_rows, 1)` and `scroll <= rows.len().saturating_sub(viewport_rows)`.
- Activate on a session row: `attach_allowed` → `Attach(name)`; else message `Error("detach from herdr first")` and `None`. Activate on New (or `n`) → `NameInput { New, input: prefill }` where prefill = filter text if non-empty, else `"default"` when there are no sessions, else `""`.
- NameInput: printable chars append, Backspace pops, Esc → Browse, Enter → `validate_picker_name` (Err → `Error(msg)`, stay in NameInput). New + valid → `Attach(input)` (or the attach-blocked message). Rename: unchanged name → Browse silently; valid → `Rename { from, to }`.
- `validate_picker_name` order: `validate_name(name)?`; leading `.` → `"session name cannot start with '.'"`; exists in `sessions` → `"session '{name}' already exists"`.
- Stop: on New → None. Not Running → `Info("'{name}' is not running")`. `inside_session == Some(name)` → `Confirm(Stop)`; else `Stop(name)` directly.
- Delete: `default` → `Error("cannot delete the default session")`; else `Confirm(Delete { running })`. Confirm yes (`y`/Enter/ConfirmYes) → `Delete { name, stop_first: running }`; no (`n`/Esc/ConfirmNo) → Browse.
- Rename: `default` → `Error("cannot rename the default session")`; Running → `Error("stop '{name}' before renaming")`; else `NameInput { Rename { from }, input: name }`.
- Filter mode: chars append to filter, Backspace pops, Enter → Browse keeping filter, Esc → clear filter and Browse. Match = case-insensitive substring of name. Selection kept by name when still visible, else New row if nothing matches, else 0.
- Mouse: left click on `Row(i)` selects; a second left click on the same row within 350 ms (same window as `ClientPaneClick::is_double_click_for`, `src/client/shell/state.rs:779`) → Activate. Wheel up/down → MoveUp/MoveDown (no wrap). Right click on `Row(i)` (a session row) selects it and opens `Menu { x, y, highlighted: 0 }`; in Menu, Up/Down/Enter/Esc and `MenuItem` clicks map to Activate/Stop/Delete/Rename; a click with `hit == None` closes the menu.
- Any key/mouse in Browse clears the previous message.

- [ ] **Step 1: Write the failing tests** (`model.rs` tests; helper `fn sessions(names: &[(&str, PickerSessionStatus)]) -> Vec<PickerSession>`, `fn key(c: KeyCode) -> KeyEvent`)

```rust
#[test] fn selection_stays_visible_for_any_height() {
    for count in 0..=30 { for height in 1..=12 {
        let mut s = PickerState::new(n_sessions(count), opts());
        s.set_viewport_rows(height);
        for _ in 0..(count + 3) { s.handle_key(key(KeyCode::Down)); assert_visible(&s, height); }
        for _ in 0..(count + 3) { s.handle_key(key(KeyCode::Up));   assert_visible(&s, height); }
        s.set_viewport_rows(1.max(height / 2)); assert_visible(&s, 1.max(height / 2)); // resize
    }}
}
#[test] fn keys_map_to_actions() {
    assert_eq!(browse_action(&key(KeyCode::Char('j'))), Some(PickerAction::MoveDown));
    assert_eq!(browse_action(&key(KeyCode::Up)), Some(PickerAction::MoveUp));
    assert_eq!(browse_action(&key(KeyCode::Enter)), Some(PickerAction::Activate));
    for (c, a) in [('n', New), ('s', Stop), ('d', Delete), ('r', Rename), ('/', Filter), ('q', Quit)] { … }
    assert_eq!(browse_action(&key(KeyCode::Esc)), Some(PickerAction::Quit));
    assert_eq!(browse_action(&KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)), Some(PickerAction::Quit));
    assert_eq!(browse_action(&key(KeyCode::Char('z'))), None);
}
#[test] fn movement_wraps_through_new_row() { /* 2 sessions: Up from 0 → selected()==2 (New); Down → 0 */ }
#[test] fn preselect_picks_named_row() { /* preselect "work" among [default, play, work] → selected()==2 */ }
#[test] fn missing_preselect_falls_back_to_first_row() { /* preselect "gone" → 0; empty list → 0 (New) */ }
#[test] fn picker_name_validation_reuses_session_rules() {
    let s = sessions(&[("default", Stopped), ("work", Stopped)]);
    assert!(validate_picker_name("ok-1.x_y", &s).is_ok());
    assert!(validate_picker_name(".hidden", &s).unwrap_err().contains("start with '.'"));
    assert!(validate_picker_name("work", &s).unwrap_err().contains("already exists"));
    assert!(validate_picker_name("default", &s).unwrap_err().contains("already exists"));
    assert!(validate_picker_name(&"a".repeat(65), &s).is_err());
    assert!(validate_picker_name("a b", &s).is_err());
}
#[test] fn enter_attaches_session_and_new_row_prompts() { /* Enter on "work" → Attach("work"); on New → NameInput{New,""}; type "fresh" + Enter → Attach("fresh") */ }
#[test] fn attach_blocked_inside_pane_without_nested() { /* attach_allowed=false: Enter → None + Error("detach from herdr first"); new-session Enter same */ }
#[test] fn default_session_cannot_be_deleted_or_renamed() { /* 'd' and 'r' on default → Error messages above, mode Browse */ }
#[test] fn rename_requires_stopped_session() { /* 'r' on Running → Error("stop 'x' before renaming"); on Stopped → NameInput prefilled "x"; "y"+Enter → Rename{x,y}; unchanged Enter → None + Browse */ }
#[test] fn stop_confirms_only_for_inside_session() { /* inside_session "work": 's' on work → Confirm(Stop); 'y' → Stop("work"); 's' on running "play" → Stop("play"); stopped → Info("'x' is not running") */ }
#[test] fn delete_confirms_and_stops_running_first() { /* 'd' running "work" → Confirm(Delete{running:true}); Enter → Delete{name:"work", stop_first:true}; stopped → stop_first:false; Esc → Browse + None */ }
#[test] fn filter_narrows_rows_and_keeps_new_row() { /* [default, web, api]: '/', "WE" → visible names [web] + New; Esc → filter "" and 3+1 rows */ }
#[test] fn filter_without_match_selects_new_row_and_prefills_name() { /* '/', "zzz", Enter → selected is New; Enter → NameInput{New, input:"zzz"} */ }
#[test] fn replace_sessions_keeps_selection_by_name() { /* select "work", replace with list where "work" moved index → still on "work"; removed → clamped */ }
#[test] fn double_click_attaches_and_wheel_moves() { /* click Row(1) at t, click Row(1) at t+200ms → Attach; at t+500ms → selection only; ScrollDown → selected+1 */ }
#[test] fn right_click_opens_menu_with_same_actions() { /* Down(Right) on Row(1) → Menu; MenuItem(Delete) click → Confirm(Delete{..}); hit None closes menu */ }
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test --locked --bin herdr session_picker::model`
Expected: compile error, `PickerState` not found.

- [ ] **Step 3: Implement** the types and methods above in `src/client/session_picker/model.rs` (rows filtered on demand from `sessions` + `filter`; `last_click: Option<(usize, Instant)>` and `viewport_rows: usize` live in the state).

- [ ] **Step 4: Run to verify they pass**

Run: `cargo test --locked --bin herdr session_picker::model`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/client/mod.rs src/client/session_picker/
git commit -m "feat: add session picker model"
```

---

### Task 3: Picker view (geometry + render, reusing shell overlay helpers)

**Files:**
- Create: `src/client/session_picker/view.rs` (+ tests)
- Modify: `src/client/shell/overlays.rs` — `panel` (`:221`), `popup` (`:264`), `button` (`:281`), `row` (`:286`) become `pub(in crate::client)`.
- Modify: `src/client/shell/render.rs` — `put_text` (`:368`), `put_right_text` (`:343`), `display_width` (`:375`) become `pub(in crate::client)`; add `pub(in crate::client) use overlays::{button, panel, popup, row};` next to the existing re-export at `:12`.
- Modify: `src/client/shell.rs` — add `pub(in crate::client) use render::{button, display_width, panel, popup, put_right_text, put_text, row};` next to `:42`.
- Modify: `src/client/session_picker/mod.rs` — `pub(crate) mod view;`

**Interfaces:**
- Consumes: Task 2 `PickerState`, `PickerRow`, `PickerMode`, `PickerMessage`, `PickerHit`, `PickerMenuItem`, `PickerSessionStatus`; `crate::app::state::Palette`; the re-exported helpers via `crate::client::shell::{panel, popup, button, row, put_text, put_right_text, display_width}`; `crate::ui::render_scrollbar_buffer`.
- Produces:

```rust
pub(crate) struct PickerGeometry { pub panel: Rect, pub search: Rect, pub list: Rect, pub message: Rect, pub footer: Rect }
pub(crate) fn picker_geometry(area: Rect) -> Option<PickerGeometry>;   // None = too small
pub(crate) fn list_viewport_rows(area: Rect) -> usize;                  // geometry.list.height, or 1
#[derive(Default)]
pub(crate) struct PickerHits { pub rows: Vec<(Rect, usize)>, pub menu: Vec<(Rect, PickerMenuItem)>, pub confirm_yes: Rect, pub confirm_no: Rect }
pub(crate) fn render_picker(buf: &mut Buffer, state: &PickerState, palette: &Palette) -> PickerHits;
pub(crate) fn hit_test(hits: &PickerHits, x: u16, y: u16) -> Option<PickerHit>;  // menu/confirm win over rows
```

Layout decisions: panel centered, width `min(area.width - 4, 72)`, height `area.height - 2`; `panel(buf, rect, palette.accent, palette.panel_bg)`; `" Sessions "` on the top border at `x+2` in `palette.accent`. Inner rows: search line (`" / filter by name"` in `overlay0` when empty and not focused, `" / {filter}"` otherwise; session count right-aligned via `put_right_text`), `─` separator in `surface1`, list (rest), message line (`Error` → `red`, `Info` → `green`), footer hints in `overlay0`: `↑/↓ j/k move · ↵ attach · n new · s stop · d delete · r rename · / filter · q quit`. `picker_geometry` returns `None` when `panel` would be `< 4` wide or the list would have `< 1` row (area under 24×7). Session row: `" {name}"` truncated with `crate::ui::truncate_end` to leave a right-aligned status column (`running` → `green`, `stopped` → `overlay0`, `unavailable` → `peach`) plus `" (current)"` in `subtext0` when `name == options.preselect`; New row `" + New session"` in `teal`; selected row uses the highlighted style from Global Constraints. Scrollbar in the list's last column when rows exceed the viewport. Overlays drawn on top: NameInput → `popup(area, 56, 7)` modelled on `render_rename_overlay` (`src/client/shell/overlays.rs:638`) with title `New session` / `Rename '{from}'` and buttons `" ↵ save "` / `" esc cancel "`; Confirm → `popup(area, 64, 6)` + red panel modelled on `render_confirm_close_overlay` (`:1250`) with titles `Stop '{name}'?` (detail `You are inside this session.`) / `Delete '{name}'?` (detail `It is running and will be stopped first.` when running, else `This removes its saved state.`); Menu → modelled on `render_context_menu` (`:165`) at the click position with labels `Attach`, `Stop`, `Delete`, `Rename`. Too small → `put_text` `"terminal too small"` at (0,0) clipped, empty hits.

- [ ] **Step 1: Write the failing tests** (`view.rs` tests; render into `Buffer::empty(Rect::new(0, 0, w, h))` with `Palette::catppuccin()`; helper `fn line(buf, y) -> String`)

```rust
#[test] fn render_shows_title_rows_status_and_new_row() {
    // 80×20, [default stopped, work running]
    assert!(all_text(&buf).contains("Sessions"));
    assert!(row_text_containing(&buf, "work").contains("running"));
    assert!(all_text(&buf).contains("+ New session"));
    assert_eq!(hits.rows.len(), 3);
}
#[test] fn selected_row_is_rendered_after_scrolling() {
    // 60×10, 40 sessions s00..s39; viewport = list_viewport_rows(area); select s35 by Down presses
    assert!(all_text(&buf).contains("s35"));
    assert!(hits.rows.iter().any(|(_, i)| *i == state.selected()));
}
#[test] fn render_survives_tiny_and_zero_areas() {
    for (w, h) in [(0, 0), (1, 1), (20, 5), (23, 6), (24, 7), (200, 3)] { render_picker(&mut Buffer::empty(Rect::new(0,0,w,h)), &state, &p); }
    assert!(all_text(&render_at(20, 5)).contains("terminal too small"));
    assert!(picker_geometry(Rect::new(0, 0, 20, 5)).is_none());
}
#[test] fn long_name_truncates_but_status_stays_visible() {
    // 40×12, one running session with a 64-byte name
    let r = row_text_containing(&buf, "aaaa");
    assert!(r.contains("running"));
}
#[test] fn hit_test_maps_rows_and_prefers_overlay() {
    // click inside hits.rows[1].0 → Some(PickerHit::Row(1)); with Confirm mode, a point inside confirm_yes → ConfirmYes
}
#[test] fn list_viewport_matches_geometry() { assert_eq!(list_viewport_rows(area), picker_geometry(area).unwrap().list.height as usize); }
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test --locked --bin herdr session_picker::view`
Expected: compile error, `render_picker` not found.

- [ ] **Step 3: Implement** the visibility changes and `view.rs` per the layout decisions above.

- [ ] **Step 4: Run to verify they pass, and that the shell still builds its overlays**

Run: `cargo test --locked --bin herdr session_picker && cargo test --locked --bin herdr client::shell`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/client/shell.rs src/client/shell/render.rs src/client/shell/overlays.rs src/client/session_picker/
git commit -m "feat: render session picker"
```

---

### Task 4: Terminal runner and effect execution

**Files:**
- Modify: `src/client/session_picker/mod.rs` — runner, terminal guard, `SessionOps`, tests.

**Interfaces:**
- Consumes: Task 2 model, Task 3 view; `crate::session::{list_sessions, stop_session, delete_session, rename_session, parse_target_name}` (Task 1 for `rename_session`).
- Produces:

```rust
pub(crate) struct PickerContext { pub options: PickerOptions, pub palette: Palette }
pub(crate) enum PickerOutcome { Attach(String), Quit }
pub(crate) fn run_session_picker(context: PickerContext) -> std::io::Result<PickerOutcome>;

pub(crate) trait SessionOps {
    fn list(&mut self) -> std::io::Result<Vec<PickerSession>>;
    fn stop(&mut self, name: &str) -> Result<(), String>;
    fn delete(&mut self, name: &str) -> Result<(), String>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String>;
}
struct LocalSessionOps;   // stop = stop_session(parse_target_name(name)?.as_deref()); others call session.rs directly
fn execute_effect(state: &mut PickerState, effect: PickerEffect, ops: &mut impl SessionOps) -> Option<PickerOutcome>;
```

- `execute_effect`: `Attach(n)` → `Some(PickerOutcome::Attach(n))`; `Quit` → `Some(Quit)`; `Stop`/`Delete`/`Rename` → run via `ops` (`Delete { stop_first: true }` = `stop` then `delete`, abort on the first error), set `Info("stopped 'x'")` / `Info("deleted 'x'")` / `Info("renamed 'x' → 'y'")` or `Error(<ops error>)`, then `state.replace_sessions(ops.list()?)` (list error → `Error`), after a rename `state.select_name(to)`; return `None`.
- Runner: `ratatui::init()` (raw mode + alternate screen + panic restore hook) then `crossterm::execute!(stdout, EnableMouseCapture)`; guard `struct PickerTerminal` whose `Drop` runs `DisableMouseCapture` and `ratatui::restore()` so every exit path (Ok, `?`, panic) restores the terminal. Loop: `state.set_viewport_rows(view::list_viewport_rows(terminal.size()?.into()))`, `terminal.draw(|f| hits = view::render_picker(f.buffer_mut(), &state, &palette))`, `crossterm::event::read()?`: `Key` → `handle_key`; `Mouse` → `handle_mouse(view::hit_test(&hits, col, row), kind, col, row, Instant::now())`; `Resize` → loop (next iteration re-measures). Before a Stop/Delete effect, set `Info("stopping 'x'…")` and draw once, because `stop_session` can block up to 15 s (`STOP_WAIT_TIMEOUT`, `src/session.rs:14`). Initial list from `LocalSessionOps.list()`.

- [ ] **Step 1: Write the failing tests** (fake `struct FakeOps { calls: Vec<String>, fail: Option<&'static str>, sessions: Vec<PickerSession> }`)

```rust
#[test] fn delete_running_stops_then_deletes() {
    execute_effect(&mut state, PickerEffect::Delete { name: "work".into(), stop_first: true }, &mut ops);
    assert_eq!(ops.calls, ["stop work", "delete work", "list"]);
    assert!(matches!(state.message(), Some(PickerMessage::Info(m)) if m == "deleted 'work'"));
}
#[test] fn delete_stopped_skips_stop() { /* stop_first:false → ["delete work", "list"] */ }
#[test] fn failed_effect_reports_error_and_reloads() {
    // ops.fail = Some("stop") → calls ["stop work", "list"], no delete; message Error(<fake text>); returns None
}
#[test] fn rename_selects_new_name_after_reload() { /* ops.sessions after rename contain "play" → state's selected row is "play" */ }
#[test] fn attach_and_quit_end_the_loop() {
    assert!(matches!(execute_effect(&mut s, PickerEffect::Attach("w".into()), &mut ops), Some(PickerOutcome::Attach(n)) if n == "w"));
    assert!(matches!(execute_effect(&mut s, PickerEffect::Quit, &mut ops), Some(PickerOutcome::Quit)));
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test --locked --bin herdr session_picker::tests`
Expected: compile error, `execute_effect` not found.

- [ ] **Step 3: Implement** `SessionOps`, `LocalSessionOps`, `execute_effect`, `PickerTerminal`, `run_session_picker`.

- [ ] **Step 4: Run to verify they pass**

Run: `cargo test --locked --bin herdr session_picker`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/client/session_picker/mod.rs
git commit -m "feat: run session picker in terminal"
```

---

### Task 5: Launch integration (`herdr` on a TTY)

**Files:**
- Create: `src/client/session_picker/launch.rs` (+ tests); `mod.rs` gets `pub(crate) mod launch;`
- Modify: `src/config/model.rs` — `SessionConfig` (`:267`) gets `pub launch_picker: bool` (doc comment `/// Open the session picker when plain `herdr` starts on a terminal. Default: true.`), default `true` (`:276`).
- Modify: `src/main.rs` — strip the flag after `configure_from_args` (`:527`); picker block after `exit_if_nested_disabled` on the default launch path (`:797-798`); `--help` (`:617-689`) gets `println!("  --no-picker         Skip the session picker and attach to the default session");`; `DEFAULT_CONFIG` `[session]` block (`:398-403`) gets `# Open the session picker when plain \`herdr\` starts on a terminal.` / `# launch_picker = true`.
- Modify: `src/cli/spec.rs` — top-level `command()` (`:8`) gets `.arg(flag("no-picker").help("Skip the session picker and attach to the default session"))`.
- Modify: `docs/next/website/src/data/config-reference.json` — add `session.launch_picker` (boolean, default `"true"`) to the `session` section after `session.startup_per_agent_delay_ms` (`:1440`).

**Interfaces:**
- Consumes: Task 4 `run_session_picker`, `PickerContext`, `PickerOutcome`; Task 2 `PickerOptions`; Task 1 `session::select_for_launch`; `crate::app::client_palette_from_config`; `crate::session::{active_name, explicit_session_requested, DEFAULT_SESSION_NAME}`; `crate::api::SOCKET_PATH_ENV_VAR`; `crate::{HERDR_ENV_VAR, HERDR_ENV_VALUE}`.
- Produces (`launch.rs`):

```rust
pub(crate) const NO_PICKER_FLAG: &str = "--no-picker";
pub(crate) fn take_no_picker_flag(args: Vec<String>) -> (Vec<String>, bool);  // removes every --no-picker before a "--"
pub(crate) struct LaunchPickerInputs {
    pub no_picker: bool, pub config_enabled: bool, pub explicit_session: bool,
    pub socket_override: bool, pub stdin_tty: bool, pub stdout_tty: bool, pub has_command: bool,
}
pub(crate) fn should_open_launch_picker(inputs: &LaunchPickerInputs) -> bool; // all "off" conditions false, both TTYs true
pub(crate) fn picker_options(attach_allowed: bool) -> PickerOptions;
    // preselect = session::active_name().or(Some(DEFAULT_SESSION_NAME)), inside_session = preselect when HERDR_ENV == HERDR_ENV_VALUE else None
pub(crate) fn run_and_select(config: &Config, attach_allowed: bool) -> std::io::Result<bool>;
    // runs the picker; Attach(name) → session::select_for_launch(&name) (map Err to io::Error::other) → Ok(true); Quit → Ok(false)
```

main.rs wiring:
- Right after `configure_from_args`: `let (args, no_picker) = client::session_picker::launch::take_no_picker_flag(args);` — before `remote::extract_remote_args`, so the flag never reaches the remote or unknown-flag checks (`:712-741`) and needs no `known_flags` entry.
- After `exit_if_nested_disabled(&loaded_config.config)` (`:798`): build `LaunchPickerInputs { no_picker, config_enabled: loaded_config.config.session.launch_picker, explicit_session: session::explicit_session_requested(), socket_override: std::env::var_os(api::SOCKET_PATH_ENV_VAR).is_some(), stdin_tty: io::stdin().is_terminal(), stdout_tty: io::stdout().is_terminal(), has_command: args.len() > 1 }`; if `should_open_launch_picker`, call `run_and_select(&loaded_config.config, true)`; `Ok(false)` → `return Ok(())` (exit 0); `Err(e)` → `eprintln!("herdr: {e}")`, exit 1. Then the existing `auto_detect_launch` runs unchanged with the selected session. The `HERDR_SESSION` silent-attach (`src/session.rs:86-90`) is untouched for non-TTY because the picker never runs there.

- [ ] **Step 1: Write the failing tests**

```rust
// launch.rs
#[test] fn picker_opens_only_on_plain_tty_launch() {
    let on = LaunchPickerInputs { no_picker: false, config_enabled: true, explicit_session: false, socket_override: false, stdin_tty: true, stdout_tty: true, has_command: false };
    assert!(should_open_launch_picker(&on));
    for off in [
        LaunchPickerInputs { no_picker: true, ..on }, LaunchPickerInputs { config_enabled: false, ..on },
        LaunchPickerInputs { explicit_session: true, ..on }, LaunchPickerInputs { socket_override: true, ..on },
        LaunchPickerInputs { stdin_tty: false, ..on }, LaunchPickerInputs { stdout_tty: false, ..on },
        LaunchPickerInputs { has_command: true, ..on },
    ] { assert!(!should_open_launch_picker(&off)); }
}
#[test] fn no_picker_flag_is_stripped_before_separator_only() {
    assert_eq!(take_no_picker_flag(s(&["herdr", "--no-picker"])), (s(&["herdr"]), true));
    assert_eq!(take_no_picker_flag(s(&["herdr", "session", "list", "--no-picker"])), (s(&["herdr", "session", "list"]), true));
    assert_eq!(take_no_picker_flag(s(&["herdr", "x", "--", "--no-picker"])).1, false);
}
#[test] fn picker_options_preselect_env_session_and_mark_inside_only_in_pane() {
    // env_lock; HERDR_SESSION=work, HERDR_ENV unset → preselect Some("work"), inside None
    // HERDR_ENV=1 → inside Some("work"); HERDR_SESSION unset → preselect Some("default")
}
// config/model.rs
#[test] fn launch_picker_defaults_on_and_parses() {
    assert!(Config::default().session.launch_picker);
    let c: Config = toml::from_str("[session]\nlaunch_picker = false\n").unwrap();
    assert!(!c.session.launch_picker);
}
// cli/spec.rs (existing tests module)
#[test] fn top_level_accepts_no_picker_flag() { assert!(has_option(&command(), "no-picker")); }
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test --locked --bin herdr launch_picker && cargo test --locked --bin herdr session_picker::launch && cargo test --locked --bin herdr no_picker`
Expected: compile errors (`launch_picker` field, `launch` module missing).

- [ ] **Step 3: Implement** `launch.rs`, the config field, the main.rs wiring, help line, `DEFAULT_CONFIG` lines, spec flag, config-reference entry.

- [ ] **Step 4: Run tests and the config-reference check**

Run: `cargo test --locked --bin herdr launch_picker && cargo test --locked --bin herdr session_picker && cargo test --locked --bin herdr spec && cargo test --locked --bin herdr default_config && python3 scripts/config_reference_check.py`
Expected: all PASS; the check prints no missing/stale keys.

- [ ] **Step 5: Manual smoke (throwaway config dir, outside any herdr pane)**

Run: `XDG_CONFIG_HOME=$(mktemp -d) env -u HERDR_SOCKET_PATH -u HERDR_CLIENT_SOCKET_PATH -u HERDR_ENV -u HERDR_SESSION cargo run --`
Expected: full-screen picker; resize the window → redraws; click / double-click / wheel work; `q` exits 0 with the shell prompt restored. Then `cargo run -- --no-picker` attaches straight to `default`, and `cargo run -- --session work` attaches straight to `work`.

- [ ] **Step 6: Commit**

```bash
git add src/client/session_picker/ src/config/model.rs src/main.rs src/cli/spec.rs docs/next/website/src/data/config-reference.json
git commit -m "feat: open session picker on launch"
```

---

### Task 6: `herdr session list` on a TTY (incl. inside a pane)

**Files:**
- Modify: `src/client/session_picker/launch.rs` (+ tests)
- Modify: `src/main.rs` — block immediately before `finish_cli(cli::maybe_run(&args))?;` (`:558`); `should_block_nested` (`:452`) becomes `pub(crate)`.

**Interfaces:**
- Consumes: Task 5 `run_and_select`, `NO_PICKER_FLAG` stripping; `should_block_nested(&Config) -> bool` (`src/main.rs:452`).
- Produces: `pub(crate) fn should_open_session_list_picker(args: &[String], no_picker: bool, stdin_tty: bool, stdout_tty: bool) -> bool` — true only for exactly `["herdr", "session", "list"]` (no `--json`, no extra args), `!no_picker`, both TTYs. `[session] launch_picker` does not affect it; `--no-picker` (or a pipe, or `--json`) prints today's table.

main.rs wiring: if `should_open_session_list_picker(&args, no_picker, …)`: `let loaded = config::Config::load();` `let attach_allowed = !should_block_nested(&loaded.config);` `match run_and_select(&loaded.config, attach_allowed)` → `Ok(true)` → `args = vec![args[0].clone()]` and fall through (the launch picker will not reopen because `select_for_launch` marked the session explicit; the later `exit_if_nested_disabled` passes because attach was only possible when allowed); `Ok(false)` → `return Ok(())`; `Err(e)` → `eprintln!("herdr: {e}")`, exit 1. Inside a pane the model already shows `"detach from herdr first"` on attach / new and confirms before stopping the pane's own session (Task 2 `attach_blocked_inside_pane_without_nested`, `stop_confirms_only_for_inside_session`).

- [ ] **Step 1: Write the failing test**

```rust
#[test] fn session_list_picker_only_for_bare_tty_list() {
    assert!(should_open_session_list_picker(&s(&["herdr", "session", "list"]), false, true, true));
    assert!(!should_open_session_list_picker(&s(&["herdr", "session", "list", "--json"]), false, true, true));
    assert!(!should_open_session_list_picker(&s(&["herdr", "session", "list"]), true, true, true));
    assert!(!should_open_session_list_picker(&s(&["herdr", "session", "list"]), false, false, true));
    assert!(!should_open_session_list_picker(&s(&["herdr", "session", "list"]), false, true, false));
    assert!(!should_open_session_list_picker(&s(&["herdr", "session", "stop", "x"]), false, true, true));
}
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test --locked --bin herdr session_list_picker`
Expected: compile error, function not found.

- [ ] **Step 3: Implement** `should_open_session_list_picker` and the main.rs block.

- [ ] **Step 4: Run tests and smoke**

Run: `cargo test --locked --bin herdr session_picker && cargo test --locked --bin herdr nested`
Expected: PASS.
Run: `XDG_CONFIG_HOME=$(mktemp -d) cargo run -- session list | cat` and `cargo run -- session list --json`
Expected: today's table / JSON, no picker. From inside a herdr pane: `cargo run -- session list` opens the picker on the pane's session; Enter shows `detach from herdr first`; `s` on that session asks for confirmation.

- [ ] **Step 5: Commit**

```bash
git add src/client/session_picker/launch.rs src/main.rs
git commit -m "feat: open picker for session list"
```

---

### Task 7: Full verification

**Files:** none new (fixes only, in whichever task's files fail).

- [ ] **Step 1: Format and lint**

Run: `just lint` (= `cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings`; `just` and `cargo-nextest` are not installed on this machine yet — install with `cargo install just cargo-nextest --locked`, or run the two cargo commands directly)
Expected: no diff, no warnings.

- [ ] **Step 2: Windows target lint** (catches visibility/cfg mistakes in the shared code)

Run: `just windows-lint` (needs `just setup-windows-cross` once; skip with a note if the SDK is not set up)
Expected: PASS.

- [ ] **Step 3: Full test suite**

Run: `just check`
Expected: fmt check, nextest, maintenance, UI hot-path architecture, integration-asset and docs-contract tests all PASS.

- [ ] **Step 4: Commit any fixes**

```bash
git add -u
git commit -m "chore: fix lint for session picker"
```

---

## Self-review notes

- Spec coverage: trigger + non-TTY (T5), `HERDR_SESSION` preselect-only (T5 `picker_options`), inside-pane block + `session list` picker + "detach from herdr first" + inside-stop confirm (T2, T6), opt-outs config + flag (T5), screen/scroll/resize/mouse/right-click menu (T2–T4), keys incl. `/` filter (T2), name validation reuse (T2), default protections, rename-stopped-only, delete = stop+delete (T2, T4), real rename command (T1), attach = `--session` path (T1 `select_for_launch`, T5), no-sessions prefill (T2; note: `list_sessions` always includes `default`, `src/session.rs:197`, so in practice the empty case only appears through the filter), remote picker decision (Global Constraints).
- Not implemented by decision: pane/space counts (no cheap source).
