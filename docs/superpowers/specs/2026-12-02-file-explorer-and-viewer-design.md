# File explorer + read-only viewer + mention to agent

Fork-only feature for `Adin-bima/herdr`. Date: 2026-12-02.

## Intent

The user wants Adinverse Studio's file explorer inside the herdr TUI: browse the
focused space's files, read a file without leaving herdr, block lines of code and
hand them to an agent as a mention. Nothing is editable in the TUI.

## Reference: Adinverse Studio (`~/Workspaces/klickers/herdr-shell`, origin/main ff307ab)

- `src/App.svelte`: explorer is a panel on the **right**, toggled from the tab bar
  (`toggleExplorer`, SidebarRight icon in `SessionTabs.svelte` / `HerdrTabBar.svelte`),
  closed unless opened, resizable (`keyResize`/`startDrag` in `src/lib/explorer.ts`).
- `src/lib/explorer.ts` `activeSpace()`: root = focused space's worktree checkout,
  else the pane cwd.
- The viewer (`ViewerArea.svelte`) is a column between the terminal and the tree.
- `src/lib/menus.ts`: tree entry context menu (copy path, open folder, agent reference).

## Goals

1. Right-side **Files** panel, closed by default, toggled by a keybinding
   (`keys.toggle_files`, default `prefix+e`) and a clickable toggle on the tab bar's
   right edge. Width adjustable (drag the left border, keyboard resize), remembered
   in client preferences like `space_list_mode`.
2. Tree rooted at the focused space: `worktree` checkout path when the space is a
   worktree, else the focused pane's `foreground_cwd` / `cwd` (all already in
   `ClientShellSnapshot`). Root follows focus changes.
3. **Symlinks** shown as `name → target`. A symlink to a directory expands
   (loop guard: skip a directory whose canonical path is already an ancestor on the
   current branch). Broken links shown in the error color and cannot be opened.
   Paths in mentions keep the symlink path, not the resolved target.
4. Clicking/Enter on a file opens a **read-only viewer** column between the panes
   and the tree (Adinverse layout). Line numbers, plain text (no syntax highlight in
   v1), scroll by wheel/keys, Esc or close button hides it. Binary or >2 MB files
   show a one-line notice instead of content.
5. **Line selection**: drag with the mouse or shift+arrows selects whole lines;
   the selection is highlighted.
6. **Right-click** (tree entry or viewer selection) opens a context menu in herdr's
   existing context-menu style:
   - `Mention to agent ▸` submenu: agents in the same space, last-focused agent
     first. Pastes into that agent pane as a bracketed paste, **no Enter**:
     file → `@<path>`, selection → `@<path>#L<start>-<end>` (single line `#L<n>`).
     `<path>` is relative to the explorer root.
   - `Copy path`, `Copy relative path`.
   - `Open in file manager` (reveal: `xdg-open` on the parent dir; directory → the dir
     itself), `Open with default app` (`xdg-open` on the file). Reuse
     `crate::platform::open_url`.
7. **File search** (user 2026-12-02): always-visible `search files` field at the top
   of the panel (same behavior as the space search field). Recursive,
   case-insensitive name/path search under the root, mirroring Adinverse Studio
   `FileSearch.svelte` + `filesOf` (list cached per root, max 50 000). Walk runs off
   the render/input path, skips `.git`, `node_modules`, `target`, `.worktrees`, does
   not follow directory symlinks. Enter/click opens the viewer; right-click gives the
   same context menu.

## Non-goals

- Editing, creating, renaming or deleting files from the TUI.
- Syntax highlighting, git status badges, file watching (v1 rereads a directory on
  expand and on an explicit refresh key).
- Remote endpoints (`herdr --remote` / machine endpoints): the client reads the local
  filesystem, so the panel is disabled with a notice when the active endpoint is not
  local.

## Anti-goals

- Directory reads or file reads on the render path. Listing and file loads happen on
  expand/open and are cached in client state; render is pure.
- Huge directories freezing the client: cap entries per directory (e.g. 5 000) with
  a "… N more" row.
- A one-off look: reuse sidebar row styles, palette, context menu and overlay code.

## Design notes

- Client-only (`src/client/shell/`): new `files_panel.rs` (tree model + render),
  `file_viewer.rs` (viewer model + render + selection). No server, protocol or wire
  change: everything needed (root, agent panes, focus) is already in the snapshot.
- Mention delivery: reuse the path the clipboard paste work uses
  (`ClientPaneInputEvent::Paste` to the chosen agent's pane id).
- Agent list for the submenu: `snapshot.agents` filtered to the root's workspace,
  ordered by last focus (client keeps a small MRU of focused agent pane ids).
- Persisted preferences: panel open/closed, width.

## Acceptance

- Panel opens/closes via key and click, starts closed on first run.
- Tree shows hidden files dimmed, symlinks with arrow, broken symlinks marked.
- Selecting lines 13-14 in `src/main.rs` and choosing an agent pastes
  `@src/main.rs#L13-14` into that agent's input without submitting.
- No edit path exists anywhere in the feature.
