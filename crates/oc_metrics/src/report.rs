use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{MAX_EVENTS, MAX_OUTPUT_SIZE, MAX_TEXT_SIZE, event::Event};

/// One run of the game (from its start to its exit). Holds nothing identifying the player: its
/// id is random for each run, file paths of output are made relative to the user home.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// Random, for each run (a report sent twice is stored once)
    pub id: Uuid,
    /// Game version
    pub version: String,
    /// Operating system (like `linux`, `windows`)
    pub os: String,
    /// CPU architecture (like `x86_64`)
    pub arch: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub exit: Exit,
    /// What the game told while running (battles, errors), in order
    pub events: Vec<TimedEvent>,
    /// End of the game output (standard output and error, game processes it started included)
    /// when the game crashed or reported errors
    pub output: Option<String>,
}

/// How the game ended
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Exit {
    /// Exited normally
    Success,
    /// Exited with an error code
    Code { code: i32 },
    /// Killed by a signal (like a segmentation fault)
    Signal { signal: i32 },
    /// Unknown exit status
    Unknown,
    /// Could not be started
    NotStarted { error: String },
}

impl Exit {
    pub fn is_success(&self) -> bool {
        matches!(self, Exit::Success)
    }

    /// Name stored in database
    pub fn kind(&self) -> &'static str {
        match self {
            Exit::Success => "success",
            Exit::Code { .. } => "code",
            Exit::Signal { .. } => "signal",
            Exit::Unknown => "unknown",
            Exit::NotStarted { .. } => "not_started",
        }
    }

    /// Exit code or signal, if any
    pub fn value(&self) -> Option<i32> {
        match self {
            Exit::Code { code } => Some(*code),
            Exit::Signal { signal } => Some(*signal),
            _ => None,
        }
    }
}

impl From<std::process::ExitStatus> for Exit {
    fn from(status: std::process::ExitStatus) -> Self {
        if status.success() {
            return Exit::Success;
        }
        if let Some(code) = status.code() {
            return Exit::Code { code };
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            if let Some(signal) = status.signal() {
                return Exit::Signal { signal };
            }
        }
        Exit::Unknown
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimedEvent {
    /// When the launcher received it
    pub at: DateTime<Utc>,
    pub event: Event,
}

impl Report {
    /// Same report, with its sizes kept under the limits accepted by the server
    pub fn bounded(mut self) -> Self {
        if self.events.len() > MAX_EVENTS {
            // Keep the last ones (closest to a crash)
            self.events.drain(..self.events.len() - MAX_EVENTS);
        }
        for timed in &mut self.events {
            timed.event.truncate(MAX_TEXT_SIZE);
        }
        if let Some(output) = &mut self.output {
            *output = tail(output, MAX_OUTPUT_SIZE).to_string();
        }
        if let Exit::NotStarted { error } = &mut self.exit {
            truncate(error, MAX_TEXT_SIZE);
        }
        self
    }
}

/// Last `max` bytes (at most) of `text`, cut at a char boundary
pub fn tail(text: &str, max: usize) -> &str {
    let mut start = text.len().saturating_sub(max);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// Cut `text` to `max` bytes (at most), at a char boundary
pub fn truncate(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{BattleInfo, Mode};

    fn report(events: Vec<Event>, output: Option<String>) -> Report {
        Report {
            id: Uuid::new_v4(),
            version: "0.0.0".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            started_at: Utc::now(),
            ended_at: Utc::now(),
            exit: Exit::Success,
            events: events
                .into_iter()
                .map(|event| TimedEvent {
                    at: Utc::now(),
                    event,
                })
                .collect(),
            output,
        }
    }

    #[test]
    fn tail_keeps_end_at_char_boundary() {
        assert_eq!(tail("abcdef", 3), "def");
        assert_eq!(tail("ab", 3), "ab");
        // "é" is 2 bytes: cutting inside it moves the start after it
        assert_eq!(tail("aéb", 2), "b");
    }

    #[test]
    fn truncate_at_char_boundary() {
        let mut text = "aéb".to_string();
        truncate(&mut text, 2);
        assert_eq!(text, "a");
    }

    #[test]
    fn bounded_keeps_last_events_and_output_end() {
        let errors = (0..MAX_EVENTS + 10)
            .map(|i| Event::Error {
                message: i.to_string(),
            })
            .collect();
        let output = "x".repeat(MAX_OUTPUT_SIZE) + "end";

        let bounded = report(errors, Some(output)).bounded();

        assert_eq!(bounded.events.len(), MAX_EVENTS);
        assert_eq!(
            bounded.events[0].event,
            Event::Error {
                message: "10".into()
            }
        );
        let output = bounded.output.unwrap();
        assert_eq!(output.len(), MAX_OUTPUT_SIZE);
        assert!(output.ends_with("end"));
    }

    #[test]
    fn bounded_truncates_event_texts() {
        let info = BattleInfo {
            mode: Mode::Solo,
            mod_name: "m".repeat(MAX_TEXT_SIZE + 1),
            battle: "b".into(),
            scenario: "s".into(),
            map: "map".into(),
        };

        let bounded = report(vec![Event::BattleStarted(info)], None).bounded();

        let Event::BattleStarted(info) = &bounded.events[0].event else {
            panic!("Battle started event expected");
        };
        assert_eq!(info.mod_name.len(), MAX_TEXT_SIZE);
    }

    #[test]
    fn json_round_trip() {
        let mut report = report(
            vec![Event::Error {
                message: "oops".into(),
            }],
            Some("output".into()),
        );
        report.exit = Exit::Signal { signal: 11 };

        let json = serde_json::to_string(&report).unwrap();

        assert_eq!(serde_json::from_str::<Report>(&json).unwrap(), report);
    }
}
