use std::io::Write;

use serde::{Deserialize, Serialize};

use crate::report::truncate;

/// Set (to any value) by the launcher in the game environment: the game writes its events
pub const EVENTS_ENV: &str = "OC_METRICS_EVENTS";
/// Start of an event line
pub const LINE_PREFIX: &str = "@oc-metrics ";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    /// A battle gui was started
    BattleStarted(BattleInfo),
    /// The battle gui exited
    BattleEnded { mode: Mode, outcome: Outcome },
    /// An error was shown to the player
    Error { message: String },
}

/// Played battle
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BattleInfo {
    pub mode: Mode,
    pub mod_name: String,
    pub battle: String,
    pub scenario: String,
    pub map: String,
}

/// Kind of game
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Solo,
    MultiplayerHost,
    MultiplayerGuest,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Solo => "solo",
            Mode::MultiplayerHost => "multiplayer_host",
            Mode::MultiplayerGuest => "multiplayer_guest",
        }
    }
}

/// How a battle gui exited
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    /// Battle went to its end
    Finished,
    /// Player left before battle end
    Aborted,
    /// Battle gui exited with an error (crash)
    Failed { status: String },
}

impl Outcome {
    pub fn name(&self) -> &'static str {
        match self {
            Outcome::Finished => "finished",
            Outcome::Aborted => "aborted",
            Outcome::Failed { .. } => "failed",
        }
    }
}

impl Event {
    pub fn kind(&self) -> &'static str {
        match self {
            Event::BattleStarted(_) => "battle_started",
            Event::BattleEnded { .. } => "battle_ended",
            Event::Error { .. } => "error",
        }
    }

    /// Event line (without line feed)
    pub fn to_line(&self) -> String {
        // Serialization of these types can't fail (string keys only)
        let json = serde_json::to_string(self).unwrap_or_default();
        format!("{LINE_PREFIX}{json}")
    }

    /// Event of an event line, if `line` is one
    pub fn from_line(line: &str) -> Option<Result<Event, serde_json::Error>> {
        let json = line.trim_end().strip_prefix(LINE_PREFIX)?;
        Some(serde_json::from_str(json))
    }

    /// Cut texts to `max` bytes (at most)
    pub fn truncate(&mut self, max: usize) {
        match self {
            Event::BattleStarted(info) => {
                for text in [
                    &mut info.mod_name,
                    &mut info.battle,
                    &mut info.scenario,
                    &mut info.map,
                ] {
                    truncate(text, max);
                }
            }
            Event::BattleEnded {
                outcome: Outcome::Failed { status },
                ..
            } => truncate(status, max),
            Event::BattleEnded { .. } => {}
            Event::Error { message } => truncate(message, max),
        }
    }

    /// Write the event line on standard output, if started by the launcher
    pub fn emit(&self) {
        if std::env::var_os(EVENTS_ENV).is_none() {
            return;
        }
        let mut stdout = std::io::stdout().lock();
        // Nothing to do if output is closed
        let _ = writeln!(stdout, "{}", self.to_line());
        let _ = stdout.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_round_trip() {
        let event = Event::BattleEnded {
            mode: Mode::MultiplayerGuest,
            outcome: Outcome::Failed {
                status: "exit status: 101".into(),
            },
        };

        let line = event.to_line() + "\n";

        assert!(line.starts_with(LINE_PREFIX));
        assert_eq!(Event::from_line(&line).unwrap().unwrap(), event);
    }

    #[test]
    fn other_lines_are_not_events() {
        assert!(Event::from_line("INFO battle started").is_none());
    }

    #[test]
    fn malformed_event_line_is_an_error() {
        assert!(Event::from_line("@oc-metrics {").unwrap().is_err());
    }
}
