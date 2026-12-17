use serde::{Deserialize, Serialize};

/// What the user sees. `Error` carries a readable reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum State {
    Idle,
    Listening,
    Interpreting,
    HandingOff,
    Error { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Always-on listening, push to talk or a typed command started a request.
    Capture,
    /// Audio or text is on its way to llmman.
    Submitted,
    /// An action is being issued to YouTube Music.
    HandOff,
    /// The request finished (also: the assistant answered honestly it cannot help).
    Done,
    Failed(String),
    /// The user dismissed an error.
    Reset,
}

#[derive(Debug, Clone)]
pub struct StateMachine {
    state: State,
}

impl Default for StateMachine {
    fn default() -> Self {
        StateMachine { state: State::Idle }
    }
}

impl StateMachine {
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Applies an event. Returns the new state when it changed.
    pub fn apply(&mut self, event: Event) -> Option<&State> {
        use State::*;
        let next = match (&self.state, event) {
            (_, Event::Failed(reason)) => Error { reason },
            (_, Event::Reset) => Idle,
            (Idle, Event::Capture) => Listening,
            (Error { .. }, Event::Capture) => Listening,
            (Listening, Event::Submitted) | (Idle, Event::Submitted) => Interpreting,
            (Interpreting, Event::HandOff) => HandingOff,
            (Interpreting, Event::Done) | (HandingOff, Event::Done) | (Listening, Event::Done) => {
                Idle
            }
            _ => return None,
        };
        if next == self.state {
            return None;
        }
        self.state = next;
        Some(&self.state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn happy_path() {
        let mut m = StateMachine::default();
        assert_eq!(m.state(), &State::Idle);
        m.apply(Event::Capture);
        assert_eq!(m.state(), &State::Listening);
        m.apply(Event::Submitted);
        assert_eq!(m.state(), &State::Interpreting);
        m.apply(Event::HandOff);
        assert_eq!(m.state(), &State::HandingOff);
        m.apply(Event::Done);
        assert_eq!(m.state(), &State::Idle);
    }

    #[test]
    fn failure_is_reachable_from_anywhere_and_resettable() {
        let mut m = StateMachine::default();
        m.apply(Event::Failed("cannot reach llmman at http://x".into()));
        assert!(matches!(m.state(), State::Error { .. }));
        assert!(m.apply(Event::HandOff).is_none());
        m.apply(Event::Reset);
        assert_eq!(m.state(), &State::Idle);
    }

    #[test]
    fn typed_commands_skip_listening() {
        let mut m = StateMachine::default();
        m.apply(Event::Submitted);
        assert_eq!(m.state(), &State::Interpreting);
    }
}
