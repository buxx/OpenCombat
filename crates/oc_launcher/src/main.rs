use std::process::{Command, ExitCode};

use oc_game::settings::Settings;
use oc_launcher::{BASECAMP_BIN, bin, capture, report, send, url};
use oc_metrics::report::Exit;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let mut command = Command::new(bin(BASECAMP_BIN));
    command.args(std::env::args_os().skip(1));

    let run = capture::run(command);
    let code = exit_code(&run.exit);

    if metrics_allowed() {
        let home = oc_game::home_dir();
        let report = report::report(run, VERSION, home.as_deref());
        if let Err(error) = send::send(&url(), &report) {
            eprintln!("Send anonymous usage report: {error}");
        }
    }

    ExitCode::from(code)
}

fn metrics_allowed() -> bool {
    let settings = oc_game::app_dir().and_then(|app_dir| Settings::load(&app_dir));
    match settings {
        Ok(settings) => settings.metrics_allowed(),
        Err(error) => {
            eprintln!("Read settings: {error}");
            false
        }
    }
}

fn exit_code(exit: &Exit) -> u8 {
    match exit {
        Exit::Success => 0,
        Exit::Code { code } => (*code & 0xff) as u8,
        Exit::Signal { signal } => (128 + *signal).clamp(0, 255) as u8,
        Exit::Unknown | Exit::NotStarted { .. } => 1,
    }
}
