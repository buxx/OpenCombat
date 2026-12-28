use std::process::ExitStatus;

use oc_metrics::event::{BattleInfo, Event, Mode, Outcome};
use oc_root::battle::ABORTED_EXIT_CODE;

use crate::{
    battle::{Battle, Scenario},
    feedback::Feedback,
};

/// A battle gui was started
pub fn battle_started(
    feedback: &mut Feedback,
    mode: Mode,
    mod_name: &str,
    battle: &Battle,
    scenario: &Scenario,
) {
    let info = BattleInfo {
        mode,
        mod_name: mod_name.to_string(),
        battle: battle.name().to_string(),
        scenario: scenario.name().to_string(),
        map: battle.map().to_string(),
    };
    Event::BattleStarted(info.clone()).emit();
    feedback.battle_started(info);
}

/// The battle gui exited with `exit`
pub fn battle_ended(feedback: &mut Feedback, mode: Mode, exit: &Result<ExitStatus, String>) {
    let outcome = outcome(exit);
    Event::BattleEnded {
        mode,
        outcome: outcome.clone(),
    }
    .emit();
    feedback.battle_ended(outcome);
}

fn outcome(exit: &Result<ExitStatus, String>) -> Outcome {
    match exit {
        Ok(status) if status.success() => Outcome::Finished,
        Ok(status) if status.code() == Some(ABORTED_EXIT_CODE.into()) => Outcome::Aborted,
        Ok(status) => Outcome::Failed {
            status: status.to_string(),
        },
        Err(error) => Outcome::Failed {
            status: error.clone(),
        },
    }
}

/// Tells errors shown to the player, once each
#[derive(Debug, Default)]
pub struct ErrorsReporter {
    /// Errors already told (errors list only grows, until cleared)
    told: usize,
}

impl ErrorsReporter {
    /// Tell `errors` not told yet
    pub fn tell(&mut self, errors: &[String]) {
        for message in self.untold(errors) {
            Event::Error {
                message: message.clone(),
            }
            .emit();
        }
    }

    fn untold<'a>(&mut self, errors: &'a [String]) -> &'a [String] {
        // Cleared by the player since last time
        if errors.len() < self.told {
            self.told = 0;
        }
        let untold = &errors[self.told..];
        self.told = errors.len();
        untold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    #[test]
    fn errors_are_told_once() {
        let mut reporter = ErrorsReporter::default();

        assert_eq!(reporter.untold(&errors(&["a"])), errors(&["a"]));
        assert_eq!(reporter.untold(&errors(&["a", "b"])), errors(&["b"]));
        assert!(reporter.untold(&errors(&["a", "b"])).is_empty());
    }

    #[test]
    fn errors_after_clear_are_told() {
        let mut reporter = ErrorsReporter::default();
        reporter.untold(&errors(&["a", "b"]));

        assert_eq!(reporter.untold(&errors(&["c"])), errors(&["c"]));
    }

    #[cfg(unix)]
    #[test]
    fn outcomes() {
        use std::os::unix::process::ExitStatusExt;
        let status = |code: i32| Ok(ExitStatus::from_raw(code << 8));

        assert_eq!(outcome(&status(0)), Outcome::Finished);
        assert_eq!(outcome(&status(ABORTED_EXIT_CODE.into())), Outcome::Aborted);
        assert!(matches!(outcome(&status(101)), Outcome::Failed { .. }));
        // Killed by a signal (segmentation fault)
        assert!(matches!(
            outcome(&Ok(ExitStatus::from_raw(11))),
            Outcome::Failed { .. }
        ));
    }
}
