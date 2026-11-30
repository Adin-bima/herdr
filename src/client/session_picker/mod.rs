pub(crate) mod launch;
pub(crate) mod model;
pub(crate) mod view;

use std::time::Instant;

use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event,
};
use ratatui::layout::Rect;

use crate::app::state::Palette;
use crate::session;

use model::{PickerEffect, PickerMessage, PickerOptions, PickerSession, PickerState};

pub(crate) struct PickerContext {
    pub options: PickerOptions,
    pub palette: Palette,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PickerOutcome {
    Attach(String),
    Quit,
}

pub(crate) trait SessionOps {
    fn list(&mut self) -> std::io::Result<Vec<PickerSession>>;
    fn stop(&mut self, name: &str) -> Result<(), String>;
    fn delete(&mut self, name: &str) -> Result<(), String>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String>;
}

struct LocalSessionOps;

impl SessionOps for LocalSessionOps {
    fn list(&mut self) -> std::io::Result<Vec<PickerSession>> {
        Ok(session::list_sessions()?
            .iter()
            .map(PickerSession::from)
            .collect())
    }

    fn stop(&mut self, name: &str) -> Result<(), String> {
        let target = session::parse_target_name(name)?;
        session::stop_session(target.as_deref()).map(|_| ())
    }

    fn delete(&mut self, name: &str) -> Result<(), String> {
        session::delete_session(name).map(|_| ())
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        session::rename_session(from, to).map(|_| ())
    }
}

fn execute_effect(
    state: &mut PickerState,
    effect: PickerEffect,
    ops: &mut impl SessionOps,
) -> Option<PickerOutcome> {
    let (result, select) = match effect {
        PickerEffect::None => return None,
        PickerEffect::Quit => return Some(PickerOutcome::Quit),
        PickerEffect::Attach(name) => return Some(PickerOutcome::Attach(name)),
        PickerEffect::Stop(name) => {
            let result = ops.stop(&name).map(|()| format!("stopped '{name}'"));
            (result, None)
        }
        PickerEffect::Delete { name, stop_first } => {
            let result = (if stop_first { ops.stop(&name) } else { Ok(()) })
                .and_then(|()| ops.delete(&name))
                .map(|()| format!("deleted '{name}'"));
            (result, None)
        }
        PickerEffect::Rename { from, to } => {
            let result = ops
                .rename(&from, &to)
                .map(|()| format!("renamed '{from}' → '{to}'"));
            (result, Some(to))
        }
    };
    let reloaded = ops.list();
    if let Ok(sessions) = &reloaded {
        state.replace_sessions(sessions.clone());
    }
    if let (Ok(_), Some(to)) = (&result, &select) {
        state.select_name(to);
    }
    state.set_message(match (result, reloaded) {
        (Err(error), _) => PickerMessage::Error(error),
        (Ok(_), Err(error)) => PickerMessage::Error(error.to_string()),
        (Ok(info), Ok(_)) => PickerMessage::Info(info),
    });
    None
}

struct PickerTerminal {
    terminal: ratatui::DefaultTerminal,
}

impl PickerTerminal {
    fn enter() -> std::io::Result<Self> {
        let terminal = ratatui::init();
        let guard = Self { terminal };
        crossterm::execute!(std::io::stdout(), EnableMouseCapture, EnableBracketedPaste)?;
        Ok(guard)
    }
}

impl Drop for PickerTerminal {
    fn drop(&mut self) {
        let _ = crossterm::execute!(
            std::io::stdout(),
            DisableBracketedPaste,
            DisableMouseCapture
        );
        ratatui::restore();
    }
}

fn draw(
    terminal: &mut ratatui::DefaultTerminal,
    state: &mut PickerState,
    palette: &Palette,
) -> std::io::Result<view::PickerHits> {
    let size = terminal.size()?;
    state.set_viewport_rows(view::list_viewport_rows(Rect::new(
        0,
        0,
        size.width,
        size.height,
    )));
    let mut hits = view::PickerHits::default();
    terminal.draw(|f| hits = view::render_picker(f.buffer_mut(), state, palette))?;
    Ok(hits)
}

pub(crate) fn run_session_picker(context: PickerContext) -> std::io::Result<PickerOutcome> {
    let PickerContext { options, palette } = context;
    let mut ops = LocalSessionOps;
    let sessions = ops.list()?;
    let mut state = PickerState::new(sessions, options);
    let mut guard = PickerTerminal::enter()?;
    loop {
        let hits = draw(&mut guard.terminal, &mut state, &palette)?;
        let effect = match event::read()? {
            Event::Key(key) => state.handle_key(key),
            Event::Mouse(mouse) => {
                let hit = view::hit_test(&hits, mouse.column, mouse.row);
                state.handle_mouse(hit, mouse.kind, mouse.column, mouse.row, Instant::now())
            }
            Event::Paste(text) => {
                state.handle_paste(&text);
                continue;
            }
            _ => continue,
        };
        match &effect {
            PickerEffect::Stop(name)
            | PickerEffect::Delete {
                name,
                stop_first: true,
            } => {
                state.set_message(PickerMessage::Info(format!("stopping '{name}'…")));
                draw(&mut guard.terminal, &mut state, &palette)?;
            }
            _ => {}
        }
        if let Some(outcome) = execute_effect(&mut state, effect, &mut ops) {
            return Ok(outcome);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::model::PickerSessionStatus::Stopped;
    use super::model::{
        PickerEffect, PickerMessage, PickerOptions, PickerRow, PickerSession, PickerState,
    };
    use super::*;

    struct FakeOps {
        calls: Vec<String>,
        fail: Option<&'static str>,
        sessions: Vec<PickerSession>,
    }

    impl FakeOps {
        fn new(names: &[&str]) -> Self {
            Self {
                calls: Vec::new(),
                fail: None,
                sessions: sess(names),
            }
        }

        fn step(&mut self, op: &'static str, line: String) -> Result<(), String> {
            self.calls.push(line);
            if self.fail == Some(op) {
                Err(format!("fake {op} failed"))
            } else {
                Ok(())
            }
        }
    }

    impl SessionOps for FakeOps {
        fn list(&mut self) -> std::io::Result<Vec<PickerSession>> {
            self.calls.push("list".into());
            Ok(self.sessions.clone())
        }
        fn stop(&mut self, name: &str) -> Result<(), String> {
            self.step("stop", format!("stop {name}"))
        }
        fn delete(&mut self, name: &str) -> Result<(), String> {
            self.step("delete", format!("delete {name}"))
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
            self.step("rename", format!("rename {from} {to}"))
        }
    }

    fn sess(names: &[&str]) -> Vec<PickerSession> {
        names
            .iter()
            .map(|n| PickerSession {
                name: (*n).to_string(),
                status: Stopped,
            })
            .collect()
    }

    fn state(names: &[&str]) -> PickerState {
        PickerState::new(
            sess(names),
            PickerOptions {
                preselect: None,
                current: None,
                inside_session: None,
                attach_allowed: true,
            },
        )
    }

    #[test]
    fn delete_running_stops_then_deletes() {
        let mut state = state(&["work"]);
        let mut ops = FakeOps::new(&[]);
        let out = execute_effect(
            &mut state,
            PickerEffect::Delete {
                name: "work".into(),
                stop_first: true,
            },
            &mut ops,
        );
        assert!(out.is_none());
        assert_eq!(ops.calls, ["stop work", "delete work", "list"]);
        assert!(matches!(state.message(), Some(PickerMessage::Info(m)) if m == "deleted 'work'"));
    }

    #[test]
    fn delete_stopped_skips_stop() {
        let mut state = state(&["work"]);
        let mut ops = FakeOps::new(&[]);
        execute_effect(
            &mut state,
            PickerEffect::Delete {
                name: "work".into(),
                stop_first: false,
            },
            &mut ops,
        );
        assert_eq!(ops.calls, ["delete work", "list"]);
    }

    #[test]
    fn failed_effect_reports_error_and_reloads() {
        let mut state = state(&["work"]);
        let mut ops = FakeOps::new(&["work"]);
        ops.fail = Some("stop");
        let out = execute_effect(
            &mut state,
            PickerEffect::Delete {
                name: "work".into(),
                stop_first: true,
            },
            &mut ops,
        );
        assert!(out.is_none());
        assert_eq!(ops.calls, ["stop work", "list"]);
        assert!(
            matches!(state.message(), Some(PickerMessage::Error(m)) if m == "fake stop failed")
        );
    }

    #[test]
    fn stop_reports_info() {
        let mut state = state(&["work"]);
        let mut ops = FakeOps::new(&["work"]);
        execute_effect(&mut state, PickerEffect::Stop("work".into()), &mut ops);
        assert_eq!(ops.calls, ["stop work", "list"]);
        assert!(matches!(state.message(), Some(PickerMessage::Info(m)) if m == "stopped 'work'"));
    }

    #[test]
    fn rename_selects_new_name_after_reload() {
        let mut state = state(&["alpha", "work"]);
        let mut ops = FakeOps::new(&["alpha", "play"]);
        // reload order differs from the old one; "play" is the second row
        execute_effect(
            &mut state,
            PickerEffect::Rename {
                from: "work".into(),
                to: "play".into(),
            },
            &mut ops,
        );
        assert_eq!(ops.calls, ["rename work play", "list"]);
        assert!(
            matches!(state.message(), Some(PickerMessage::Info(m)) if m == "renamed 'work' → 'play'")
        );
        let rows = state.visible_rows();
        assert!(matches!(&rows[state.selected()], PickerRow::Session(s) if s.name == "play"));
    }

    #[test]
    fn attach_and_quit_end_the_loop() {
        let mut s = state(&["w"]);
        let mut ops = FakeOps::new(&["w"]);
        assert!(matches!(
            execute_effect(&mut s, PickerEffect::Attach("w".into()), &mut ops),
            Some(PickerOutcome::Attach(n)) if n == "w"
        ));
        assert!(matches!(
            execute_effect(&mut s, PickerEffect::Quit, &mut ops),
            Some(PickerOutcome::Quit)
        ));
        assert!(ops.calls.is_empty());
    }
}
