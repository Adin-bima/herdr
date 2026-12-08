# Files panel: edit a file in a terminal editor

Date: 2026-12-08. Status: approved (short design).

## Intent

The Files panel file viewer (`src/client/shell/file_viewer.rs`) is read-only on purpose. The user wants to edit files from the TUI without us building an editor. herdr already runs programs in PTY panes, so we embed an existing terminal editor instead.

## Goals

- From the file viewer, one key opens the current file in a terminal editor, inside herdr.
- Editor = `$VISUAL`, else `$EDITOR`, else `micro`, else `nano` (first one found on `PATH`).
- When the editor exits, the user is back in the file viewer on the same file, reloaded from disk, scroll position kept as far as the file still allows.
- The viewer itself stays read-only.
- **Must keep working (user requirement):** mentioning a file and a selected code block (line range) from the viewer, exactly as today, including right after returning from the editor (selection/mention use the reloaded content and line numbers). Add a test that selects lines after a reload and checks the mention fragment.

## Non-goals

- A built-in editor widget (ratatui textarea / edtui) or `nvim --embed`.
- Installing micro.
- Changes to the Adinverse Studio GUI.

## Anti-goals

- Losing edits: closing/switching away must never kill an editor with unsaved changes silently; herdr's normal pane close behaviour applies.
- Breaking the existing read-only flows (selection, mention fragment, keyboard resize).

## Approaches

- **A (chosen):** run the editor in a herdr PTY pane opened for the file. Full editor features (LSP, plugins, user config), little code.
- B: ratatui editor widget crate. Rejected: weak features, new dependency, we maintain an editor.
- C: `nvim --embed` over RPC. Rejected: complex, nvim-only, A gives nearly the same result.

## Decided

- Key: `e` in the file viewer (check it does not clash with an existing viewer/panel binding; if it does, pick the closest free key and note it). Also add it to the viewer's help/hint line if one exists.
- Placement: the editor appears where the user is looking. Preferred: a temporary pane that takes the viewer's place and returns to the viewer on exit. If that is disproportionately hard in the current layout code, fall back to opening the editor as a new pane split next to the files panel, and reload the viewer when that pane exits; note the choice.
- Editor is started with the file's absolute path as one argument (no shell string interpolation of the path); working directory = the file's folder.
- Editor binary missing everywhere: show a short notice in the viewer (`No editor found: set $EDITOR or install micro`) instead of opening anything.
- Binary files and files over `VIEWER_MAX_BYTES` that the viewer refuses to show: `e` still opens them only if they are text; binary → same notice style (`Binary file: not opened in an editor`).

## Left to the builder

- Exact wiring in the shell/layout code, naming, tests (unit tests for editor resolution order and argument building at minimum; follow `src/client/shell/tests/` patterns).
