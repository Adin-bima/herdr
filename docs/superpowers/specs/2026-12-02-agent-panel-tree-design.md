# Agent panel: tree mode (follows the space tree) + search field

Fork-only feature for `Adin-bima/herdr`. Date: 2026-12-02.
Builds on `2026-11-30-space-list-orchestrator-tree-design.md` (parent ids already
recorded, persisted and delivered to clients via `shell.snapshot.v2`
`workspace_parents`).

## Intent

The Agents panel (`src/client/shell/agent_sidebar.rs`) is a flat list across all
spaces. In waves the user cannot tell which agent belongs to which orchestrator.
The panel gets the same Tree mode the space list has.

## Goals

1. Agents panel modes **List** (today) and **Tree**, with its **own** toggle in the
   panel header (like the space list's toggle) and its own persisted preference
   (`agent_panel_mode`), independent of `space_list_mode`.
2. Tree order and nesting follow the space tree: agents of a child space sit under
   the agents of its parent space; depth/guides drawn like the space tree
   (`├ │ └`). Spaces without agents do not add rows, but their agent descendants
   still nest under the nearest ancestor that has an agent (no orphaned agent).
3. Collapse/expand a parent agent row; a collapsed row shows the highest-priority
   status of itself and its hidden descendants (same rule as
   `displayed_space_status`).
4. Rows keep today's content (space number + label, agent name, status) and stay
   clickable to focus the agent.

## Non-goals

- New server state. Everything comes from `workspace_parents`, `agents`,
  `agent_order` in the snapshot.
- Changing List mode ordering or `agent_panel_sort`.

## Anti-goals

- Tree rebuilt per frame: build once per snapshot revision / mode change and cache,
  like the space layout cache.
- Agents hidden in Tree mode with no way to reach them.

5. **Always-visible search field** on the row under the Agents header, same as the
   space list (commit 128e1d8e on feat/space-search-button): placeholder
   `search agents`, click opens it from any mode, typing filters by agent name,
   space label and space number, Enter focuses the selected agent, Esc closes. In
   Tree mode, ancestors of a match stay visible but dimmed (same rule as space
   search). Confirmed by the user 2026-12-02.

## Acceptance

- Toggle switches the Agents panel between List and Tree without changing the space
  list mode, and survives restart.
- With w12 → w21 → w24 and w12 → w22, the panel renders the agents in that nesting.
