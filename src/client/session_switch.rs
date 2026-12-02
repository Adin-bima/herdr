//! Switching the client between local sessions in place.
//!
//! Another local session is one more endpoint (`ClientEndpointId::LocalSession`)
//! connected through the endpoint supervisor to that session's client socket, so
//! the regular activation handoff (snapshot, surface lease, presentation fence)
//! moves the screen to it. Once a local session is shown, the client detaches
//! from every other local session, so it stays a client of one local session at
//! a time; saved SSH machines are unaffected.

use std::path::PathBuf;

use super::*;

/// A switch that is starting a server, connecting, or handing off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingSessionSwitch {
    pub(super) name: String,
    pub(super) target: endpoint::ClientEndpointId,
    /// The handoff to `target` was scheduled; the switch ends with its outcome.
    pub(super) activation_requested: bool,
}

/// The socket a local endpoint connects to.
pub(super) fn local_endpoint_socket_path(endpoint_id: &endpoint::ClientEndpointId) -> PathBuf {
    match endpoint_id {
        endpoint::ClientEndpointId::LocalSession(name) => crate::session::client_socket_path_for(
            crate::session::parse_target_name(name)
                .ok()
                .flatten()
                .as_deref(),
        ),
        _ => client_socket_path(),
    }
}

/// Display name of the session this client was launched for.
pub(super) fn home_session_name() -> String {
    crate::session::active_name().unwrap_or_else(|| crate::session::DEFAULT_SESSION_NAME.into())
}

pub(super) fn spawn_session_list(event_tx: tokio::sync::mpsc::Sender<ClientLoopEvent>) {
    std::thread::spawn(move || {
        let sessions = crate::session::list_sessions()
            .map(|sessions| sessions.iter().map(Into::into).collect())
            .map_err(|error| error.to_string());
        let _ = event_tx.blocking_send(ClientLoopEvent::SessionList(sessions));
    });
}

/// Starts the session's server when it is stopped, off the client loop.
pub(super) fn spawn_session_start(
    event_tx: tokio::sync::mpsc::Sender<ClientLoopEvent>,
    name: String,
) {
    std::thread::spawn(move || {
        let result = crate::session::parse_target_name(&name).and_then(|session| {
            crate::server::autodetect::start_session_server(session.as_deref())
                .map_err(|error| error.to_string())
        });
        let _ = event_tx.blocking_send(ClientLoopEvent::SessionReady { name, result });
    });
}

/// Leaves a local endpoint the client no longer shows: the server sees a detach.
pub(super) fn retire_local_endpoint(
    state: &mut ClientState,
    endpoints: &mut endpoint::EndpointRegistry,
    commands: &mut endpoint_commands::EndpointCommands,
    supervisors: &mut endpoint::EndpointSupervisors,
    endpoint_id: &endpoint::ClientEndpointId,
) -> bool {
    if !endpoint_id.is_local() || endpoints.active_id() == endpoint_id {
        return false;
    }
    endpoints.detach(endpoint_id);
    supervisors.remove(endpoint_id);
    let cancelled = commands.disconnect(endpoint_id);
    #[cfg(unix)]
    state.forget_endpoint_graphics(endpoint_id);
    if let Some(shell) = state.shell.as_mut() {
        for request_id in cancelled {
            shell.cancel_endpoint_request(&request_id);
        }
        shell.remove_local_endpoint(endpoint_id);
    }
    true
}

/// Settles local session endpoints after the loop handled an event: records the shown
/// local session, ends a finished switch, and detaches every other local session.
/// Returns whether the shell needs a repaint.
pub(super) fn reconcile_local_endpoints(
    state: &mut ClientState,
    endpoints: &mut endpoint::EndpointRegistry,
    commands: &mut endpoint_commands::EndpointCommands,
    supervisors: &mut endpoint::EndpointSupervisors,
    catalog: &mut endpoint::EndpointCatalog,
    pending: &mut Option<PendingSessionSwitch>,
) -> bool {
    let active = endpoints.active_id().clone();
    let shown = endpoints
        .connection(&active)
        .is_some_and(|connection| connection.surface_active);
    if active.is_local() && shown {
        catalog.set_local_endpoint(&active);
    }
    let mut repaint = false;
    if let Some(switch) = pending.as_ref() {
        if switch.target == active && shown {
            *pending = None;
        } else if switch.activation_requested {
            // The handoff rolled back or failed preflight; it already reported why.
            let target = switch.target.clone();
            *pending = None;
            repaint |= retire_local_endpoint(state, endpoints, commands, supervisors, &target);
        }
    }
    let keep = [
        Some(catalog.local_endpoint_id()),
        pending.as_ref().map(|switch| switch.target.clone()),
    ];
    let mut stale = endpoints
        .connected_ids()
        .filter(|endpoint_id| endpoint_id.is_local())
        .cloned()
        .collect::<Vec<_>>();
    if let Some(shell) = state.shell.as_ref() {
        stale.extend(shell.local_endpoint_ids());
    }
    stale.sort();
    stale.dedup();
    for endpoint_id in stale {
        if !keep.contains(&Some(endpoint_id.clone())) {
            repaint |= retire_local_endpoint(state, endpoints, commands, supervisors, &endpoint_id);
        }
    }
    repaint
}

/// Abandons a switch whose target could not connect, with a notice.
pub(super) fn cancel_session_switch(
    state: &mut ClientState,
    endpoints: &mut endpoint::EndpointRegistry,
    commands: &mut endpoint_commands::EndpointCommands,
    supervisors: &mut endpoint::EndpointSupervisors,
    pending: &mut Option<PendingSessionSwitch>,
    message: &str,
) {
    let Some(switch) = pending.take() else {
        return;
    };
    retire_local_endpoint(state, endpoints, commands, supervisors, &switch.target);
    if let Some(shell) = state.shell.as_mut() {
        shell.receive_session_notice(format!("Could not open session {}: {message}", switch.name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use endpoint::{ClientEndpointId, EndpointCatalog, EndpointRegistry, EndpointSupervisors};
    use std::sync::Mutex;
    use std::time::Instant;

    struct Transport(Arc<Mutex<Vec<ClientMessage>>>);

    impl endpoint::EndpointTransport for Transport {
        fn send(&mut self, message: &ClientMessage) -> io::Result<()> {
            self.0.lock().unwrap().push(message.clone());
            Ok(())
        }
    }

    fn sent() -> Arc<Mutex<Vec<ClientMessage>>> {
        Arc::new(Mutex::new(Vec::new()))
    }

    fn detached(log: &Arc<Mutex<Vec<ClientMessage>>>) -> bool {
        log.lock()
            .unwrap()
            .iter()
            .any(|message| matches!(message, ClientMessage::Detach))
    }

    #[test]
    fn local_session_socket_paths_follow_the_session_directory() {
        assert_eq!(
            local_endpoint_socket_path(&ClientEndpointId::LocalSession("work".into())),
            crate::session::client_socket_path_for(Some("work"))
        );
        assert_eq!(
            local_endpoint_socket_path(&ClientEndpointId::LocalSession("default".into())),
            crate::session::client_socket_path_for(None)
        );
    }

    #[test]
    fn shown_local_session_detaches_the_session_it_replaced() {
        let now = Instant::now();
        let mut state = ClientState::test_new();
        let home_log = sent();
        let mut endpoints = EndpointRegistry::new(Transport(home_log.clone()), 1, negotiation());
        let target = ClientEndpointId::LocalSession("work".into());
        let target_log = sent();
        endpoints.insert(
            target.clone(),
            Transport(target_log.clone()),
            2,
            negotiation(),
            false,
        );
        let mut supervisors = EndpointSupervisors::new(&[], now);
        supervisors.add_local(PathBuf::from("home.sock"), Some(1), now);
        supervisors.add_local_endpoint(target.clone(), PathBuf::from("work.sock"), Some(2), now);
        let mut commands = endpoint_commands::EndpointCommands::default();
        let mut catalog = EndpointCatalog::default();
        let shell = state.shell.as_mut().unwrap();
        shell.add_local_session_endpoint(target.clone());
        let mut pending = Some(PendingSessionSwitch {
            name: "work".into(),
            target: target.clone(),
            activation_requested: false,
        });

        // While the target connects, both sessions stay connected.
        reconcile_local_endpoints(
            &mut state,
            &mut endpoints,
            &mut commands,
            &mut supervisors,
            &mut catalog,
            &mut pending,
        );
        assert!(endpoints.connection(&ClientEndpointId::Local).is_some());
        assert!(endpoints.connection(&target).is_some());
        assert!(!detached(&home_log));

        // The handoff committed the target.
        let mut shown = crate::client::shell::test_snapshot();
        shown.boot_id = "work-boot".into();
        let shell = state.shell.as_mut().unwrap();
        shell.cache_endpoint_snapshot_inactive_for_generation(&target, 2, Box::new(shown));
        shell.set_endpoint_status(&target, endpoint::ClientEndpointStatus::Online);
        assert!(shell.activate_endpoint_projection(&target));
        endpoints.set_surface_active(&ClientEndpointId::Local, false);
        endpoints.set_surface_active(&target, true);
        assert!(endpoints.set_active(&target));
        pending.as_mut().unwrap().activation_requested = true;
        assert!(reconcile_local_endpoints(
            &mut state,
            &mut endpoints,
            &mut commands,
            &mut supervisors,
            &mut catalog,
            &mut pending,
        ));
        assert_eq!(pending, None);
        assert_eq!(catalog.local_endpoint_id(), target);
        assert!(detached(&home_log));
        assert!(!detached(&target_log));
        assert!(endpoints.connection(&ClientEndpointId::Local).is_none());
        assert!(!supervisors.contains(&ClientEndpointId::Local));
        assert!(supervisors.contains(&target));
        let shell = state.shell.as_ref().unwrap();
        assert_eq!(shell.local_endpoint_ids(), vec![target.clone()]);
    }

    #[test]
    fn failed_handoff_retires_the_target_and_keeps_the_shown_session() {
        let now = Instant::now();
        let mut state = ClientState::test_new();
        let home_log = sent();
        let mut endpoints = EndpointRegistry::new(Transport(home_log.clone()), 1, negotiation());
        let target = ClientEndpointId::LocalSession("work".into());
        let target_log = sent();
        endpoints.insert(
            target.clone(),
            Transport(target_log.clone()),
            2,
            negotiation(),
            false,
        );
        let mut supervisors = EndpointSupervisors::new(&[], now);
        supervisors.add_local_endpoint(target.clone(), PathBuf::from("work.sock"), Some(2), now);
        let mut commands = endpoint_commands::EndpointCommands::default();
        let mut catalog = EndpointCatalog::default();
        state
            .shell
            .as_mut()
            .unwrap()
            .add_local_session_endpoint(target.clone());
        let mut pending = Some(PendingSessionSwitch {
            name: "work".into(),
            target: target.clone(),
            activation_requested: true,
        });
        reconcile_local_endpoints(
            &mut state,
            &mut endpoints,
            &mut commands,
            &mut supervisors,
            &mut catalog,
            &mut pending,
        );
        assert_eq!(pending, None);
        assert!(detached(&target_log));
        assert!(!detached(&home_log));
        assert!(endpoints.connection(&target).is_none());
        assert_eq!(catalog.local_endpoint_id(), ClientEndpointId::Local);
        assert_eq!(
            state.shell.as_ref().unwrap().local_endpoint_ids(),
            vec![ClientEndpointId::Local]
        );
    }

    #[test]
    fn cancelled_switch_reports_the_session_and_leaves_it() {
        let now = Instant::now();
        let mut state = ClientState::test_new();
        let mut endpoints = EndpointRegistry::new(Transport(sent()), 1, negotiation());
        let target = ClientEndpointId::LocalSession("work".into());
        let mut supervisors = EndpointSupervisors::new(&[], now);
        supervisors.add_local_endpoint(target.clone(), PathBuf::from("work.sock"), None, now);
        let mut commands = endpoint_commands::EndpointCommands::default();
        state
            .shell
            .as_mut()
            .unwrap()
            .add_local_session_endpoint(target.clone());
        let mut pending = Some(PendingSessionSwitch {
            name: "work".into(),
            target: target.clone(),
            activation_requested: false,
        });
        cancel_session_switch(
            &mut state,
            &mut endpoints,
            &mut commands,
            &mut supervisors,
            &mut pending,
            "server is not running",
        );
        assert_eq!(pending, None);
        assert!(!supervisors.contains(&target));
        let shell = state.shell.as_ref().unwrap();
        assert_eq!(shell.local_endpoint_ids(), vec![ClientEndpointId::Local]);
        assert!(shell
            .visible_notice_body()
            .is_some_and(|body| body.contains("Could not open session work")));
    }

    fn negotiation() -> endpoint::EndpointNegotiation {
        endpoint::EndpointNegotiation::new(
            vec!["client_shell.surface.set".into()],
            vec![crate::protocol::endpoint::SURFACE_INTEREST_CAPABILITY.into()],
        )
    }
}
