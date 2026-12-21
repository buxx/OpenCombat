use std::sync::Once;

use eframe::egui::accesskit::Role;
use egui_kittest::{Harness, kittest::Queryable};
use oc_basecamp::{UI_ZOOM, app::App, page::Page};
use tempfile::TempDir;

static WORKSPACE_CWD: Once = Once::new();

/// Basecamp reads `mods`, `battles` and `maps` relative to the current directory
/// (the workspace root when launched normally). Cargo runs integration tests from
/// the crate folder, so move to the workspace root once for the whole test binary.
fn enter_workspace_root() {
    WORKSPACE_CWD.call_once(|| {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        std::env::set_current_dir(root).expect("enter workspace root");
    });
}

/// A running basecamp with an isolated application folder (games, cache).
/// Keep `_app_dir` alive for the whole test: dropping it deletes the folder.
pub struct Basecamp {
    pub harness: Harness<'static, App>,
    pub _app_dir: TempDir,
}

/// Start basecamp and run frames until the initial loading is done.
#[allow(dead_code)] // Not used by every test binary
pub fn start() -> Basecamp {
    start_with(|app| app)
}

/// Like [`start`], with `configure` applied to the application before it runs.
pub fn start_with(configure: impl FnOnce(App) -> App + 'static) -> Basecamp {
    let app_dir = TempDir::new().expect("create temporary app dir");
    start_in(app_dir, configure)
}

/// Like [`start_with`], in `app_dir` (which may already own player files)
pub fn start_in(app_dir: TempDir, configure: impl FnOnce(App) -> App + 'static) -> Basecamp {
    enter_workspace_root();

    let path = app_dir.path().to_path_buf();

    let mut harness = Harness::builder()
        .with_size(eframe::egui::vec2(1600.0, 1000.0))
        .build_eframe(move |cc| {
            cc.egui_ctx.set_zoom_factor(UI_ZOOM);
            egui_extras::install_image_loaders(&cc.egui_ctx);
            configure(App::with_app_dir(path))
        });
    harness.run();
    assert!(!harness.state().is_loading(), "basecamp still loading");

    Basecamp {
        harness,
        _app_dir: app_dir,
    }
}

/// Select mod `name` (from Home page, where mod list is the only list). Mods are listed with
/// their version ("name vX").
#[allow(dead_code)] // Not used by every test binary
pub fn select_mod(harness: &mut Harness<'static, App>, name: &str) {
    harness.get_by_role(Role::ComboBox).click();
    harness.run_ok();
    let prefix = format!("{name} v");
    harness
        .get_by(|node| node.label().is_some_and(|label| label.starts_with(&prefix)))
        .click();
    harness.run_ok();
}

/// Click each label, checking basecamp shows the expected page after
#[allow(dead_code)] // Not used by every test binary
pub fn click_through(harness: &mut Harness<'static, App>, steps: &[(&str, Page)]) {
    for (label, page) in steps {
        harness.get_by_label(label).click();
        harness.run_ok();
        assert_eq!(
            harness.state().page(),
            *page,
            "after clicking '{label}' (errors: {:?})",
            harness.state().error_messages()
        );
    }
}
