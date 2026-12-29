//! Reports sent by the launcher are stored by the metrics server
use std::net::SocketAddr;

use chrono::Utc;
use oc_metrics::{
    REPORTS_PATH,
    event::{Event, Mode, Outcome},
    report::{Exit, Report, TimedEvent},
    server::{Options, db::Database, router},
};
use uuid::Uuid;

/// Serve a metrics server storing in `path`, in background
fn serve(path: std::path::PathBuf) -> SocketAddr {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            sender.send(listener.local_addr().unwrap()).unwrap();
            let database = Database::open(&path).unwrap();
            axum::serve(listener, router(database, Options::default())).await.unwrap();
        });
    });
    receiver.recv().unwrap()
}

#[test]
fn sent_report_is_stored() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("metrics.sqlite3");
    let address = serve(path.clone());
    let report = Report {
        id: Uuid::new_v4(),
        version: "1.0.0".into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        started_at: Utc::now(),
        ended_at: Utc::now(),
        exit: Exit::Success,
        events: vec![TimedEvent {
            at: Utc::now(),
            event: Event::BattleEnded {
                mode: Mode::Solo,
                outcome: Outcome::Aborted,
            },
        }],
        output: None,
    };

    oc_launcher::send::send(&format!("http://{address}{REPORTS_PATH}"), &report).unwrap();

    assert_eq!(Database::open(&path).unwrap().reports_count().unwrap(), 1);
}

#[test]
fn unreachable_server_is_an_error() {
    let report = Report {
        id: Uuid::new_v4(),
        version: "1.0.0".into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        started_at: Utc::now(),
        ended_at: Utc::now(),
        exit: Exit::Unknown,
        events: vec![],
        output: None,
    };

    // Port 9 (discard) is not served in tests environments
    assert!(oc_launcher::send::send("http://127.0.0.1:9/v1/reports", &report).is_err());
}
