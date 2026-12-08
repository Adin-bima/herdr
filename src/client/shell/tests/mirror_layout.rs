use super::*;

fn prefs_path(tag: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("herdr-mirror-{tag}-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

fn toggle(state: &mut ClientShellState) -> ClientShellInput {
    let mut outcome = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::ToggleMirror),
        &mut outcome,
    );
    outcome
}

#[test]
fn toggle_mirror_flips_and_persists() {
    let path = prefs_path("toggle");
    let config =
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let mut state = ClientShellState::new(config);
    assert!(!state.mirrored);

    let outcome = toggle(&mut state);
    assert!(outcome.resize && outcome.repaint);
    assert!(state.mirrored);
    let saved = super::super::preferences::load(&path).expect("saved");
    assert_eq!(saved.mirrored, Some(true));

    toggle(&mut state);
    assert!(!state.mirrored);
    let saved = super::super::preferences::load(&path).expect("saved");
    assert_eq!(saved.mirrored, Some(false));
    std::fs::remove_file(path).expect("remove preferences");
}
