//! Upgrade every player file (games, world states, records, cache) to the current game version.
//!
//! Usage: `oc_upgrade [APP_DIR]` (default: the application folder in user home). Basecamp does
//! the same at start.

use std::{path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    let app_dir = match std::env::args_os().nth(1) {
        Some(dir) => PathBuf::from(dir),
        None => match oc_game::app_dir() {
            Ok(dir) => dir,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        },
    };

    println!("Upgrade player files of '{}'", app_dir.display());
    let report = oc_basecamp::upgrade::upgrade_all(&app_dir);
    for upgraded in &report.upgraded {
        println!("{upgraded}");
    }
    for error in &report.errors {
        eprintln!("Error: {error}");
    }
    println!(
        "{} upgraded, {} error(s)",
        report.upgraded.len(),
        report.errors.len()
    );

    if report.errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
