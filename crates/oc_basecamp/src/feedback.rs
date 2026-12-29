use std::{
    sync::mpsc::{Receiver, TryRecvError},
    time::Duration,
};

use eframe::egui;
use oc_metrics::{
    comment::{Comment, CommentedBattle},
    event::{BattleInfo, Mode, Outcome},
};

const TIMEOUT: Duration = Duration::from_secs(10);
/// Set to send comments to another server (comments endpoint url)
pub const URL_ENV: &str = "OC_COMMENTS_URL";

pub struct Feedback {
    /// Comments endpoint
    url: String,
    /// Last played battle (its outcome once ended)
    last_battle: Option<CommentedBattle>,
    /// A battle ended since the last invitation
    invite: bool,
    modal: Option<Draft>,
}

/// Comment being written (shown modal)
struct Draft {
    text: String,
    /// Battle sent with the comment, if any
    battle: Option<CommentedBattle>,
    with_battle: bool,
    /// Opened at the end of a battle
    after_battle: bool,
    state: State,
}

enum State {
    Writing,
    Sending(Receiver<Result<(), String>>),
    Sent,
    Failed(String),
}

impl Default for Feedback {
    fn default() -> Self {
        Self::new(
            std::env::var(URL_ENV).unwrap_or_else(|_| oc_metrics::DEFAULT_COMMENTS_URL.into()),
        )
    }
}

impl Feedback {
    pub fn new(url: String) -> Self {
        Self {
            url,
            last_battle: None,
            invite: false,
            modal: None,
        }
    }

    pub fn battle_started(&mut self, info: BattleInfo) {
        self.last_battle = Some(CommentedBattle {
            info,
            outcome: None,
        });
    }

    pub fn battle_ended(&mut self, outcome: Outcome) {
        if let Some(battle) = &mut self.last_battle {
            battle.outcome = Some(outcome);
        }
        self.invite = true;
    }

    /// Open the modal (from the menu bar button)
    pub fn open(&mut self) {
        self.open_modal(false);
    }

    pub fn is_open(&self) -> bool {
        self.modal.is_some()
    }

    /// Open the modal if a battle ended since the last time (and `invite` is allowed)
    pub fn invite(&mut self, invite: bool) {
        if std::mem::take(&mut self.invite) && invite && self.modal.is_none() {
            self.open_modal(true);
        }
    }

    fn open_modal(&mut self, after_battle: bool) {
        self.modal = Some(Draft {
            text: String::new(),
            battle: self.last_battle.clone(),
            with_battle: true,
            after_battle,
            state: State::Writing,
        });
    }

    /// Show the modal, if open. `skip_invites` is the player choice to not be asked after battles:
    /// true is returned when it was changed.
    pub fn show(&mut self, ctx: &egui::Context, skip_invites: &mut bool) -> bool {
        let Some(draft) = &mut self.modal else {
            return false;
        };
        draft.poll(ctx);

        let mut close = false;
        let mut skip_changed = false;
        let response = egui::Modal::new(egui::Id::new("feedback")).show(ctx, |ui| {
            ui.set_width(500.0);
            if draft.after_battle {
                ui.heading("How was this battle?");
            } else {
                ui.heading("Comment the game");
            }
            ui.add_space(4.0);
            ui.label(
                "Open Combat is an alpha game: your comments help a lot to improve it. Bugs, \
                 ideas, what you liked or not... Anything is welcome!",
            );
            ui.horizontal_wrapped(|ui| {
                ui.label("See what is already planned in the");
                ui.hyperlink_to("roadmap", crate::ROADMAP_URL);
                ui.label(": tell us what your priorities are!");
            });
            ui.add_space(8.0);

            match &draft.state {
                State::Sent => {
                    ui.label("Thank you, your comment was sent!");
                    ui.add_space(8.0);
                    close = ui.button("Close").clicked();
                    return;
                }
                State::Sending(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Sending...");
                    });
                    return;
                }
                State::Writing | State::Failed(_) => {}
            }

            if let Some(battle) = &draft.battle {
                ui.checkbox(
                    &mut draft.with_battle,
                    format!("About battle: {}", battle_label(battle)),
                );
            }
            ui.add(
                egui::TextEdit::multiline(&mut draft.text)
                    .hint_text("Your comment")
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            ui.weak(
                "Sent with your comment: game version, operating system and, if checked, the \
                 battle above. Nothing identifying you.",
            );
            if let State::Failed(error) = &draft.state {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("Comment not sent: {error}"),
                );
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let can_send = !draft.text.trim().is_empty();
                if ui
                    .add_enabled(can_send, egui::Button::new("Send"))
                    .clicked()
                {
                    draft.send(&self.url, ctx);
                }
                let cancel = if draft.after_battle {
                    "Not now"
                } else {
                    "Cancel"
                };
                close = ui.button(cancel).clicked();
                if draft.after_battle {
                    let mut ask = !*skip_invites;
                    if ui.checkbox(&mut ask, "Ask after each battle").changed() {
                        *skip_invites = !ask;
                        skip_changed = true;
                    }
                }
            });
        });

        // Escape key or click outside, except while sending
        let sending = matches!(draft.state, State::Sending(_));
        if close || (response.should_close() && !sending) {
            self.modal = None;
        }
        skip_changed
    }
}

impl Draft {
    fn send(&mut self, url: &str, ctx: &egui::Context) {
        let battle = self.battle.clone().filter(|_| self.with_battle);
        let comment = Comment::new(crate::GAME_VERSION, &self.text, battle).bounded();
        let (sender, receiver) = std::sync::mpsc::channel();
        let url = url.to_string();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Nothing to do if the modal was closed meanwhile
            let _ = sender.send(send(&url, &comment));
            ctx.request_repaint();
        });
        self.state = State::Sending(receiver);
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let State::Sending(receiver) = &self.state else {
            return;
        };
        self.state = match receiver.try_recv() {
            Ok(Ok(())) => State::Sent,
            Ok(Err(error)) => State::Failed(error),
            Err(TryRecvError::Disconnected) => State::Failed("Sending stopped".into()),
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
        };
    }
}

fn send(url: &str, comment: &Comment) -> Result<(), String> {
    reqwest::blocking::Client::builder()
        .timeout(TIMEOUT)
        .build()
        .map_err(|e| e.to_string())?
        .post(url)
        .json(comment)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Like "Battle / Scenario (solo, finished)"
fn battle_label(battle: &CommentedBattle) -> String {
    let info = &battle.info;
    let mode = match info.mode {
        Mode::Solo => "solo",
        Mode::MultiplayerHost | Mode::MultiplayerGuest => "multiplayer",
    };
    let outcome = match &battle.outcome {
        None => "in progress",
        Some(Outcome::Finished) => "finished",
        Some(Outcome::Aborted) => "left before end",
        Some(Outcome::Failed { .. }) => "crashed",
    };
    format!("{} / {} ({mode}, {outcome})", info.battle, info.scenario)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> BattleInfo {
        BattleInfo {
            mode: Mode::Solo,
            mod_name: "mod1".into(),
            battle: "Battle".into(),
            scenario: "Scenario".into(),
            map: "map1".into(),
        }
    }

    #[test]
    fn ended_battle_invites_once() {
        let mut feedback = Feedback::new(String::new());
        feedback.battle_started(info());
        feedback.battle_ended(Outcome::Aborted);

        feedback.invite(true);

        assert!(feedback.is_open());
        let draft = feedback.modal.take().unwrap();
        assert!(draft.after_battle);
        assert_eq!(
            draft.battle.unwrap().outcome,
            Some(Outcome::Aborted),
            "Comment is about the ended battle"
        );
        feedback.invite(true);
        assert!(!feedback.is_open());
    }

    #[test]
    fn refused_invitations_are_not_shown() {
        let mut feedback = Feedback::new(String::new());
        feedback.battle_started(info());
        feedback.battle_ended(Outcome::Finished);

        feedback.invite(false);

        assert!(!feedback.is_open());
    }

    #[test]
    fn no_invitation_without_ended_battle() {
        let mut feedback = Feedback::new(String::new());
        feedback.battle_started(info());

        feedback.invite(true);

        assert!(!feedback.is_open());
    }

    #[test]
    fn battle_label_tells_mode_and_outcome() {
        let battle = CommentedBattle {
            info: info(),
            outcome: Some(Outcome::Failed {
                status: "101".into(),
            }),
        };

        assert_eq!(battle_label(&battle), "Battle / Scenario (solo, crashed)");
    }
}
