use crate::app::client_palette_from_config;
use crate::config::Config;
use crate::session;
use crate::{HERDR_ENV_VALUE, HERDR_ENV_VAR};

use super::model::PickerOptions;
use super::{run_session_picker, PickerContext, PickerOutcome};

pub(crate) const NO_PICKER_FLAG: &str = "--no-picker";

/// Removes every `--no-picker` that appears before a `--` separator.
pub(crate) fn take_no_picker_flag(args: Vec<String>) -> (Vec<String>, bool) {
    let mut found = false;
    let mut past_separator = false;
    let kept = args
        .into_iter()
        .filter(|arg| {
            if past_separator {
                return true;
            }
            if arg == "--" {
                past_separator = true;
                return true;
            }
            if arg == NO_PICKER_FLAG {
                found = true;
                return false;
            }
            true
        })
        .collect();
    (kept, found)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LaunchPickerInputs {
    pub no_picker: bool,
    pub config_enabled: bool,
    pub explicit_session: bool,
    pub socket_override: bool,
    pub stdin_tty: bool,
    pub stdout_tty: bool,
    pub has_command: bool,
}

pub(crate) fn should_open_launch_picker(inputs: &LaunchPickerInputs) -> bool {
    !inputs.no_picker
        && inputs.config_enabled
        && !inputs.explicit_session
        && !inputs.socket_override
        && inputs.stdin_tty
        && inputs.stdout_tty
        && !inputs.has_command
}

pub(crate) fn should_open_session_list_picker(
    args: &[String],
    no_picker: bool,
    stdin_tty: bool,
    stdout_tty: bool,
) -> bool {
    !no_picker
        && stdin_tty
        && stdout_tty
        && args.len() == 3
        && args[1] == "session"
        && args[2] == "list"
}

pub(crate) fn picker_options(attach_allowed: bool) -> PickerOptions {
    let current = session::active_name();
    let preselect = current
        .clone()
        .or(Some(session::DEFAULT_SESSION_NAME.to_string()));
    let inside_session = if std::env::var(HERDR_ENV_VAR).ok().as_deref() == Some(HERDR_ENV_VALUE) {
        preselect.clone()
    } else {
        None
    };
    PickerOptions {
        preselect,
        current,
        inside_session,
        attach_allowed,
    }
}

/// Runs the picker. `Ok(true)` means a session was selected for launch,
/// `Ok(false)` means the user quit.
pub(crate) fn run_and_select(config: &Config, attach_allowed: bool) -> std::io::Result<bool> {
    let context = PickerContext {
        options: picker_options(attach_allowed),
        palette: client_palette_from_config(config),
    };
    match run_session_picker(context)? {
        PickerOutcome::Attach(name) => {
            session::select_for_launch(&name).map_err(std::io::Error::other)?;
            Ok(true)
        }
        PickerOutcome::Quit => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn session_list_picker_only_for_bare_tty_list() {
        let list = s(&["herdr", "session", "list"]);
        assert!(should_open_session_list_picker(&list, false, true, true));
        assert!(!should_open_session_list_picker(
            &s(&["herdr", "session", "list", "--json"]),
            false,
            true,
            true
        ));
        assert!(!should_open_session_list_picker(&list, true, true, true));
        assert!(!should_open_session_list_picker(&list, false, false, true));
        assert!(!should_open_session_list_picker(&list, false, true, false));
        assert!(!should_open_session_list_picker(
            &s(&["herdr", "session", "stop", "x"]),
            false,
            true,
            true
        ));
    }

    #[test]
    fn picker_opens_only_on_plain_tty_launch() {
        let on = LaunchPickerInputs {
            no_picker: false,
            config_enabled: true,
            explicit_session: false,
            socket_override: false,
            stdin_tty: true,
            stdout_tty: true,
            has_command: false,
        };
        assert!(should_open_launch_picker(&on));
        for off in [
            LaunchPickerInputs {
                no_picker: true,
                ..on
            },
            LaunchPickerInputs {
                config_enabled: false,
                ..on
            },
            LaunchPickerInputs {
                explicit_session: true,
                ..on
            },
            LaunchPickerInputs {
                socket_override: true,
                ..on
            },
            LaunchPickerInputs {
                stdin_tty: false,
                ..on
            },
            LaunchPickerInputs {
                stdout_tty: false,
                ..on
            },
            LaunchPickerInputs {
                has_command: true,
                ..on
            },
        ] {
            assert!(!should_open_launch_picker(&off));
        }
    }

    #[test]
    fn no_picker_flag_is_stripped_before_separator_only() {
        assert_eq!(
            take_no_picker_flag(s(&["herdr", "--no-picker"])),
            (s(&["herdr"]), true)
        );
        assert_eq!(
            take_no_picker_flag(s(&["herdr", "session", "list", "--no-picker"])),
            (s(&["herdr", "session", "list"]), true)
        );
        assert!(!take_no_picker_flag(s(&["herdr", "x", "--", "--no-picker"])).1);
    }

    #[test]
    fn picker_options_preselect_env_session_and_mark_inside_only_in_pane() {
        let _guard = crate::config::test_config_env_lock().lock().unwrap();
        let saved: Vec<_> = [session::SESSION_ENV_VAR, HERDR_ENV_VAR]
            .iter()
            .map(|key| (*key, std::env::var_os(key)))
            .collect();

        std::env::set_var(session::SESSION_ENV_VAR, "work");
        std::env::remove_var(HERDR_ENV_VAR);
        let options = picker_options(true);
        assert_eq!(options.preselect.as_deref(), Some("work"));
        assert_eq!(options.current.as_deref(), Some("work"));
        assert_eq!(options.inside_session, None);

        std::env::set_var(HERDR_ENV_VAR, HERDR_ENV_VALUE);
        let options = picker_options(true);
        assert_eq!(options.inside_session.as_deref(), Some("work"));

        std::env::remove_var(session::SESSION_ENV_VAR);
        let options = picker_options(true);
        assert_eq!(options.preselect.as_deref(), Some("default"));
        assert_eq!(options.current, None);

        for (key, value) in saved {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}
