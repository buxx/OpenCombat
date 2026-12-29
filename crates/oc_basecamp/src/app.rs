use std::{path::PathBuf, process::Child};

use eframe::egui;
use oc_deployment::deployment::Deployment;
use oc_game::{Game, settings::Settings};
use oc_root::{
    DEFAULT_MOD,
    side::{BySide, Side},
};

use crate::{
    about,
    battle::{self, Battle},
    consent, errors,
    feedback::Feedback,
    launch::AiChoice,
    map::{self, Map},
    metrics::ErrorsReporter,
    minimap,
    mods::{self, ModInfo},
    multiplayer::Multiplayer,
    page::Page,
    pages::PageContext,
    replays::Record,
    upgrade,
};

pub struct App {
    /// Application folder in user home (games, cache)
    app_dir: PathBuf,
    loading: bool,
    page: Page,
    mods: Vec<ModInfo>,
    selected_mod: String,
    show_about: bool,
    battles: Vec<Battle>,
    maps: Vec<Map>,
    games: Vec<Game>,
    current_game: Option<Game>,
    game_name: String,
    selected_battle: Option<usize>,
    selected_scenario: Option<usize>,
    show_all_battles: bool,
    selected_side: Option<Side>,
    deployment: Option<Deployment>,
    squad_slots: Vec<Option<usize>>,
    deaths: BySide<usize>,
    battle_process: Option<Child>,
    battle_args: Vec<String>,
    record: bool,
    ais: BySide<AiChoice>,
    records: Option<Vec<Record>>,
    replay_processes: Vec<Child>,
    errors: Vec<String>,
    show_errors: bool,
    multiplayer: Multiplayer,
    settings: Settings,
    /// Ask the player whether anonymous usage reports can be sent (not answered yet)
    ask_metrics: bool,
    errors_reporter: ErrorsReporter,
    feedback: Feedback,
}

impl App {
    /// Fails if the application folder can't be determined
    pub fn new() -> Result<Self, oc_game::Error> {
        Ok(Self::with_app_dir(oc_game::app_dir()?).asking_metrics())
    }

    /// Build the application using `app_dir` as application folder (games, cache).
    pub fn with_app_dir(app_dir: PathBuf) -> Self {
        let (mods, mut errors) = mods::list();
        if !mods.iter().any(|m| m.name == DEFAULT_MOD) {
            errors.push(format!("Default mod '{DEFAULT_MOD}' not found"));
        }
        let settings = Settings::load(&app_dir).unwrap_or_else(|error| {
            errors.push(format!("Read settings: {error}"));
            Settings::default()
        });

        Self {
            app_dir,
            page: Page::Home,
            mods,
            selected_mod: DEFAULT_MOD.to_string(),
            show_about: false,
            battles: vec![],
            maps: vec![],
            games: vec![],
            current_game: None,
            game_name: String::new(),
            selected_battle: None,
            selected_scenario: None,
            show_all_battles: false,
            selected_side: None,
            deployment: None,
            squad_slots: vec![],
            deaths: BySide::default(),
            battle_process: None,
            battle_args: vec![],
            record: false,
            ais: BySide::default(),
            records: None,
            replay_processes: vec![],
            loading: true,
            errors,
            show_errors: false,
            multiplayer: Multiplayer::default(),
            settings,
            ask_metrics: false,
            errors_reporter: ErrorsReporter::default(),
            feedback: Feedback::default(),
        }
    }

    /// Ask the player whether anonymous usage reports can be sent, if not answered yet
    pub fn asking_metrics(mut self) -> Self {
        self.ask_metrics = self.settings.metrics.is_none();
        self
    }

    /// Whether the player is asked about anonymous usage reports
    pub fn is_asking_metrics(&self) -> bool {
        self.ask_metrics
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Save the player choice about anonymous usage reports
    fn set_metrics(&mut self, allowed: bool) {
        self.settings.metrics = Some(allowed);
        self.save_settings();
    }

    /// Send player comments to `url` (comments endpoint)
    pub fn with_comments_url(mut self, url: &str) -> Self {
        self.feedback = Feedback::new(url.to_string());
        self
    }

    /// Whether the comment modal is shown
    pub fn is_commenting(&self) -> bool {
        self.feedback.is_open()
    }

    fn save_settings(&mut self) {
        if let Err(error) = self.settings.save(&self.app_dir) {
            self.errors.push(format!("Save settings: {error}"));
        }
    }

    pub fn with_battle_args(mut self, args: Vec<String>) -> Self {
        self.battle_args = args;
        self
    }

    /// Relay of hosted local games listens this port (0: any free port)
    pub fn with_local_relay_port(mut self, port: u16) -> Self {
        self.multiplayer.local_relay_port = Some(port);
        self
    }

    /// Lobby code and relay address of the hosted game, if any
    pub fn hosted_lobby(&mut self) -> Option<(String, std::net::SocketAddr)> {
        let host = self.multiplayer.host()?;
        Some((host.lobby.code.0.clone(), host.relay))
    }

    /// Why the last host or join attempt failed
    pub fn multiplayer_error(&self) -> Option<&str> {
        self.multiplayer.error.as_deref()
    }

    /// Saved games (most recent first)
    pub fn games(&self) -> &[Game] {
        &self.games
    }

    /// Game opened by the player, if any
    pub fn current_game(&self) -> Option<&Game> {
        self.current_game.as_ref()
    }

    pub fn page(&self) -> Page {
        self.page
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    pub fn error_messages(&self) -> &[String] {
        &self.errors
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("Quit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Other", |ui| {
                let mut allowed = self.settings.metrics_allowed();
                let toggle = ui
                    .checkbox(&mut allowed, "Send anonymous usage reports")
                    .on_hover_text(consent::DESCRIPTION);
                if toggle.changed() {
                    self.set_metrics(allowed);
                }
                let mut ask_comment = !self.settings.skip_comment_invites;
                let toggle = ui
                    .checkbox(&mut ask_comment, "Ask for a comment after each battle")
                    .on_hover_text("Open the comment window when a battle ends");
                if toggle.changed() {
                    self.settings.skip_comment_invites = !ask_comment;
                    self.save_settings();
                }
                if ui.button("About").clicked() {
                    self.show_about = true;
                    ui.close();
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(format!("OpenCombat v{}", crate::GAME_VERSION));
                ui.hyperlink_to("GitHub", crate::REPOSITORY_URL)
                    .on_hover_text("Open Combat source code");
                if ui
                    .button("💬 Comment")
                    .on_hover_text("Send us a comment about the game")
                    .clicked()
                {
                    self.feedback.open();
                }
            });
        });
    }

    fn navigation(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            self.errors(ui);
            self.breadcrumbs(ui);
            self.mods(ui);
        });
    }

    fn mods(&mut self, ui: &mut egui::Ui) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let selected_text = self
                .mods
                .iter()
                .find(|m| m.name == self.selected_mod)
                .map_or_else(|| self.selected_mod.clone(), ModInfo::label);

            // Mod can only be changed from the Home page
            ui.add_enabled_ui(self.page == Page::Home, |ui| {
                egui::ComboBox::from_id_salt("mod_select")
                    .selected_text(selected_text)
                    .show_ui(ui, |ui| {
                        for mod_ in &self.mods {
                            let value = mod_.name.clone();
                            ui.selectable_value(&mut self.selected_mod, value, mod_.label());
                        }
                    });
            });

            ui.label("Mod");
        });
    }

    fn breadcrumbs(&mut self, ui: &mut egui::Ui) {
        let path = self.page.path();
        let last = path.len() - 1;
        // Once a game is created/opened, its name replaces "New Battle"
        let game_label = self.current_game.as_ref().map(|game| {
            let Game::Battle(battle_game) = game;
            let mod_info = self.mods.iter().find(|m| m.name == battle_game.mod_name);
            crate::game::label(game, mod_info)
        });
        for (i, page) in path.iter().enumerate() {
            let title = match (page, &game_label) {
                (Page::NewBattle, Some(label)) if i != last => label.as_str(),
                _ => page.title(),
            };
            if i == last {
                ui.strong(title);
            } else if self.page.is_battle() {
                ui.label(title);
                ui.label(">");
            } else {
                if ui.link(title).clicked() {
                    if *page == Page::Replays {
                        self.records = None;
                    }
                    self.page = *page;
                }
                ui.label(">");
            }
        }
    }

    fn errors(&mut self, ui: &mut egui::Ui) {
        if !self.errors.is_empty() {
            let icon = egui::RichText::new("⚠").color(ui.visuals().error_fg_color);
            if ui.button(icon).on_hover_text("Errors").clicked() {
                self.show_errors = true;
            }
        }
    }

    fn loading(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.centered_and_justified(|ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading...");
                });
            });
        });

        // Player files saved by previous game versions (before games and minimaps are loaded)
        let report = upgrade::upgrade_all(&self.app_dir);
        for upgraded in report.upgraded {
            println!("{upgraded}");
        }
        self.errors.extend(report.errors);

        let (battles, errors) = battle::load_all();
        self.battles = battles;
        self.errors.extend(errors);
        minimap::generate_all(&self.app_dir, &self.battles, &self.mods, &mut self.errors);

        let (maps, errors) = map::load_all(&self.mods);
        self.maps = maps;
        self.errors.extend(errors);

        let (games, errors) = oc_game::load_all(&self.app_dir);
        self.games = games;
        self.errors.extend(errors);

        self.loading = false;
        ui.ctx().request_repaint();
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("navigation").show(ui, |ui| self.navigation(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            let mut ctx = PageContext {
                app_dir: &self.app_dir,
                battles: &self.battles,
                maps: &self.maps,
                games: &mut self.games,
                current_game: &mut self.current_game,
                game_name: &mut self.game_name,
                errors: &mut self.errors,
                show_errors: &mut self.show_errors,
                selected_battle: &mut self.selected_battle,
                selected_scenario: &mut self.selected_scenario,
                show_all_battles: &mut self.show_all_battles,
                selected_side: &mut self.selected_side,
                deployment: &mut self.deployment,
                squad_slots: &mut self.squad_slots,
                deaths: &mut self.deaths,
                battle_process: &mut self.battle_process,
                battle_args: &self.battle_args,
                record: &mut self.record,
                ais: &mut self.ais,
                records: &mut self.records,
                replay_processes: &mut self.replay_processes,
                multiplayer: &mut self.multiplayer,
                feedback: &mut self.feedback,
                mods: &self.mods,
                selected_mod: &self.selected_mod,
            };
            if let Some(next) = self.page.show(ui, &mut ctx) {
                // New page must be drawn now, not at next user input (like a redirection)
                if next != self.page {
                    ui.ctx().request_repaint();
                    // Reload records when entering replays page (new battles can be recorded)
                    if next == Page::Replays {
                        self.records = None;
                    }
                }
                self.page = next;
            }
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("menu_bar").show(ui, |ui| self.menu_bar(ui));
        // Forget ended replays (and release their process)
        self.replay_processes
            .retain_mut(|child| matches!(child.try_wait(), Ok(None)));

        if self.loading {
            self.loading(ui);
        } else {
            self.show(ui);
        }

        if self.show_errors && errors::show(ui.ctx(), &mut self.show_errors, &self.errors) {
            self.errors.clear();
            self.errors_reporter = ErrorsReporter::default();
            self.show_errors = false;
        }
        self.errors_reporter.tell(&self.errors);

        if self.ask_metrics
            && let Some(allowed) = consent::ask(ui.ctx())
        {
            self.set_metrics(allowed);
            self.ask_metrics = false;
        }

        if self.show_about {
            about::show(ui.ctx(), &mut self.show_about);
        }

        // Not over the first start question
        if !self.ask_metrics {
            self.feedback.invite(!self.settings.skip_comment_invites);
        }
        if self
            .feedback
            .show(ui.ctx(), &mut self.settings.skip_comment_invites)
        {
            self.save_settings();
        }
    }
}
