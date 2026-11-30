# Space list: orchestrator tree, search, full labels, copy ids

Fork-only feature for `Adin-bima/herdr`. Date: 2026-11-30.

## Intent

The user runs agent "waves": one orchestrator agent spawns many spaces (workspaces)
for workers, reviewers and consults, all in the same herdr session as the user's
other conversations. Today the sidebar is one flat list (19+ spaces), and it is hard
to tell which space belongs to which orchestrator. The user wants a tree view where
every orchestrator is the parent of the spaces it spawned.

Alongside that, the same list should be searchable, show long labels in full
(wrapped, never cut with an ellipsis), and let the user copy a space id or pane id.

## Goals

1. Two list modes: **default** (today's list) and **orchestrator** (tree by spawner).
2. herdr records which space spawned a space, automatically, persisted, exposed in
   the API.
3. Search/filter the space list.
4. Long space labels wrap onto extra lines instead of being truncated.
5. Copy a space id (e.g. `w1Z`) or pane id (e.g. `w1Z:p1`) to the clipboard.

## Non-goals

- Changing wave commands/scripts in the wiki. Recording must work with the
  existing `herdr workspace create` / `herdr worktree create` calls.
- Moving spaces between sessions or cross-session trees.
- Upstreaming to `herdrdev/herdr` (may happen later, not a requirement).

## Anti-goals

- Spaces silently disappear from view in orchestrator mode (every space must still
  be reachable, orphan or not).
- Render-path slowdown: wrapping/tree building done per frame per pane.
- A one-off UI that does not look/behave like existing herdr menus and toggles.

## Approaches (decided)

- **A. Record parent automatically from the caller (chosen by the user).** When
  `workspace create` / `worktree create` runs inside a herdr pane, the CLI sends the
  caller's `HERDR_PANE_ID`; the server resolves it to the caller's workspace and
  stores `parent_workspace_id` on the new workspace. `--parent <workspace_id>`
  overrides, `--no-parent` disables. Works for all orchestrators without changing
  wave commands.
- B. Explicit `--parent` only. Rejected: every wave command must change, one forgotten
  flag orphans a space.
- C. Infer from label conventions (wave prefixes). Rejected: fragile, no nesting.

## Design

### Server / runtime (shared fact)

- `Workspace` gains `parent_workspace_id: Option<String>` (stable public workspace
  id, not display number). Persisted in the session snapshot
  (`src/persist/snapshot.rs`, next to `worktree_space`), so it survives server
  restarts.
- **Wire compatibility (decided, Claude's call): follow AGENTS.md "Stable client
  endpoint contract".** The fork stays able to talk to upstream servers/clients and
  to keep merging upstream. Concretely:
  - JSON API workspace objects (`workspace list`, `workspace get`, snapshot, relevant
    events) get an optional `parent_workspace_id` field; bundled API schema updated.
    Adinverse Studio and other JSON clients can then draw the same tree.
  - The TUI sidebar is fed by the frozen bincode `shell.snapshot.v1` codec
    (`src/protocol/endpoint.rs:18`, `ClientShellWorkspace` at
    `src/protocol/wire.rs:1021`, digests at `wire.rs:1863`). Do not touch v1: add a
    new negotiated codec (e.g. `shell.snapshot.v2`) carrying the parent id, with v1 as
    fallback. Against a v1-only server the orchestrator mode simply shows every space
    as a root.
  - `workspace.create` / `worktree.create` are frozen method shapes
    (`tests/fixtures/endpoint-method-shapes-v1.json:31,36`). Carry the parent through a
    new method name or a separately advertised capability, never by adding a field an
    old server would ignore while reporting success.
- Set on creation:
  - Panes already export `HERDR_WORKSPACE_ID` (`src/integration/env.rs:10`). The CLI
    `workspace create` / `worktree create` sends it as the parent directly; no
    pane → workspace lookup needed.
  - **Same session only (Claude's call):** workspace ids are per server process
    (`src/workspace.rs:104-110`), so `w1Z` exists in every session. The CLI sends the
    env parent only when the caller's `HERDR_SOCKET_PATH`
    (`src/integration/env.rs:30`) equals the target session's socket. Otherwise no
    parent (e.g. `herdr --session B workspace create` run from session A).
  - `--parent <workspace_id>` wins over the env; `--no-parent` sends none.
  - Created from the TUI (keybinding/mouse): no parent (user-created).
  - Unknown/closed parent id: create the workspace without a parent (no error), so
    spawning never fails because of this feature.
- New CLI + API command `herdr workspace set-parent <workspace_id> <parent_id|--none>`
  to tag existing spaces once. Reject cycles (a space cannot become its own
  ancestor) with a clear error.
- When a parent workspace closes, its children keep their stale
  `parent_workspace_id`; the view treats them as roots (see orphans).
- **Id reuse after restart:** `reserve_workspace_ids` (`src/workspace.rs:151-170`)
  restarts the counter at the highest restored id + 1, so a closed parent's id can be
  handed to a new space and stale children would attach to it. Fix: also reserve
  past every stored `parent_workspace_id`, so ids referenced as parents are never
  reissued.

### TUI (presentation only)

All of the following lives in the client (`src/client/shell/`), not the server.

**Mode toggle**
- The sidebar header is plain text `" spaces"` today (`src/client/shell/sidebar.rs:223`).
  Add a clickable mode indicator to it (e.g. ` spaces ▾ tree` / ` spaces ▾ list`),
  using the same caret glyphs and hit-testing style as the worktree group caret
  (`sidebar.rs:603-631`). Also a keybinding action
  (`toggle_space_tree`, unbound by default, configurable like other actions) and an
  entry in the global menu.
- The chosen mode is remembered per client in TUI preferences
  (`src/client/shell/preferences.rs`).

**Orchestrator mode (tree)**
- Roots: spaces without a parent or whose parent no longer exists (orphans), in
  today's order.
- Children listed under their parent in creation order, indented with tree connectors
  (`├`, `└`, `│`), recursively (any depth).
- A parent with children has a collapse/expand caret, reusing the
  collapsed-groups mechanism (`state.collapsed_groups`, `render_parent_group_toggle`).
  A collapsed parent shows its children's aggregate agent status (like collapsed
  worktree groups do via `displayed_workspace_status`).
- Worktree grouping (`worktree_space`) is not applied in this mode; the spawner tree
  is the only structure. Default mode keeps today's worktree grouping unchanged.
- Number keys / workspace numbers keep meaning the same as today (they refer to the
  workspace, not the visual row).

**Search**
- Sidebar search opened with `/` in navigate mode (`ClientShellMode::Navigate`,
  `src/client/shell/state.rs:271`; there is no separate "sidebar focus" state), by a
  keybinding action (`search_spaces`), and by clicking a search affordance in the
  sidebar header.
- Remote/aggregate endpoint sections (`src/client/shell/endpoint_sidebar.rs`): the
  tree applies per endpoint where the parent field is available; endpoints that do
  not send it list their spaces as roots. Search covers all visible sections.
- Case-insensitive substring match on space label and space id.
- Default mode: non-matching rows hidden. Orchestrator mode: matching rows plus their
  ancestors shown (ancestors dimmed if they do not match), collapsed parents forced
  open while the filter is active.
- Enter focuses the highlighted match, Esc clears the filter and closes search;
  ↑/↓ moves through matches. Empty result shows a single "no match" line.

**Full labels (wrap)**
- Space labels wrap onto as many lines as needed within the sidebar width, in both
  modes and in the collapsed/mobile variants that currently call `truncate_end`
  for workspace labels. Status/metadata tokens keep their current placement on the
  first line; wrapped continuation lines are indented to the label column.
- Rows become variable height; mouse hit-testing and scrolling use the wrapped row
  heights.
- Wrapping is computed when the snapshot or sidebar width changes and cached, never
  per pane per frame (see AGENTS.md "Multiplicative performance paths").

**Copy ids**
- Space row context menu (`ClientContextMenuAction`): add "Copy space id".
- Pane context menu: add "Copy pane id".
- Copy uses the existing clipboard path (`selection.rs` / `platform::write_clipboard`
  with OSC 52 fallback, which also works over SSH). A short toast/notice confirms
  ("Copied w1Z").

## Constraints

- Follow `AGENTS.md`: state vs runtime separation, pure render, neutral server/API
  names (`parent_workspace_id`, not "tree"/"sidebar"), platform code isolated.
- Tests: unit tests for parent resolution (env, `--parent`, `--no-parent`, unknown
  pane), cycle rejection in `set-parent`, snapshot round-trip, tree building with
  orphans and nesting, search with ancestors, wrap layout and hit-testing.
- Fork distribution: the user installs the fork build as `~/.local/bin/herdr`.
  `herdr update` must not silently replace the fork with upstream (builder's call how:
  disable or point at fork releases; say which in the plan).

## Left to the builder

- Exact keybinding defaults beyond `/` in a focused sidebar.
- Exact glyphs/colors, within the existing theme palette.
- Which events carry `parent_workspace_id` beyond workspace created/updated.
