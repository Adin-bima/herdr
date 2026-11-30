//! Resolves which workspace spawned a `workspace create` / `worktree create` call.

use std::path::Path;

use clap::{Arg, ArgAction, ArgMatches};

use crate::api::schema::{Method, WorkspaceCreateChildParams, WorktreeCreateChildParams};

const PARENT_ARG: &str = "parent";
const NO_PARENT_ARG: &str = "no-parent";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParentFlag {
    Inherit,
    Explicit(String),
    Disabled,
}

impl ParentFlag {
    pub(crate) fn from_matches(matches: &ArgMatches) -> Self {
        // Leaves without these arguments (worktree list/open/remove) yield `Err`.
        if matches.try_get_one::<bool>(NO_PARENT_ARG).ok().flatten() == Some(&true) {
            return Self::Disabled;
        }
        match matches.try_get_one::<String>(PARENT_ARG) {
            Ok(Some(value)) => Self::Explicit(super::normalize_workspace_id(value)),
            _ => Self::Inherit,
        }
    }
}

pub(crate) fn parent_args() -> [Arg; 2] {
    [
        Arg::new(PARENT_ARG)
            .long(PARENT_ARG)
            .value_name("WORKSPACE_ID")
            .num_args(1)
            .help("Record this workspace as the parent of the new one"),
        Arg::new(NO_PARENT_ARG)
            .long(NO_PARENT_ARG)
            .action(ArgAction::SetTrue)
            .conflicts_with(PARENT_ARG)
            .help("Create the workspace without a parent"),
    ]
}

pub(crate) struct CallerEnv<'a> {
    pub workspace_id: Option<&'a str>,
    pub socket_path: Option<&'a Path>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedParent {
    None,
    Implicit(String),
    Explicit(String),
}

pub(crate) fn resolve_parent(
    flag: &ParentFlag,
    caller: &CallerEnv<'_>,
    target_socket: &Path,
    target_is_remote: bool,
) -> ResolvedParent {
    match flag {
        ParentFlag::Disabled => ResolvedParent::None,
        ParentFlag::Explicit(id) => ResolvedParent::Explicit(id.clone()),
        ParentFlag::Inherit => {
            let same_session = !target_is_remote && caller.socket_path == Some(target_socket);
            match caller.workspace_id {
                Some(id) if same_session && !id.is_empty() => ResolvedParent::Implicit(id.into()),
                _ => ResolvedParent::None,
            }
        }
    }
}

pub(crate) fn with_parent(
    method: Method,
    parent: &ResolvedParent,
    server_supports: bool,
) -> Result<Method, String> {
    let parent_workspace_id = match parent {
        ResolvedParent::None => return Ok(method),
        ResolvedParent::Implicit(_) if !server_supports => return Ok(method),
        ResolvedParent::Explicit(_) if !server_supports => {
            return Err("server does not support --parent; update the herdr server".into());
        }
        ResolvedParent::Implicit(id) | ResolvedParent::Explicit(id) => id.clone(),
    };
    Ok(match method {
        Method::WorkspaceCreate(workspace) => {
            Method::WorkspaceCreateChild(WorkspaceCreateChildParams {
                workspace,
                parent_workspace_id,
            })
        }
        Method::WorktreeCreate(worktree) => {
            Method::WorktreeCreateChild(WorktreeCreateChildParams {
                worktree,
                parent_workspace_id,
            })
        }
        other => other,
    })
}

/// Adds the resolved parent to a create method. The outer error is transport; the
/// inner string is a usage error. Only a resolved parent probes the server.
pub(super) fn prepare_create(
    method: Method,
    flag: &ParentFlag,
) -> std::io::Result<Result<Method, String>> {
    let caller_workspace = std::env::var(crate::integration::HERDR_WORKSPACE_ID_ENV_VAR).ok();
    let caller_socket =
        std::env::var_os(crate::api::SOCKET_PATH_ENV_VAR).map(std::path::PathBuf::from);
    let caller = CallerEnv {
        workspace_id: caller_workspace.as_deref(),
        socket_path: caller_socket.as_deref(),
    };
    let client = super::target::api_client()?;
    let parent = resolve_parent(
        flag,
        &caller,
        &client.socket_path(),
        super::target::is_remote(),
    );
    if parent == ResolvedParent::None {
        return Ok(Ok(method));
    }
    let supports = match super::target::server_status(&client) {
        Ok(status) => status
            .capabilities
            .is_some_and(|value| value.workspace_parents),
        Err(error) => {
            tracing::debug!(%error, "parent capability probe failed");
            false
        }
    };
    Ok(with_parent(method, &parent, supports))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain_workspace() -> crate::api::schema::WorkspaceCreateParams {
        serde_json::from_value(serde_json::json!({})).unwrap()
    }

    fn caller<'a>(ws: Option<&'a str>, sock: Option<&'a Path>) -> CallerEnv<'a> {
        CallerEnv {
            workspace_id: ws,
            socket_path: sock,
        }
    }

    #[test]
    fn resolve_parent_inherits_env_workspace_in_same_session() {
        let s = Path::new("/run/a.sock");
        assert_eq!(
            resolve_parent(
                &ParentFlag::Inherit,
                &caller(Some("w1Z"), Some(s)),
                s,
                false
            ),
            ResolvedParent::Implicit("w1Z".into())
        );
    }

    #[test]
    fn resolve_parent_skips_env_for_other_session_socket() {
        let a = Path::new("/run/a.sock");
        let b = Path::new("/run/b.sock");
        assert_eq!(
            resolve_parent(
                &ParentFlag::Inherit,
                &caller(Some("w1Z"), Some(a)),
                b,
                false
            ),
            ResolvedParent::None
        );
    }

    #[test]
    fn resolve_parent_skips_env_for_remote_target() {
        let s = Path::new("/run/a.sock");
        assert_eq!(
            resolve_parent(&ParentFlag::Inherit, &caller(Some("w1Z"), Some(s)), s, true),
            ResolvedParent::None
        );
    }

    #[test]
    fn explicit_parent_wins_over_env() {
        let a = Path::new("/run/a.sock");
        let b = Path::new("/run/b.sock");
        assert_eq!(
            resolve_parent(
                &ParentFlag::Explicit("w3".into()),
                &caller(Some("w1Z"), Some(a)),
                b,
                true
            ),
            ResolvedParent::Explicit("w3".into())
        );
    }

    #[test]
    fn no_parent_disables_env() {
        let s = Path::new("/run/a.sock");
        assert_eq!(
            resolve_parent(
                &ParentFlag::Disabled,
                &caller(Some("w1Z"), Some(s)),
                s,
                false
            ),
            ResolvedParent::None
        );
    }

    #[test]
    fn missing_env_yields_none() {
        let s = Path::new("/run/a.sock");
        assert_eq!(
            resolve_parent(&ParentFlag::Inherit, &caller(None, Some(s)), s, false),
            ResolvedParent::None
        );
        assert_eq!(
            resolve_parent(&ParentFlag::Inherit, &caller(Some("w1"), None), s, false),
            ResolvedParent::None
        );
    }

    #[test]
    fn implicit_parent_without_capability_uses_plain_create() {
        let m = with_parent(
            Method::WorkspaceCreate(plain_workspace()),
            &ResolvedParent::Implicit("w1".into()),
            false,
        )
        .unwrap();
        assert!(matches!(m, Method::WorkspaceCreate(_)));
    }

    #[test]
    fn explicit_parent_without_capability_errors() {
        let error = with_parent(
            Method::WorkspaceCreate(plain_workspace()),
            &ResolvedParent::Explicit("w1".into()),
            false,
        )
        .err()
        .unwrap();
        assert!(error.contains("--parent"));
    }

    #[test]
    fn parent_with_capability_uses_child_methods() {
        let parent = ResolvedParent::Implicit("w1".into());
        let m = with_parent(Method::WorkspaceCreate(plain_workspace()), &parent, true).unwrap();
        assert!(matches!(m, Method::WorkspaceCreateChild(p) if p.parent_workspace_id == "w1"));
        let m = with_parent(Method::WorktreeCreate(Default::default()), &parent, true).unwrap();
        assert!(matches!(m, Method::WorktreeCreateChild(p) if p.parent_workspace_id == "w1"));
        let m = with_parent(
            Method::WorkspaceCreate(plain_workspace()),
            &ResolvedParent::None,
            true,
        )
        .unwrap();
        assert!(matches!(m, Method::WorkspaceCreate(_)));
    }
}
