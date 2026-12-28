use std::path::Path;

use oc_metrics::{
    event::{Event, Outcome},
    report::Report,
};
use uuid::Uuid;

use crate::capture::Run;

const HOME: &str = "~";

pub fn report(run: Run, version: &str, home: Option<&Path>) -> Report {
    let went_wrong = !run.exit.is_success()
        || run.events.iter().any(|timed| {
            matches!(
                timed.event,
                Event::Error { .. }
                    | Event::BattleEnded {
                        outcome: Outcome::Failed { .. },
                        ..
                    }
            )
        });
    let anonymize = |text: &str| anonymize(text, home);

    let mut events = run.events;
    for timed in &mut events {
        match &mut timed.event {
            Event::Error { message } => *message = anonymize(message),
            Event::BattleEnded {
                outcome: Outcome::Failed { status },
                ..
            } => *status = anonymize(status),
            Event::BattleStarted(_) | Event::BattleEnded { .. } => {}
        }
    }
    let mut exit = run.exit;
    if let oc_metrics::report::Exit::NotStarted { error } = &mut exit {
        *error = anonymize(error);
    }

    Report {
        id: Uuid::new_v4(),
        version: version.to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        started_at: run.started_at,
        ended_at: run.ended_at,
        exit,
        events,
        output: went_wrong
            .then(|| anonymize(&run.output.text()))
            .filter(|output| !output.is_empty()),
    }
    .bounded()
}

/// `text` without `home` folder path (which contains the user name)
fn anonymize(text: &str, home: Option<&Path>) -> String {
    let Some(home) = home.map(|home| home.display().to_string()) else {
        return text.to_string();
    };
    // A root home ("/") would replace all separators
    if home.trim_matches(['/', '\\']).is_empty() {
        return text.to_string();
    }
    text.replace(&home, HOME)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use oc_metrics::{
        MAX_OUTPUT_SIZE,
        event::{BattleInfo, Mode},
        report::{Exit, TimedEvent},
    };

    use super::*;
    use crate::capture::Tail;

    fn run(exit: Exit, events: Vec<Event>, output: &str) -> Run {
        let mut tail = Tail::new(MAX_OUTPUT_SIZE);
        tail.push(output.to_string());
        Run {
            started_at: Utc::now(),
            ended_at: Utc::now(),
            exit,
            events: events
                .into_iter()
                .map(|event| TimedEvent {
                    at: Utc::now(),
                    event,
                })
                .collect(),
            output: tail,
        }
    }

    fn battle_started() -> Event {
        Event::BattleStarted(BattleInfo {
            mode: Mode::Solo,
            mod_name: "mod1".into(),
            battle: "battle1".into(),
            scenario: "scenario1".into(),
            map: "map1".into(),
        })
    }

    #[test]
    fn output_of_successful_run_is_not_reported() {
        let run = run(Exit::Success, vec![battle_started()], "some output");

        let report = report(run, "1.0.0", None);

        assert_eq!(report.output, None);
        assert_eq!(report.events.len(), 1);
        assert_eq!(report.version, "1.0.0");
    }

    #[test]
    fn output_of_crash_is_reported() {
        let run = run(Exit::Code { code: 101 }, vec![], "panicked");

        let report = report(run, "1.0.0", None);

        assert_eq!(report.output.as_deref(), Some("panicked"));
    }

    #[test]
    fn output_of_battle_crash_is_reported() {
        let failed = Event::BattleEnded {
            mode: Mode::Solo,
            outcome: Outcome::Failed {
                status: "exit status: 101".into(),
            },
        };
        let run = run(Exit::Success, vec![battle_started(), failed], "panicked");

        let report = report(run, "1.0.0", None);

        assert_eq!(report.output.as_deref(), Some("panicked"));
    }

    #[test]
    fn home_folder_is_removed() {
        let error = Event::Error {
            message: "Read '/home/alice/Games/game.ron': denied".into(),
        };
        let run = run(
            Exit::Code { code: 1 },
            vec![error],
            "panicked at /home/alice/src/main.rs",
        );

        let report = report(run, "1.0.0", Some(Path::new("/home/alice")));

        assert_eq!(report.output.as_deref(), Some("panicked at ~/src/main.rs"));
        assert_eq!(
            report.events[0].event,
            Event::Error {
                message: "Read '~/Games/game.ron': denied".into()
            }
        );
    }

    #[test]
    fn root_home_is_not_removed() {
        assert_eq!(anonymize("/usr/bin", Some(Path::new("/"))), "/usr/bin");
    }
}
