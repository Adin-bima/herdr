# Space List Orchestrator Tree Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Record which space spawned each space, expose it through the runtime/API, and let the TUI show spaces as a searchable orchestrator tree with fully wrapped labels and copyable space/pane ids.

**Architecture:** The server stores `parent_workspace_id` on `Workspace`, persists it in the session snapshot, and exposes it on `WorkspaceInfo`. It also accepts it through new, capability-gated methods (`workspace.create_child`, `worktree.create_child`, `workspace.set_parent`), so the frozen `workspace.create` / `worktree.create` shapes stay as they are. The TUI gets parents through a newly negotiated `shell.snapshot.v2` codec. That codec is the v1 JSON plus a `workspace_parents` map. In memory the map is a `#[serde(skip)]` field, so v1 JSON and bincode stay byte-identical. Tree building, search and label wrapping happen in the client only. `compose()` computes them into a layout cache before render, so render keeps reading state without changing it.

**Tech Stack:** Rust 2021, serde/serde_json, schemars, clap (projection macros in `src/cli/projection.rs`), ratatui, cargo-nextest via `just`.

**Spec:** `docs/superpowers/specs/2026-11-30-space-list-orchestrator-tree-design.md`

## Global Constraints

- Follow AGENTS.md "Stable client endpoint contract": never edit `tests/fixtures/endpoint-*-v1.json`, `tests/fixtures/endpoint-method-shapes-v1.json`, or the frozen bincode digests in `src/protocol/wire.rs` tests. If one of those tests fails, the change is wrong.
- Use neutral server/API names: `parent_workspace_id`, `workspace_parents`, `workspace.create_child`, `worktree.create_child`, `workspace.set_parent`. Never use "tree" or "sidebar" in server or API names.
- The stored parent is always the stable public workspace id (e.g. `w1Z`). A display number given by the user is normalized to that id first.
- New JSON fields are optional: `#[serde(default, skip_serializing_if = "Option::is_none")]`, or `#[serde(default)]` on capability booleans.
- Spawning never fails because of this feature. An unknown or closed parent on create means the workspace is created with no parent and no error.
- Workspaces created from the TUI (keybinding or mouse) get no parent.
- The env parent is sent only when the caller's `HERDR_SOCKET_PATH` equals the target session's socket and the target is not remote.
- Tree building, filtering and wrapping run only when the snapshot revision, width, mode, filter or collapse set changes. They never run per frame or per pane.
- `PROTOCOL_VERSION` (`src/protocol/wire.rs:20`) is not bumped: no private bincode payload changes.
- Code conventions: no `unwrap()` in production code, `tracing` for logs, no new dependencies.
- Commits: lowercase conventional subjects, no emojis, no AI co-author lines (AGENTS.md "Commit Style"). Do not edit `docs/next/CHANGELOG.md`, the root `README.md`, or `skills/herdr/SKILL.md`.
- Per-task tests: `just test-one <filter>` (cargo nextest). Final gate: `just check`.

## Review Focus

1. **Mixed fork/upstream peers.** A fork client on an upstream server, and an upstream client on a fork server, must both connect. The orchestrator view then shows every space as a root, and a CLI create with an implicit env parent falls back to plain `workspace.create`. Tests: Task 6 `snapshot_codec_negotiation_prefers_v2_and_falls_back_to_v1`, Task 3 `implicit_parent_without_capability_uses_plain_create`.
2. **Orchestrator closed, then server restart.** Stale children must never attach to a new space that reuses the closed parent's id. Test: Task 1 `reserving_ids_skips_referenced_parent_ids`.
3. **Display numbers as ids** (`--parent 3`, `set-parent 2 1`). These must be stored as stable ids and must survive reordering. Tests: Task 2 `workspace_create_child_normalizes_display_number_parent`, Task 4 `set_parent_normalizes_display_numbers`.
4. **Drag-reorder in tree mode.** Row order there is not workspace order, so a drag must not send `workspace.move`. Test: Task 8 `tree_mode_ignores_workspace_drag_reorder`.
5. **Very deep nesting or a very narrow sidebar.** No panic, no dropped label characters. Tests: Task 8 `deep_tree_clamps_guides_without_panic`, Task 10 `wrap_in_narrow_sidebar_never_drops_characters`.

---

### Task 1: Runtime parent field, snapshot persistence, id reservation

**Files:**
- Modify: `src/workspace.rs:166-205` (struct), `:262`, `:414`, `:1203` (constructors), `:151-170` (`reserve_workspace_ids`)
- Modify: `src/persist/snapshot.rs:51-69` (`WorkspaceSnapshot`), `:287-321` (`capture_workspace`), literal sites `:171`, `:730`, `:1431`
- Modify: `src/persist/restore.rs:420-440` (`restore_workspace`), plus test literals
- Test: `src/workspace.rs` tests, `src/persist/snapshot.rs` tests, `src/persist/restore.rs` tests

**Interfaces:**
- Produces: `Workspace::parent_workspace_id: Option<String>` (pub field, stable id); `WorkspaceSnapshot::parent_workspace_id: Option<String>`; `reserve_workspace_ids(&[Workspace])`, same signature but now also reserving past every `parent_workspace_id`.

- [ ] **Step 1: Write failing tests**

```rust
// src/workspace.rs tests
#[test]
fn reserving_ids_skips_referenced_parent_ids() {
    let mut child = Workspace::test_new("child");
    child.id = "w2".into();
    child.parent_workspace_id = Some("wZ".into()); // closed parent, higher than any open id
    reserve_workspace_ids(&[child]);
    let generated = generate_workspace_id();
    assert!(public_workspace_number(&generated) > public_workspace_number("wZ"));
}

// src/persist/snapshot.rs tests
#[test]
fn capture_contract_tracks_parent_workspace_id() {
    let mut state = state_with_workspaces(&["main"]);
    state.workspaces[0].parent_workspace_id = Some("w9".into());
    let snapshot = capture_from_state(&state);
    assert_eq!(snapshot.workspaces[0].parent_workspace_id.as_deref(), Some("w9"));
}

#[test]
fn workspace_snapshot_without_parent_field_decodes_to_none() {
    let snap: WorkspaceSnapshot =
        serde_json::from_str(r#"{"identity_cwd":"/tmp","tabs":[]}"#).unwrap();
    assert_eq!(snap.parent_workspace_id, None);
    // Serializing with no parent omits the key, so older builds read the file unchanged.
    assert!(!serde_json::to_string(&snap).unwrap().contains("parent_workspace_id"));
}

// src/persist/restore.rs tests: extend the existing worktree_space restore round-trip
// (around :1451) to set parent_workspace_id = Some("w1") and assert it after restore.
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `just test-one parent_workspace_id` then `just test-one reserving_ids_skips_referenced_parent_ids`
Expected: compile errors (`no field parent_workspace_id`).

- [ ] **Step 3: Implement**

Add the field next to `worktree_space` in all three structs. Constructors set `None`, `capture_workspace` copies it, `restore_workspace` copies it. `reserve_workspace_ids` takes the max over `workspace.id` and `workspace.parent_workspace_id` (both through `public_workspace_number`).

- [ ] **Step 4: Run them and confirm they pass**

Run: `just test-one parent_workspace_id && just test-one reserving_ && just test-one persist::`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/workspace.rs src/persist/snapshot.rs src/persist/restore.rs
git commit -m "feat: persist workspace parent id"
```

---

### Task 2: Server parent-aware create methods and capability

**Files:**
- Modify: `src/api/schema/workspaces.rs` (new params), `src/api/schema/worktrees.rs` (new params), `src/api/schema.rs` (append two operations after `PluginPaneClose`), `src/api/schema/server.rs:42` (`ServerCapabilities`)
- Modify: `src/api/server.rs:70` (`default_capabilities`), ping test literal `:1397`, `src/update.rs` and `src/cli/status.rs` literals
- Modify: `src/app/api.rs:1067,1095` (dispatch), `src/app/api/workspaces.rs:39` (`handle_workspace_create`), `src/app/api/worktrees/deferred.rs:21-37,100-200,407-520`, `src/events.rs:13` (`ApiWorktreeAddRequest`)
- Modify: `src/server/headless.rs:3046`, `src/server/headless/client_views.rs:225-310` (classify the new variants exactly like their base variants)
- Test: `src/app/api/workspaces.rs` tests, `src/app/api/worktrees.rs` tests, `src/api/schema/tests.rs`, `src/api/server.rs` tests

**Interfaces:**
- Consumes: `Workspace::parent_workspace_id` (Task 1).
- Produces:
  - `pub struct WorkspaceCreateChildParams { #[serde(flatten)] pub workspace: WorkspaceCreateParams, pub parent_workspace_id: String }` (derives match `WorkspaceCreateParams`; not a `cli_params!` struct)
  - `pub struct WorktreeCreateChildParams { #[serde(flatten)] pub worktree: WorktreeCreateParams, pub parent_workspace_id: String }`
  - `Method::WorkspaceCreateChild(WorkspaceCreateChildParams) => "workspace.create_child", true, false;`
  - `Method::WorktreeCreateChild(WorktreeCreateChildParams) => "worktree.create_child", true, false;` (`client_shell = false`, so the v1 method-shape fixture is untouched)
  - `ServerCapabilities::workspace_parents: bool` (`#[serde(default)]`, `true` in `default_capabilities`)
  - `App::resolve_parent_workspace_id(&self, requested: &str) -> Option<String>`: `parse_workspace_id` → `workspaces[idx].id.clone()`; unknown gives `None`
  - `handle_workspace_create(&mut self, id: String, params: WorkspaceCreateParams, parent_workspace_id: Option<String>) -> String`
  - `ApiWorktreeAddRequest::parent_workspace_id: Option<String>`

- [ ] **Step 1: Write failing tests**

```rust
// src/app/api/workspaces.rs tests (setup as in workspace_create_uses_explicit_source_workspace, #[tokio::test])
async fn workspace_create_child_records_existing_parent() {
    // given workspaces [w1]; handle_api_request(workspace.create_child {parent_workspace_id: "w1"})
    assert_eq!(app.state.workspaces[1].parent_workspace_id.as_deref(), Some("w1"));
}
async fn workspace_create_child_with_unknown_parent_creates_root() {
    // parent_workspace_id: "wQQ" -> success response, new workspace has parent None
}
async fn workspace_create_child_normalizes_display_number_parent() {
    // parent_workspace_id: "1" -> stored as app.state.workspaces[0].id
}
// src/app/api/worktrees.rs tests (pattern of the WorktreeAddResult test near :1138)
fn worktree_create_child_records_parent_only_for_new_workspace() {
    // finished add creating a workspace -> parent set;
    // finished add reusing an already-open checkout workspace -> its parent unchanged
}
// src/api/schema/tests.rs
#[test]
fn create_child_requests_round_trip() {
    let json = r#"{"id":"r","method":"workspace.create_child","params":{"focus":false,"parent_workspace_id":"w1"}}"#;
    let req: Request = serde_json::from_str(json).unwrap();
    assert!(matches!(&req.method, Method::WorkspaceCreateChild(p) if p.parent_workspace_id == "w1"));
    assert_eq!(serde_json::to_value(&req).unwrap(), serde_json::from_str::<serde_json::Value>(json).unwrap());
}
// src/api/server.rs tests
#[test]
fn ping_advertises_workspace_parents_capability() {
    assert!(default_capabilities().unwrap().workspace_parents);
}
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `just test-one create_child && just test-one workspace_parents_capability`
Expected: compile errors (unknown variant/field).

- [ ] **Step 3: Implement**

Dispatch `WorkspaceCreateChild(p)` to `handle_workspace_create(id, p.workspace, app.resolve_parent_workspace_id(&p.parent_workspace_id))`. Set the parent right after creation, before `emit_workspace_open_events`. Route `WorktreeCreateChild` through `handle_deferred_worktree_api_request` → `start_api_worktree_create(id, params.worktree, resolved_parent)`. Carry the parent on `ApiWorktreeAddRequest` and apply it only when `created_workspace` is true. Then regenerate the schema artifact: `HERDR_UPDATE_API_SCHEMA=1 just test-one generated_protocol_schema_artifact_is_current`.

- [ ] **Step 4: Run tests and confirm they pass, frozen shapes included**

Run: `just test-one create_child && just test-one advertised_client_shell_method_shapes_stay_at_the_v1_contract && just test-one generated_protocol_schema_artifact_is_current && just test-one app::api::worktrees`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/api src/app src/events.rs src/server src/update.rs src/cli/status.rs docs/next/api/herdr-api.schema.json
git commit -m "feat: add parent-aware workspace create methods"
```

---

### Task 3: CLI parent resolution for `workspace create` / `worktree create`

**Files:**
- Create: `src/cli/workspace_parent.rs` (declare `mod workspace_parent;` in `src/cli.rs:39`)
- Modify: `src/cli/workspace.rs` (special-case `create`), `src/cli/workspace_bindings.rs` (create args + `parse_create`), `src/cli/worktree.rs:6` (`run_worktree_command`), `src/cli/worktree_bindings.rs` (`--parent`/`--no-parent` on `create` via `mut_subcommand`, `request_with_parent`)
- Test: `src/cli/workspace_parent.rs` tests, `src/cli/workspace_bindings.rs` tests, `src/cli/worktree_bindings.rs` tests

**Interfaces:**
- Consumes: `Method::WorkspaceCreateChild`, `Method::WorktreeCreateChild`, `ServerCapabilities::workspace_parents` (Task 2); `crate::integration::env::HERDR_WORKSPACE_ID_ENV_VAR`, `crate::api::SOCKET_PATH_ENV_VAR`; `target::api_client()`, `target::server_status()`, `target::is_remote()`.
- Produces:
  - `pub(crate) enum ParentFlag { Inherit, Explicit(String), Disabled }` with `fn from_matches(&ArgMatches) -> Self` and `pub(crate) fn parent_args() -> [clap::Arg; 2]`: `--parent WORKSPACE_ID` and `--no-parent`, which `conflicts_with("parent")`.
  - `pub(crate) struct CallerEnv<'a> { pub workspace_id: Option<&'a str>, pub socket_path: Option<&'a Path> }`
  - `pub(crate) fn resolve_parent(flag: &ParentFlag, caller: &CallerEnv<'_>, target_socket: &Path, target_is_remote: bool) -> ResolvedParent`
  - `pub(crate) enum ResolvedParent { None, Implicit(String), Explicit(String) }`
  - `pub(crate) fn with_parent(method: Method, parent: &ResolvedParent, server_supports: bool) -> Result<Method, String>`: wraps `WorkspaceCreate` or `WorktreeCreate` into the `*Child` variant; implicit without capability returns the method unchanged; explicit without capability returns `Err("server does not support --parent; update the herdr server")`.
  - `workspace_bindings::parse_create(args: &[String]) -> Result<(Request, ParentFlag), ParseError>`; `worktree::bindings::request_with_parent(args: &[String]) -> Result<(Request, ParentFlag), ParseError>`

- [ ] **Step 1: Write failing tests**

```rust
// src/cli/workspace_parent.rs tests
fn caller<'a>(ws: Option<&'a str>, sock: Option<&'a Path>) -> CallerEnv<'a> { CallerEnv { workspace_id: ws, socket_path: sock } }
#[test] fn resolve_parent_inherits_env_workspace_in_same_session() {
    let s = Path::new("/run/a.sock");
    assert_eq!(resolve_parent(&ParentFlag::Inherit, &caller(Some("w1Z"), Some(s)), s, false), ResolvedParent::Implicit("w1Z".into()));
}
#[test] fn resolve_parent_skips_env_for_other_session_socket() { /* target /run/b.sock -> ResolvedParent::None */ }
#[test] fn resolve_parent_skips_env_for_remote_target() { /* target_is_remote = true -> None */ }
#[test] fn explicit_parent_wins_over_env() { /* Explicit("w3") + env w1Z -> Explicit("w3"), even cross-session */ }
#[test] fn no_parent_disables_env() { /* Disabled -> None */ }
#[test] fn missing_env_yields_none() { /* Inherit + workspace_id None -> None */ }
#[test] fn implicit_parent_without_capability_uses_plain_create() {
    let m = with_parent(Method::WorkspaceCreate(Default::default()), &ResolvedParent::Implicit("w1".into()), false).unwrap();
    assert!(matches!(m, Method::WorkspaceCreate(_)));
}
#[test] fn explicit_parent_without_capability_errors() { /* Err(..) contains "--parent" */ }
#[test] fn parent_with_capability_uses_child_methods() { /* WorkspaceCreate->WorkspaceCreateChild, WorktreeCreate->WorktreeCreateChild with parent id */ }

// src/cli/workspace_bindings.rs tests
#[test] fn create_parses_parent_flags() {
    let (req, flag) = parse_create(&args(&["--parent", "w3", "--label", "x"])).unwrap();
    assert_eq!(flag, ParentFlag::Explicit("w3".into()));
    assert_eq!(serde_json::to_value(req).unwrap()["method"], "workspace.create");
    assert_eq!(parse_create(&args(&["--no-parent"])).unwrap().1, ParentFlag::Disabled);
    assert!(matches!(parse_create(&args(&["--parent","w1","--no-parent"])), Err(ParseError::Clap(_))));
}
// src/cli/worktree_bindings.rs tests: same three assertions for `create`; `open` rejects --parent.
```

The existing `workspace_projection_*` tests must stay green unchanged. They prove the plain `workspace.create` JSON did not change.

- [ ] **Step 2: Run them and confirm they fail**

Run: `just test-one cli::workspace_parent && just test-one create_parses_parent_flags`
Expected: compile errors.

- [ ] **Step 3: Implement**

In `run_workspace_command`, route `create` through `parse_create` → `resolve_parent` (caller from `std::env`, target from `target::api_client()?.socket_path()`, `target::is_remote()`) → if not `None`, read `target::server_status(&client)` capabilities → `with_parent` → `send_request`. `run_worktree_command` does the same with `request_with_parent`. `ResolvedParent::None` must not trigger the extra status probe.

- [ ] **Step 4: Run tests and confirm they pass**

Run: `just test-one cli::workspace && just test-one cli::worktree && just test-one workspace_parent`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/cli.rs src/cli/workspace_parent.rs src/cli/workspace.rs src/cli/workspace_bindings.rs src/cli/worktree.rs src/cli/worktree_bindings.rs
git commit -m "feat: send caller workspace as parent on create"
```

---

### Task 4: `workspace.set_parent` and `herdr workspace set-parent` with cycle rejection

**Files:**
- Modify: `src/api/schema/workspaces.rs` (params), `src/api/schema.rs` (append operation), `src/app/api.rs` (dispatch), `src/app/api/workspaces.rs` (handler)
- Modify: `src/cli/workspace_bindings.rs` (`LEAVES: [Leaf; 8]`, hand-written arguments/method for `set-parent`)
- Test: `src/app/api/workspaces.rs` tests, `src/cli/workspace_bindings.rs` tests

**Interfaces:**
- Consumes: `App::resolve_parent_workspace_id` (Task 2).
- Produces:
  - `pub struct WorkspaceSetParentParams { pub workspace_id: String, #[serde(default, skip_serializing_if = "Option::is_none")] pub parent_workspace_id: Option<String> }` (`None` clears the parent)
  - `Method::WorkspaceSetParent(WorkspaceSetParentParams) => "workspace.set_parent", true, false;`
  - `App::handle_workspace_set_parent(&mut self, id: String, params: WorkspaceSetParentParams) -> String`: success is `ResponseResult::WorkspaceInfo`, plus `EventData::WorkspaceUpdated` and `schedule_session_save()`.
  - `fn would_create_cycle(&self, child_idx: usize, parent_id: &str) -> bool`: walks stored parents from `parent_id` and returns true when it reaches the child's id; a visited set guards against stale loops.
  - Errors: unknown child or parent → `workspace_not_found`; cycle → code `parent_cycle`, message `"workspace {child} cannot be its own ancestor"`.
  - CLI grammar: `herdr workspace set-parent <WORKSPACE_ID> (<PARENT_ID> | --none)`

- [ ] **Step 1: Write failing tests**

```rust
// src/app/api/workspaces.rs tests (App::new + Workspace::test_new like api_workspace_move_reorders_workspaces)
#[test] fn set_parent_sets_and_clears_and_emits_workspace_updated() {
    // w2 -> parent w1: state field Some(w1), response workspace ok, EventData::WorkspaceUpdated emitted
    // then parent None: field None
}
#[test] fn set_parent_rejects_self_and_descendant_cycles() {
    // w1 parent of w2; set_parent(w1, w2) -> error code "parent_cycle"; set_parent(w1, w1) -> "parent_cycle"; state unchanged
}
#[test] fn set_parent_unknown_parent_is_workspace_not_found() {}
#[test] fn set_parent_normalizes_display_numbers() {
    // set_parent("2", Some("1")) stores workspaces[0].id on workspaces[1]
}
// src/cli/workspace_bindings.rs tests
#[test] fn set_parent_projection() {
    assert_eq!(serde_json::to_value(request("set-parent", &["w2", "w1"]).unwrap()).unwrap(),
        serde_json::json!({"id":"cli:workspace:set-parent","method":"workspace.set_parent","params":{"workspace_id":"w2","parent_workspace_id":"w1"}}));
    assert_eq!(serde_json::to_value(request("set-parent", &["w2", "--none"]).unwrap()).unwrap()["params"],
        serde_json::json!({"workspace_id":"w2"}));
    assert!(matches!(request("set-parent", &["w2"]), Err(ParseError::Usage(m)) if m == "set-parent needs PARENT_ID or --none"));
    assert!(matches!(request("set-parent", &["w2", "w1", "--none"]), Err(ParseError::Clap(_))));
}
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `just test-one set_parent`
Expected: compile errors.

- [ ] **Step 3: Implement the handler, dispatch and CLI leaf; regenerate the schema artifact**

Run: `HERDR_UPDATE_API_SCHEMA=1 just test-one generated_protocol_schema_artifact_is_current`

- [ ] **Step 4: Run tests and confirm they pass**

Run: `just test-one set_parent && just test-one generated_protocol_schema_artifact_is_current && just test-one advertised_client_shell_method`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/api src/app src/cli/workspace_bindings.rs docs/next/api/herdr-api.schema.json
git commit -m "feat: add workspace set-parent with cycle check"
```

---

### Task 5: JSON API `parent_workspace_id` field and docs

**Files:**
- Modify: `src/api/schema/workspaces.rs:83` (`WorkspaceInfo`), `src/app/creation.rs:388` (`workspace_info`), literal at `src/client/endpoint/activation_tests.rs:140`
- Modify: `docs/next/api/herdr-api.schema.json` (regenerated), `docs/next/website/src/content/docs/socket-api.mdx`, `docs/next/website/src/content/docs/cli-reference.mdx` (create `--parent`/`--no-parent`, `set-parent`, `workspace.create_child`, `worktree.create_child`, `workspace.set_parent`, the `workspace_parents` capability)
- Test: `src/app/api/workspaces.rs` tests

**Interfaces:**
- Consumes: `Workspace::parent_workspace_id` (Task 1).
- Produces: `WorkspaceInfo::parent_workspace_id: Option<String>` (optional, omitted when `None`). It flows automatically into `workspace.list`/`get`, `session.snapshot`, and `workspace.created`/`updated`/`moved`/`reordered` and worktree events.

- [ ] **Step 1: Write failing test**

```rust
#[test] fn workspace_info_exposes_parent_workspace_id() {
    // workspaces [w1, w2], w2.parent = Some(w1)
    let list = app.handle_workspace_list("r".into()); // parse SuccessResponse
    assert_eq!(workspaces[1].parent_workspace_id.as_deref(), Some(w1_id.as_str()));
    let raw: serde_json::Value = serde_json::from_str(&list).unwrap();
    assert!(raw["result"]["workspaces"][0].get("parent_workspace_id").is_none());
}
```

- [ ] **Step 2: Run it and confirm it fails**

Run: `just test-one workspace_info_exposes_parent_workspace_id`
Expected: compile error.

- [ ] **Step 3: Implement**

Add the field, fill it in `workspace_info`, regenerate the schema (`HERDR_UPDATE_API_SCHEMA=1 just test-one generated_protocol_schema_artifact_is_current`), and write the docs.

- [ ] **Step 4: Run tests and confirm they pass**

Run: `just test-one workspace_info_exposes_parent && just test-one generated_protocol_schema_artifact_is_current && just docs-contract-test`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/api/schema/workspaces.rs src/app/creation.rs src/client/endpoint/activation_tests.rs docs/next
git commit -m "feat: expose parent_workspace_id in workspace api"
```

---

### Task 6: `shell.snapshot.v2` codec with v1 fallback

**Files:**
- Modify: `src/protocol/endpoint.rs` (codec constant, negotiation, v2 message/decoder, welcome builder)
- Modify: `src/protocol/wire.rs:916` (`ClientShellSnapshot` skip field); `ClientShellSnapshot { .. }` literals (15 sites, `grep -rn "ClientShellSnapshot {" src`)
- Create: `tests/fixtures/endpoint-snapshot-v2.json` (a copy of `endpoint-snapshot-v1.json` plus `"workspace_parents": {"w2": "w1"}`)
- Modify: `src/server/client_transport.rs:917-970,1015-1050` (negotiate, welcome, event), `src/server/clients.rs:179` (`shell_snapshot_codec`), `src/server/headless.rs:1993`, `src/server/headless/render.rs:687`, `src/server/client_shell.rs:17-100` (fill parents)
- Modify: `src/client/handshake.rs:210,268` (offer v2+v1, accept either), `src/client/endpoint/control.rs:56-64` (decode v2) and its test at `:168`
- Test: `src/protocol/endpoint.rs` tests, `src/client/endpoint/control.rs` tests, `src/server/client_transport.rs` tests, `src/server/headless/tests/mod.rs`

**Interfaces:**
- Consumes: `Workspace::parent_workspace_id` (Task 1).
- Produces:
  - `ClientShellSnapshot::workspace_parents: BTreeMap<String, String>` (child id → parent id), `#[serde(skip)]`. It never appears in v1 JSON or bincode.
  - `pub const SNAPSHOT_CODEC_V2: &str = "shell.snapshot.v2";`
  - `pub enum SnapshotCodec { V1, V2 }` (`Default = V1`) with `pub fn negotiate(offered: &[String]) -> Self` and `pub fn name(self) -> &'static str`
  - `pub fn snapshot_message_for(snapshot: &ClientShellSnapshot, codec: SnapshotCodec) -> serde_json::Result<ServerMessage>`. V2 serializes `{flatten base, workspace_parents}` via a private borrowed `#[derive(Serialize)]` wrapper. `snapshot_message` stays the V1 encoder.
  - `pub fn decode_snapshot_v2(data: &str) -> serde_json::Result<ClientShellSnapshot>` (private `#[derive(Deserialize)]` wrapper with `#[serde(flatten)] base` plus `#[serde(default)] workspace_parents`)
  - `EndpointServerWelcome::compatible_with(methods: Vec<String>, snapshot_codec: SnapshotCodec) -> Self`; `compatible(methods)` delegates with `V1`.
  - `ServerEvent::ClientShellConnected { .., snapshot_codec: SnapshotCodec }`; `ClientConnection::shell_snapshot_codec: SnapshotCodec`

- [ ] **Step 1: Write failing tests**

```rust
// src/protocol/endpoint.rs tests
#[test] fn snapshot_codec_negotiation_prefers_v2_and_falls_back_to_v1() {
    assert_eq!(SnapshotCodec::negotiate(&[SNAPSHOT_CODEC_V2.into(), SNAPSHOT_CODEC_V1.into()]), SnapshotCodec::V2);
    assert_eq!(SnapshotCodec::negotiate(&[SNAPSHOT_CODEC_V1.into()]), SnapshotCodec::V1);
    let mut h = hello(); h.snapshot_codecs = vec![SNAPSHOT_CODEC_V2.into(), SNAPSHOT_CODEC_V1.into()];
    assert!(h.supports_required_codecs()); // v1 stays the required floor
}
#[test] fn v2_snapshot_round_trips_workspace_parents() {
    let mut s = snapshot(); s.workspace_parents.insert("w2".into(), "w1".into());
    let ServerMessage::EndpointControl { kind, data } = snapshot_message_for(&s, SnapshotCodec::V2).unwrap() else { panic!() };
    assert_eq!(kind, SNAPSHOT_CODEC_V2);
    assert_eq!(decode_snapshot_v2(&data).unwrap(), s);
}
#[test] fn v1_snapshot_message_omits_workspace_parents() {
    let mut s = snapshot(); s.workspace_parents.insert("w2".into(), "w1".into());
    let ServerMessage::EndpointControl { kind, data } = snapshot_message(&s).unwrap() else { panic!() };
    assert_eq!(kind, SNAPSHOT_CODEC_V1);
    assert!(!data.contains("workspace_parents"));
}
#[test] fn frozen_generation_two_snapshot_decodes() {
    let s = decode_snapshot_v2(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/endpoint-snapshot-v2.json"))).unwrap();
    assert_eq!(s.workspace_parents.get("w2").map(String::as_str), Some("w1"));
}
// src/client/endpoint/control.rs tests
#[test] fn v2_snapshot_control_decodes_parents() { /* decode_endpoint_control(SNAPSHOT_CODEC_V2, data) -> Snapshot with parents */ }
// Change unknown_snapshot_codecs_are_rejected to use "shell.snapshot.v3". It is a client-behaviour
// test, not a frozen compatibility fixture.
// src/server/client_transport.rs tests (next to the hello at :1625)
#[test] fn endpoint_welcome_selects_v2_only_when_offered() { /* v1-only hello -> welcome.snapshot_codec == V1; v2+v1 -> V2 */ }
// src/server/headless/tests/mod.rs
#[test] fn shell_snapshot_carries_workspace_parents() { /* client_shell_snapshot(..) with parent set -> map contains it */ }
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `just test-one snapshot_codec && just test-one v2_snapshot`
Expected: compile errors.

- [ ] **Step 3: Implement per the Interfaces block**

The server stores the negotiated codec per connection and uses it at both send sites. `snapshot_with_completions` fills the map from `app.state.workspaces` (raw stored values). The client accepts `welcome.snapshot_codec` of V1 or V2.

- [ ] **Step 4: Run tests and confirm frozen v1 contracts still pass**

Run: `just test-one protocol:: && just test-one client::endpoint && just test-one client_transport && just test-one frozen_generation_one`
Expected: PASS. The wire digest tests and `endpoint-snapshot-v1.json` decode are unchanged.

- [ ] **Step 5: Commit**

```bash
git add src/protocol src/server src/client/handshake.rs src/client/endpoint tests/fixtures/endpoint-snapshot-v2.json
git commit -m "feat: negotiate shell snapshot v2 with workspace parents"
```

---

### Task 7: TUI space-list mode, preference, header toggle, keybinding, global menu

**Files:**
- Create: `src/client/shell/space_list.rs` (declare `mod space_list;` in `src/client/shell.rs`)
- Modify: `src/client/shell/preferences.rs:18` (field), `src/client/shell/config.rs:57-97` (persist), `src/client/shell/state.rs:860-1060` (state field + load), `src/client/shell/state.rs:84` (`ShellHitMap::space_mode_toggle`)
- Modify: `src/client/shell/sidebar.rs:220-228` (header indicator), `src/client/shell/endpoint_sidebar.rs` (same header in `render_expanded`), `src/client/shell/mouse.rs:2044-2100` (click), `src/client/shell/actions.rs:3-20` (action), `src/client/shell/global_menu.rs:22-53`
- Modify: `src/input/keybindings.rs:20-73,149`, `src/config/keybinds.rs:383-736`, `src/config/model.rs:412-1160` (copy the `clear_pane` pattern: unbound default), `src/input/keybind_help.rs`, `src/main.rs:177` (commented default), `docs/next/website/src/data/config-reference.json`
- Test: `src/client/shell/preferences.rs` tests, `src/client/shell/tests/chrome_context.rs`, `src/config` tests

**Interfaces:**
- Produces:
  - `#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "snake_case")] pub(super) enum SpaceListMode { #[default] List, Tree }` with `fn toggled(self) -> Self` and `fn label(self) -> &'static str` (`"list"` | `"tree"`)
  - `ClientChromePreferences::space_list_mode: Option<SpaceListMode>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`)
  - `ClientShellState::space_list_mode: SpaceListMode`; `fn toggle_space_list_mode(&mut self, outcome: &mut ClientShellInput)`: flips the mode, sets `reveal_focused_workspace`, persists, repaints
  - `KeybindAction::ToggleSpaceTree`, `KeybindAction::SearchSpaces` (the second is used in Task 9); config keys `keys.toggle_space_tree`, `keys.search_spaces`, both unbound by default
  - Header: `" spaces"` on the left; right-aligned `"▾ list"` / `"▾ tree"` with its rect in `hits.space_mode_toggle`, using the accent caret style of `render_parent_group_toggle`
  - Global menu item `("space tree", ClientGlobalMenuAction::Binding(KeybindAction::ToggleSpaceTree))`, inserted before `"detach"`

- [ ] **Step 1: Write failing tests**

```rust
// preferences.rs tests
#[test] fn space_list_mode_round_trips_and_defaults_to_list() {
    let p: ClientChromePreferences = serde_json::from_str("{}").unwrap();
    assert_eq!(p.space_list_mode, None);
    let p: ClientChromePreferences = serde_json::from_str(r#"{"space_list_mode":"tree"}"#).unwrap();
    assert_eq!(p.space_list_mode, Some(SpaceListMode::Tree));
}
// tests/chrome_context.rs
#[test] fn header_mode_indicator_click_toggles_and_persists_mode() {
    // render; assert header row text contains "▾ list"; click hits.space_mode_toggle;
    // state.space_list_mode == Tree; re-render shows "▾ tree"; preferences file has "space_list_mode":"tree"
}
#[test] fn toggle_space_tree_action_flips_mode() {}
#[test] fn global_menu_lists_space_tree_toggle() {}
// src/config tests
#[test] fn toggle_space_tree_and_search_spaces_are_unbound_by_default() {}
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `just test-one space_list_mode && just test-one header_mode_indicator`
Expected: compile errors.

- [ ] **Step 3: Implement per the Interfaces block**

- [ ] **Step 4: Run tests and confirm they pass**

Run: `just test-one client::shell && just test-one config:: && just maintenance-test`
Expected: PASS. `scripts.test_config_reference_check` sees the two new keys.

- [ ] **Step 5: Commit**

```bash
git add src/client/shell src/input src/config src/main.rs docs/next/website/src/data/config-reference.json
git commit -m "feat: add space list mode toggle"
```

---

### Task 8: Orchestrator tree entries (orphans, nesting, collapse, aggregate status)

**Files:**
- Modify: `src/client/shell/space_list.rs` (tree builder, view dispatch)
- Modify: `src/client/shell/state.rs:990` (`WorkspaceEntry`), `src/client/shell/sidebar.rs:458-555` (`workspace_entries` sets the new fields), `:603-661` (toggle/status), `:692-730` (prefix)
- Modify: every `render::workspace_entries(` caller to use `space_entries`: `src/client/shell/state.rs:1188-1201`, `src/client/shell/workspace_navigation.rs:99-140`, `src/client/shell/endpoint_sidebar.rs:286`, `src/client/shell/mobile.rs` (`mobile_items`)
- Modify: `src/client/shell/mouse.rs` (no workspace drag in Tree mode)
- Test: `src/client/shell/space_list.rs` tests, `src/client/shell/tests/chrome_context.rs`, `src/client/shell/tests/workspace_navigation.rs`

**Interfaces:**
- Consumes: `ClientShellSnapshot::workspace_parents` (Task 6), `SpaceListMode` (Task 7), `crate::workspace::public_workspace_number`, `status_priority` (`src/client/shell.rs:203`).
- Produces:
  - `WorkspaceEntry` (still `Copy`) gains `depth: u8`, `guides: u32` (bit `k` set: the ancestor at depth `k+1` has later siblings, so draw `│`), `worktree_child: bool`, `tree_toggle: Option<bool>` (`Some(collapsed)` when the entry has children in Tree mode), `dimmed: bool`; plus `fn flat(index: usize) -> Self`. List-mode worktree children have `indented = true, depth = 1, worktree_child = true`.
  - `pub(super) struct SpaceListView<'a> { pub mode: SpaceListMode, pub collapsed_groups: &'a HashSet<String>, pub filter: Option<&'a str> }`. `filter` is already lowercased; Task 9 fills it, until then `None`.
  - `pub(super) fn space_entries(snapshot: &ClientShellSnapshot, view: &SpaceListView<'_>) -> Vec<WorkspaceEntry>`
  - `pub(super) fn tree_collapse_key(workspace_id: &str) -> String` → `format!("tree:{workspace_id}")`. It shares `collapsed_groups`, so collapse persistence comes for free.
  - `pub(super) fn displayed_space_status(snapshot, entry: &WorkspaceEntry, view: &SpaceListView<'_>) -> AgentStatus`: in Tree mode a collapsed parent gets the max-priority status over itself and all descendants; otherwise it delegates to `displayed_workspace_status`.
  - `pub(super) fn tree_prefix(entry: &WorkspaceEntry, row_index: usize) -> String` (replaces the inline prefix in `render_workspace_rows`)
  - `workspace_rows(workspace, status, entry: &WorkspaceEntry, config)`: substitutes the branch label and suppresses git details only when `entry.worktree_child`

Tree algorithm (the tests pin it):
- Parent of `i` = `workspace_parents[id]` if that id is present in the snapshot and is not `id`; otherwise `i` is a root (orphan rule).
- Roots appear in snapshot order. Children are sorted by `public_workspace_number(id)`, which is creation order, with unknowns last and stable.
- DFS. A visited set breaks stale cycles: a node already on the path becomes a root. Depth clamps at 31; deeper nodes render at 31.
- A collapsed parent (`collapsed_groups` contains `tree_collapse_key(id)`) hides its descendants. In Tree mode worktree grouping is ignored.

- [ ] **Step 1: Write failing tests**

```rust
// space_list.rs tests (snapshot helper builds workspaces w1..wN + parents map)
#[test] fn tree_lists_orphans_and_parentless_as_roots_in_snapshot_order() {
    // order [w3, w1, w2]; w2 -> w9 (missing): roots == [w3, w1, w2], all depth 0
}
#[test] fn tree_nests_children_recursively_in_creation_order() {
    // w1 root; w5 -> w1, w2 -> w1, w3 -> w2; snapshot order [w5, w1, w3, w2]
    // ids in order: [w1, w2, w3, w5]; depths [0,1,2,1]; w3.guides bit0 set (w2 has later sibling w5); w5.last_child
}
#[test] fn tree_collapse_hides_descendants_and_aggregates_status() {
    // collapse tree:w1 -> entries [w1]; w3 Blocked -> displayed_space_status(w1) == Blocked
}
#[test] fn tree_tolerates_parent_cycles_and_self_parent() { /* w1->w2, w2->w1, w3->w3: every workspace appears exactly once */ }
#[test] fn deep_tree_clamps_guides_without_panic() { /* chain of 40: last depth == 31 */ }
#[test] fn list_mode_matches_legacy_workspace_entries() { /* same index/indented/last_child as workspace_entries for a worktree group */ }
#[test] fn tree_prefix_reproduces_legacy_worktree_connectors() {
    // depth 1: row0 "   ├─ " / last "   └─ "; row1 "   │    " / last "        "
}
#[test] fn tree_prefix_draws_nested_guides() {
    // depth 2, guides bit0 set, last_child: row0 "   │  └─ ", row1 "   │       "
}
// tests/chrome_context.rs
#[test] fn orchestrator_mode_renders_tree_and_toggle_collapses_parent() {}
#[test] fn tree_mode_ignores_workspace_drag_reorder() { /* drag w2 onto w1 in Tree mode -> no workspace.move request */ }
// tests/workspace_navigation.rs
#[test] fn number_keys_target_workspace_not_row_in_tree_mode() { /* SwitchWorkspace(2) focuses snapshot.workspaces[1] */ }
#[test] fn navigate_moves_in_tree_order() {}
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `just test-one space_list && just test-one tree_mode`
Expected: compile errors or failing assertions.

- [ ] **Step 3: Implement**

Write the builder and dispatch, migrate callers to `space_entries`, render the tree toggle (key `tree_collapse_key`) through `render_parent_group_toggle`, and gate workspace drag on `SpaceListMode::List`.

- [ ] **Step 4: Run tests and confirm they pass**

Run: `just test-one client::shell`
Expected: PASS. Existing list-mode render tests are unchanged.

- [ ] **Step 5: Commit**

```bash
git add src/client/shell
git commit -m "feat: render spaces as orchestrator tree"
```

---

### Task 9: Space search

**Files:**
- Create: `src/client/shell/space_search.rs` (declare in `src/client/shell.rs`)
- Modify: `src/client/shell/state.rs` (field, `ShellHitMap::space_search`), `src/client/shell/input.rs:744-800` (`route_navigate_key`), `src/client/shell/actions.rs` (`SearchSpaces`), `src/client/shell/workspace_navigation.rs:99-165` (skip dimmed, filtered targets), `src/client/shell/sidebar.rs` + `endpoint_sidebar.rs` (header affordance, search row at header row 2, `"no match"` line), `src/client/shell/mouse.rs` (affordance click), `src/client/shell/composition.rs` (pass filter)
- Test: `src/client/shell/space_list.rs` tests, `src/client/shell/tests/workspace_navigation.rs`, `src/client/shell/tests/endpoints.rs`

**Interfaces:**
- Consumes: `space_entries`, `SpaceListView.filter`, `WorkspaceEntry::dimmed` (Task 8); `TextEditor` (`src/client/shell/text_editor.rs:6`); `KeybindAction::SearchSpaces` (Task 7).
- Produces:
  - `pub(super) struct SpaceSearch { pub query: TextEditor }`; `ClientShellState::space_search: Option<SpaceSearch>`
  - `fn space_filter(&self) -> Option<String>`: lowercased query, `None` when search is closed or the query is empty
  - `pub(super) fn space_matches(workspace: &ClientShellWorkspace, query_lower: &str) -> bool`: case-insensitive substring on `label` or `workspace_id`
  - `fn open_space_search(&mut self, outcome)`: enters `ClientShellMode::Navigate` if needed and opens empty search
  - `fn route_space_search_key(&mut self, key, outcome) -> bool`: returns true when consumed. Esc clears and closes (navigate mode stays). Enter calls `accept_navigate_workspace` and closes. Up/Down call `move_navigate_workspace(∓1)`. Text and Backspace edit the query and re-highlight the first match.
  - Filter semantics in `space_entries`: List mode drops non-matching rows. Tree mode keeps matches plus their ancestors (`dimmed = !matches`) and forces collapsed parents open.
  - `/` in navigate mode with no search open → `open_space_search`. Header affordance `"/"` at `hits.space_search`.

- [ ] **Step 1: Write failing tests**

```rust
// space_list.rs tests
#[test] fn filter_list_mode_hides_non_matching_rows_by_label_or_id() { /* query "W2" matches id w2; "ORCH" matches label "orch-wave" */ }
#[test] fn filter_tree_mode_keeps_dimmed_ancestors_and_forces_collapsed_open() {}
// tests/workspace_navigation.rs
#[test] fn slash_in_navigate_opens_space_search_and_typing_filters() {}
#[test] fn arrows_move_through_matches_only() { /* dimmed ancestors are skipped */ }
#[test] fn enter_focuses_highlighted_match_and_closes_search() { /* emits workspace.focus for match */ }
#[test] fn esc_clears_filter_and_closes_search() { /* mode stays Navigate; second Esc cancels navigate */ }
#[test] fn empty_result_renders_no_match_line() { /* sidebar body shows "no match" */ }
#[test] fn search_spaces_action_enters_navigate_with_search() {}
// tests/endpoints.rs
#[test] fn search_filters_every_visible_endpoint_section() {}
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `just test-one filter_ && just test-one space_search`
Expected: FAIL / compile errors.

- [ ] **Step 3: Implement per the Interfaces block**

- [ ] **Step 4: Run tests and confirm they pass**

Run: `just test-one client::shell`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/client/shell
git commit -m "feat: search the space list"
```

---

### Task 10: Wrapped labels with cached layout and hit-testing

**Files:**
- Create: `src/client/shell/space_layout.rs` (declare in `src/client/shell.rs`)
- Modify: `src/client/shell/composition.rs:40-100` and the main compose path (`refresh_space_layout` before building `ShellRenderState`), `src/client/shell/render.rs:232` (`ShellRenderState::space_layout`), `src/client/shell/sidebar.rs:229-345,692-770` (consume cached rows; render continuation rows), `src/client/shell/endpoint_sidebar.rs:286-480`, `src/client/shell/mobile.rs:845` (switcher label lines), `src/client/shell/state.rs` (cache field)
- Test: `src/client/shell/space_layout.rs` tests, `src/client/shell/tests/chrome_context.rs`, `src/client/shell/tests/mobile.rs`

**Interfaces:**
- Consumes: `space_entries`, `SpaceListView`, `displayed_space_status`, `tree_prefix` (Tasks 8–9); `crate::ui::sidebar_space_rows`, `crate::ui::ResolvedToken`, `crate::ui::display_width`.
- Produces:
  - `pub(super) struct SpaceRow { pub tokens: Vec<ResolvedToken>, pub indent: u16 }`. `indent` is the extra columns after the row's prefix; non-zero only on label continuation rows, so they line up under the label column.
  - `pub(super) fn wrap_label(label: &str, first_width: usize, rest_width: usize) -> Vec<String>`: breaks at the last whitespace that fits, otherwise hard-breaks by char display width. Each chunk is at least 1 char. Concatenating the chunks with the dropped break spaces gives back the label.
  - `pub(super) fn wrap_space_rows(rows: Vec<Vec<ResolvedToken>>, row_width: usize, continuation_prefix_width: usize, icon_width: usize) -> Vec<SpaceRow>`: only the row holding `ResolvedTokenKind::Workspace` wraps. Its other tokens keep their first-line placement; the label chunks after the first go into new rows inserted right after it.
  - `pub(super) struct SpaceSection { pub key: SpaceLayoutKey, pub entries: Vec<WorkspaceEntry>, pub rows: Vec<Vec<SpaceRow>>, pub statuses: Vec<AgentStatus> }`
  - `#[derive(PartialEq, Eq, Clone)] pub(super) struct SpaceLayoutKey { pub boot_id: String, pub revision: u64, pub generation: Option<u64>, pub content_width: u16, pub mode: SpaceListMode, pub filter: Option<String>, pub collapsed_digest: u64, pub indicators: crate::config::StatusIndicatorStyle }`
  - `#[derive(Default)] pub(super) struct SpaceLayoutCache { sections: HashMap<ClientEndpointId, SpaceSection>, mobile_labels: HashMap<(ClientEndpointId, String, u16), Vec<String>>, #[cfg(test)] pub computations: u64 }` with `fn section(&self, endpoint: &ClientEndpointId) -> Option<&SpaceSection>`
  - `ClientShellState::refresh_space_layout(&mut self, sidebar: Rect)`: rebuilds a section only when its key changed. If the computed heights need a scrollbar, it recomputes once at `content_width - 1`.
  - Render reads `state.space_layout.section(..)`. Row heights, scroll metrics and `WorkspaceHit` rects come from `rows[i].len()`, so clicks on continuation rows hit the workspace. A missing section falls back to on-the-fly computation, for tests only.
  - The mobile header (`mobile.rs:123`) keeps `truncate_end`: it is one fixed row. The mobile switcher item wraps through `mobile_labels`.

- [ ] **Step 1: Write failing tests**

```rust
// space_layout.rs tests
#[test] fn wrap_label_breaks_at_whitespace_then_hard_breaks() {
    assert_eq!(wrap_label("wave reviewer MED-6620", 10, 10), vec!["wave", "reviewer", "MED-6620"]);
    assert_eq!(wrap_label("abcdefghijkl", 5, 5), vec!["abcde", "fghij", "kl"]);
}
#[test] fn wrap_label_respects_wide_chars() { /* "日本語ラベル" width 12 at 5 -> chunks each width <= 5 */ }
#[test] fn wrap_keeps_status_tokens_on_first_line() { /* StateIcon stays in row 0, Workspace chunk 0 in row 0 */ }
#[test] fn wrap_continuation_rows_indent_to_label_column() { /* continuation SpaceRow.indent == icon_width + 1 */ }
#[test] fn wrap_in_narrow_sidebar_never_drops_characters() { /* width 3, label 40 chars: joined chunks == label */ }
#[test] fn layout_cache_reuses_until_revision_width_mode_or_filter_changes() {
    // refresh twice same inputs -> computations == 1; bump revision -> 2; width change -> 3
}
// tests/chrome_context.rs
#[test] fn long_label_wraps_without_ellipsis_and_continuation_row_click_selects_workspace() {
    // no '…' in the sidebar buffer; clicking the second label row focuses that workspace
}
#[test] fn reveal_focused_workspace_accounts_for_wrapped_heights() {}
// tests/mobile.rs
#[test] fn mobile_switcher_wraps_long_workspace_label() {}
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `just test-one space_layout && just test-one long_label_wraps`
Expected: compile errors.

- [ ] **Step 3: Implement per the Interfaces block**

- [ ] **Step 4: Run tests and confirm they pass, then confirm the render cost is flat**

Run: `just test-one client::shell && just ui-hot-path-architecture-test`
Expected: PASS. `layout_cache_reuses_*` proves there is no per-frame recomputation (AGENTS.md "Multiplicative performance paths").

- [ ] **Step 5: Commit**

```bash
git add src/client/shell
git commit -m "feat: wrap long space labels with cached layout"
```

---

### Task 11: Copy space id / pane id

**Files:**
- Modify: `src/client/shell/state.rs:249,513-529` (`ClientShellAction`, `ClientContextMenuAction`), `src/client/shell/context_menu.rs:3-83,185-200` (items + activation), `src/client/shell_runtime.rs:36-42` (labeled write), `src/client/shell/state.rs:1823` (`show_copy_feedback`)
- Test: `src/client/shell/tests/chrome_context.rs`, `src/client/shell/tests/copy.rs`

**Interfaces:**
- Produces:
  - `ClientContextMenuAction::CopySpaceId`, `ClientContextMenuAction::CopyPaneId`
  - Items: every `Workspace` menu variant appends `("Copy space id", CopySpaceId)`. The `Pane` menu inserts `("Copy pane id", CopyPaneId)` before `"Close pane"`.
  - `ClientShellAction::ClipboardWriteWithNotice { bytes: Vec<u8>, notice: String }`. Activation pushes it with bytes = the workspace id (e.g. `w1Z`) or public pane id (e.g. `w1Z:p1`) and `notice = format!("Copied {id}")`.
  - `ClientShellState::show_copy_feedback_message(&mut self, now: Instant, message: String) -> bool`; `show_copy_feedback(now)` delegates with `"copied to clipboard"`.
  - The runtime handles the new action through `crate::selection::write_osc52_bytes` (platform clipboard, then the OSC 52 fallback, which works over SSH) and then `show_copy_feedback_message`.

- [ ] **Step 1: Write failing tests**

```rust
// tests/chrome_context.rs
#[test] fn workspace_context_menu_copy_space_id_writes_clipboard_with_notice() {
    // right-click workspace w1Z row; activate "Copy space id"
    assert!(matches!(&actions[..], [ClientShellAction::ClipboardWriteWithNotice { bytes, notice }]
        if bytes == b"w1Z" && notice == "Copied w1Z"));
}
#[test] fn pane_context_menu_copy_pane_id_writes_public_pane_id() { /* bytes == b"w1Z:p1" */ }
// tests/copy.rs
#[test] fn copy_feedback_uses_custom_notice() { /* show_copy_feedback_message -> copy_feedback.message == "Copied w1Z" */ }
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `just test-one copy_space_id && just test-one copy_pane_id && just test-one copy_feedback_uses_custom_notice`
Expected: compile errors.

- [ ] **Step 3: Implement per the Interfaces block**

- [ ] **Step 4: Run tests and confirm they pass**

Run: `just test-one client::shell`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/client/shell src/client/shell_runtime.rs
git commit -m "feat: copy space and pane ids from context menus"
```

---

### Task 12: Fork distribution, so `herdr update` cannot replace the fork

**Decision:** disable self-update and update checks in fork builds. Do not point them at fork releases: the fork has no release pipeline, and AGENTS.md release tooling is maintainer-only. A source constant is used rather than a build env var, because a source constant cannot be forgotten in a plain `cargo build`.

**Files:**
- Modify: `src/build_info.rs` (constant + accessor), `src/update.rs:1931` (`update_install_command`), `:2183` (`self_update`, first check), `:2427` (`auto_update`, early return)
- Test: `src/update.rs` tests

**Interfaces:**
- Produces:
  - `pub const FORK_DISTRIBUTION: Option<&str> = Some("Adin-bima/herdr");` in `src/build_info.rs`
  - `fn fork_update_block(fork: Option<&str>) -> Option<String>` in `update.rs`, returning `Some("self-update is disabled for the {fork} fork build; rebuild it with `just build` and install target/release/herdr to ~/.local/bin/herdr")`
  - `self_update` returns `Err(block)` before any network access. `auto_update` returns without checking or sending `UpdateReady`. `update_install_command()` returns `FORK_UPDATE_COMMAND = "rebuild the herdr fork"`, so client update notices never suggest `herdr update`.

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn fork_build_blocks_self_update_with_rebuild_instruction() {
    let msg = fork_update_block(Some("Adin-bima/herdr")).unwrap();
    assert!(msg.contains("Adin-bima/herdr") && msg.contains("~/.local/bin/herdr"));
}
#[test] fn upstream_build_has_no_fork_block() { assert_eq!(fork_update_block(None), None); }
#[test] fn fork_build_reports_fork_update_command() { assert_eq!(update_install_command(), FORK_UPDATE_COMMAND); }
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `just test-one fork_`
Expected: compile errors.

- [ ] **Step 3: Implement per the Interfaces block**

- [ ] **Step 4: Run tests and confirm they pass, including the existing update tests**

Run: `just test-one update::`
Expected: PASS. Update tests that assert `HERDR_UPDATE_COMMAND` from `update_install_command()` must take the expected command from the fork constant. Do not delete them.

- [ ] **Step 5: Commit**

```bash
git add src/build_info.rs src/update.rs
git commit -m "feat: block self-update in fork builds"
```

---

### Task 13: Final verification

**Files:** none new

- [ ] **Step 1: Format and lint**

Run: `cargo fmt && just lint`
Expected: no diff after fmt; clippy with `-D warnings` is clean.

- [ ] **Step 2: Full gate**

Run: `just check`
Expected: lint, nextest, maintenance, ui-hot-path, integration-assets, windows-lint and docs-contract all PASS. If `windows-lint` reports a missing SDK, the user runs `just setup-windows-cross` once, because it needs license acceptance. Then re-run.

- [ ] **Step 3: Confirm the frozen compatibility contracts are untouched**

Run: `git diff --stat origin/master -- tests/fixtures/endpoint-hello-v1.json tests/fixtures/endpoint-welcome-v1.json tests/fixtures/endpoint-snapshot-v1.json tests/fixtures/endpoint-method-shapes-v1.json`
Expected: empty output.

- [ ] **Step 4: Manual smoke against a debug server**

Run: `env -u HERDR_SOCKET_PATH -u HERDR_CLIENT_SOCKET_PATH cargo run -- workspace create --label child` from a pane in the debug session, then `cargo run -- workspace list`.
Expected: the new workspace shows `parent_workspace_id` = the caller's `HERDR_WORKSPACE_ID`. Toggling `▾ tree` shows it nested.

- [ ] **Step 5: Commit any fmt-only changes**

```bash
git add -u
git commit -m "chore: fmt"
```

---

## Self-review notes

- **Spec coverage:** every spec section maps to a task. Parent field, persistence and id reuse: Task 1. Automatic recording, `--parent`, `--no-parent`, same-session rule, unknown parent: Tasks 2–3. set-parent with cycles: Task 4. JSON/schema: Task 5. Snapshot v2 with v1 fallback: Task 6. Mode toggle, keybinding, menu, preference: Task 7. Tree, orphans, collapse, aggregate status, worktree grouping off, number keys: Task 8. Search: Task 9. Wrapping, cache, hit-testing, mobile: Task 10. Copy ids with toast: Task 11. Fork update: Task 12.
- **Decisions the spec left open or the code forced:**
  - Snapshot v2 keeps `ClientShellWorkspace` untouched. The digests at `wire.rs:1863` and the v1 fixtures freeze it, so v2 carries a separate `workspace_parents` map.
  - New method names. `workspace.create` and `worktree.create` are in the frozen shape fixture (`client_commands.rs:240`), and an unknown method returns the generic `invalid_request` (`api/server.rs:1334`). So the CLI picks the method from the advertised `workspace_parents` capability instead of probing.
  - A worktree create that reuses an already-open checkout workspace (`deferred.rs:453`) does not overwrite that workspace's parent.
  - The mobile header (`mobile.rs:123`) is a single fixed row and keeps truncation.
  - Tree collapse keys reuse `collapsed_groups` under the prefix `tree:`.
  - Drag-reorder is disabled in Tree mode.
