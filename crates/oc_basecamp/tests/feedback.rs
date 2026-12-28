//! Player comments written from the menu bar button are stored by the metrics server
mod common;

use std::{net::SocketAddr, path::PathBuf, time::Duration};

use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use oc_metrics::{
    COMMENTS_PATH,
    server::{Options, db::Database, router},
};

/// Serve a metrics server storing in `path`, in background
fn serve(path: PathBuf) -> SocketAddr {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            sender.send(listener.local_addr().unwrap()).unwrap();
            let database = Database::open(&path).unwrap();
            axum::serve(listener, router(database, Options::default()))
                .await
                .unwrap();
        });
    });
    receiver.recv().unwrap()
}

#[test]
fn comment_from_menu_bar_is_sent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("metrics.sqlite3");
    let url = format!("http://{}{COMMENTS_PATH}", serve(path.clone()));
    let mut basecamp = common::start_with(move |app| app.with_comments_url(&url));
    let harness = &mut basecamp.harness;

    harness.get_by_label("💬 Comment").click();
    harness.run_ok();
    assert!(harness.state().is_commenting());
    harness.get_by_role(Role::MultilineTextInput).focus();
    harness.run_ok();
    harness
        .get_by_role(Role::MultilineTextInput)
        .type_text("Nice tanks");
    harness.run_ok();
    harness.get_by_label("Send").click();

    // Sent from another thread
    let mut sent = false;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(50));
        harness.step();
        if harness
            .query_by_label("Thank you, your comment was sent!")
            .is_some()
        {
            sent = true;
            break;
        }
    }
    assert!(sent, "comment not sent");
    assert_eq!(Database::open(&path).unwrap().comments_count().unwrap(), 1);

    // Frames settled after the steps above, before clicking
    harness.run_ok();
    harness.get_by_label("Close").click();
    harness.run_ok();
    assert!(!harness.state().is_commenting());
}
