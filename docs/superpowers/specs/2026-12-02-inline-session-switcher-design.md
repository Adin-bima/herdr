# Inline session switcher under the Spaces title

Fork-only feature for `Adin-bima/herdr`. Date: 2026-12-02.

## Intent

The user runs several herdr sessions (bukumed-23-nov, klicker-23-nov, donny-gate, …)
and today has to detach and run the session picker to move between them. They want
to switch sessions inside the same terminal, from a control placed directly under
the `spaces` title in the sidebar.

## Existing foundation (verified on fork-main 174de527)

- The client already switches its active endpoint live, without leaving the
  terminal: `ClientEndpointId { Local, Ssh(ProfileId) }` (`src/client/endpoint.rs:74`),
  `ClientShellAction::ActivateEndpoint` → `ClientLoopEvent::ActivateEndpoint`
  (`src/client/shell_runtime.rs:51`, handled in `src/client/mod.rs:1426`).
- Local sessions are servers with their own socket under
  `~/.config/herdr/sessions/<name>/herdr.sock`; `crate::session::list_sessions()` is
  what the launch session picker uses.

## Goals

1. A session row directly under the `spaces` title: `⇄ <current session> ▾`.
   Clicking it opens a dropdown in herdr's context-menu style listing local sessions
   (running first, with status), plus `New session…`.
2. Choosing a running session switches the client to it in place (same terminal,
   same window): the sidebar, panes and agents now show that session.
3. Choosing a stopped session starts its server (same code path `herdr session
   attach` uses), then switches.
4. Keybinding `keys.switch_session` (default unbound) opens the same dropdown.

## Design notes

- Add an endpoint kind for another local session, e.g.
  `ClientEndpointId::LocalSession(String)`, connecting to that session's socket; the
  existing activation flow (handshake, snapshot, surface) is reused. `Local` keeps
  meaning the session the client started in.
- `is_local()` stays true for local sessions (clipboard paths, file explorer use the
  local filesystem).
- The search field row moves one row down (header rows 3 instead of 2).

## Non-goals

- Remote (ssh) session switching beyond what machines already do.
- Moving spaces between sessions.

## Open points for the builder

- Whether the client must detach cleanly from the previous session (so it does not
  stay registered as a foreground client there): check the `ActivateEndpoint` path
  for SSH endpoints and mirror it.
