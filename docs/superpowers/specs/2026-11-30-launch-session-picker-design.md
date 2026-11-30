# Launch session picker (TUI)

Fork-only feature for `Adin-bima/herdr`. Date: 2026-11-30.

## Intent

Running plain `herdr` attaches straight to the `default` session. The user works in
several named sessions and wants `herdr` to show the session list first and let them
choose. Today this is a zsh function (`~/.config/zsh/herdr-picker.zsh`, wired as
`herdr session list`) that draws an inline menu below the prompt. Its problems, as the
user reported them:

- Breaks when the terminal is resized.
- No mouse support.
- When moving up/down, the top of the list gets cut off, so the selected row is not
  visible. (Cause: the menu redraws by moving the cursor up N lines; when the list is
  taller than the space left below the prompt, the top scrolls off.)

## Goals

1. `herdr` with no arguments opens a full-screen TUI session picker.
2. Same actions as the zsh picker: attach, new session, stop, delete, rename, quit;
   starts on the current session when run inside one (`HERDR_SESSION`).
3. Correct on resize, mouse-clickable, selected row always visible (scrolls).

## Non-goals

- Changing `herdr --session <name>`, `herdr --remote …`, `herdr session attach <name>`:
  those keep attaching directly.
- Removing the zsh picker file (the user can drop it once the fork ships).

## Anti-goals

- Scripted/non-TTY launches blocked by an interactive picker.
- A picker that looks foreign to herdr's TUI.

## Approaches

- **Full-screen picker inside herdr, before attach (chosen).** Alternate screen +
  raw mode via the existing ratatui/crossterm stack, mouse capture on, redraw on
  `Resize`. Lives client-side; uses `crate::session::list_sessions()` and the same
  stop/delete code paths the `session` CLI uses. Fixes all three reported bugs by
  construction.
- Fix the zsh picker (alternate screen via tput, SGR mouse parsing in zsh). Rejected:
  the user asked for a TUI in herdr; mouse/resize in zsh stays fragile.
- Extend the existing remote picker (`select_remote_session` in
  `src/cli/machine.rs`). Rejected as-is: it has the same inline cursor-up redraw bug.
  The new picker should replace it for remote launches too where the session list is
  known (builder's call whether in this change or a follow-up; say which).

## Design

- Trigger: `herdr` launched with no subcommand and no `--session`, stdin and stdout
  are TTYs. Non-TTY: today's behavior (attach `default`).
- `HERDR_SESSION` exported in an outer shell (Claude's call): only preselects that
  row in the picker; it no longer attaches silently (`src/session.rs:86`). `--session`
  stays the direct path. Non-TTY keeps today's env behavior.
- Inside a herdr pane (Claude's call): plain `herdr` stays blocked as nested
  (`src/main.rs:452-473`) unless `experimental.allow_nested`. The same picker also
  opens for `herdr session list` on a TTY (replacing the user's zsh wrapper); inside
  a pane it preselects the pane's own session and offers new/stop/delete/rename, and
  Attach shows "detach from herdr first" instead of starting a nested client (unless
  nested is allowed). The "you are inside it" stop confirmation applies there.
  `herdr session list` without a TTY or with `--json` keeps printing as today.
- Opt-out: config `[session] launch_picker = false` and flag `--no-picker` restore
  direct attach to `default`.
- Screen: title, list of sessions (name, running/stopped status coloured, pane/space
  count if cheaply available), a final "+ New session" row, and a footer with key
  hints. Scrolls so the selected row is always visible; resizes cleanly.
- Keys: ↑/↓ and j/k move, Enter attach (or create on "+ New session"), `n` new,
  `s` stop, `d` delete, `r` rename, `q`/Esc quit, `/` filter by name.
- Mouse: click selects, double-click attaches, wheel scrolls; right-click opens a
  small menu with the same actions.
- Rules carried over from the zsh picker:
  - New/rename name validation: reuse `validate_name` (`src/session.rs:461-482`:
    `[A-Za-z0-9._-]`, max 64 bytes), plus "no leading `.`" in the picker only, plus
    not an existing name. No second validator.
  - `default` cannot be deleted or renamed.
  - Rename only for stopped sessions.
  - Confirm before stop when it is the session you are inside, and before delete.
    `delete_session` refuses running sessions (`src/session.rs:319-323`), so deleting
    a running one is composed in the picker as `stop_session` then delete.
- Rename: add a real `herdr session rename <old> <new>` command (stopped sessions
  only) implemented in `src/session.rs`, instead of the zsh picker's folder move;
  the picker calls the same function.
- Attach: after choosing, leave the alternate screen and continue the normal launch
  path with that session name, as if `--session <name>` had been passed (so the
  terminal title and everything downstream behave the same).
- No sessions yet: show only "+ New session" with `default` prefilled.

## Constraints

- Reuse herdr's UI language (modal/list styles, palette) per AGENTS.md.
- Keep the picker in client/CLI code; no server state.
- Tests: list/scroll model (selection stays visible for any height), name validation,
  key → action mapping, rename command on stopped/running/default sessions.

## Left to the builder

- Exact layout/colours within the theme.
- Whether the remote picker is replaced in this change (state it in the plan).
