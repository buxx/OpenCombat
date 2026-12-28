use std::{
    net::IpAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    response::Html,
    routing::{get, post},
};
use chrono::Utc;

use crate::{
    COMMENTS_PATH, DEFAULT_PORT, MAX_REPORT_SIZE, REPORTS_PATH, comment::Comment, report::Report,
};

pub mod db;
mod page;
pub mod summary;

use db::Database;
use summary::Summary;

#[derive(clap::Parser, Debug, Clone)]
#[command(version, about = "Open Combat anonymous usage reports server", long_about = None)]
pub struct Config {
    #[arg(long, default_value = "0.0.0.0")]
    pub address: IpAddr,
    #[arg(long, default_value_t = DEFAULT_PORT)]
    pub port: u16,
    /// SQLite database file (created when missing)
    #[arg(long, default_value = "oc_metrics.sqlite3")]
    pub database: PathBuf,
}

type Shared = Arc<Mutex<Database>>;

pub fn router(database: Database) -> Router {
    Router::new()
        .route("/", get(summary_page))
        .route(REPORTS_PATH, post(receive))
        .route(COMMENTS_PATH, post(receive_comment))
        .route("/health", get(|| async { "ok" }))
        .layer(DefaultBodyLimit::max(MAX_REPORT_SIZE))
        .with_state(Arc::new(Mutex::new(database)))
}

async fn receive(State(database): State<Shared>, Json(report): Json<Report>) -> StatusCode {
    stored_status(
        "report",
        with_database(database, move |db| db.insert(&report, Utc::now())).await,
    )
}

async fn receive_comment(
    State(database): State<Shared>,
    Json(comment): Json<Comment>,
) -> StatusCode {
    if comment.text.trim().is_empty() {
        return StatusCode::UNPROCESSABLE_ENTITY;
    }
    stored_status(
        "comment",
        with_database(database, move |db| db.insert_comment(&comment, Utc::now())).await,
    )
}

async fn summary_page(State(database): State<Shared>) -> Result<Html<String>, StatusCode> {
    match with_database(database, |db| Summary::load(db.connection())).await {
        Ok(Ok(summary)) => Ok(Html(page::render(&summary))),
        Ok(Err(error)) => {
            tracing::error!("Load summary: {error}");
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
        Err(error) => {
            tracing::error!("Load summary task: {error}");
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Run `job` with the database, out of the async runtime threads
async fn with_database<T: Send + 'static>(
    database: Shared,
    job: impl FnOnce(&mut Database) -> T + Send + 'static,
) -> Result<T, tokio::task::JoinError> {
    tokio::task::spawn_blocking(move || {
        let mut database = database.lock().unwrap_or_else(|e| e.into_inner());
        job(&mut database)
    })
    .await
}

/// Response status of a storage of `what` (false: it was already stored)
fn stored_status(
    what: &str,
    stored: Result<rusqlite::Result<bool>, tokio::task::JoinError>,
) -> StatusCode {
    match stored {
        Ok(Ok(true)) => StatusCode::CREATED,
        // Already received (sent again)
        Ok(Ok(false)) => StatusCode::OK,
        Ok(Err(error)) => {
            tracing::error!("Store {what}: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        }
        Err(error) => {
            tracing::error!("Store {what} task: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    use uuid::Uuid;

    use super::*;
    use crate::report::Exit;

    fn report() -> Report {
        Report {
            id: Uuid::new_v4(),
            version: "1.2.3".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            started_at: Utc::now(),
            ended_at: Utc::now(),
            exit: Exit::Success,
            events: vec![],
            output: None,
        }
    }

    async fn post(router: &Router, body: impl Into<Body>) -> StatusCode {
        post_to(router, REPORTS_PATH, body).await
    }

    async fn post_to(router: &Router, path: &str, body: impl Into<Body>) -> StatusCode {
        let request = Request::post(path)
            .header("content-type", "application/json")
            .body(body.into())
            .unwrap();
        router.clone().oneshot(request).await.unwrap().status()
    }

    #[tokio::test]
    async fn report_is_created_then_already_known() {
        let router = router(Database::in_memory().unwrap());
        let body = serde_json::to_string(&report()).unwrap();

        assert_eq!(post(&router, body.clone()).await, StatusCode::CREATED);
        assert_eq!(post(&router, body).await, StatusCode::OK);
    }

    #[tokio::test]
    async fn malformed_report_is_refused() {
        let router = router(Database::in_memory().unwrap());

        let status = post(&router, r#"{"id": "nope"}"#).await;

        assert!(status.is_client_error(), "{status}");
    }

    #[tokio::test]
    async fn too_big_report_is_refused() {
        let router = router(Database::in_memory().unwrap());
        let mut report = report();
        report.output = Some("x".repeat(MAX_REPORT_SIZE));

        let status = post(&router, serde_json::to_string(&report).unwrap()).await;

        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn comment_is_created_then_shown() {
        let router = router(Database::in_memory().unwrap());
        let comment = Comment::new("1.2.3", "Love the <tanks>", None);

        let status = post_to(
            &router,
            COMMENTS_PATH,
            serde_json::to_string(&comment).unwrap(),
        )
        .await;

        assert_eq!(status, StatusCode::CREATED);
        let response = router
            .clone()
            .oneshot(Request::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8(body.to_vec()).unwrap();
        assert!(html.contains("Love the &lt;tanks&gt;"), "{html}");
    }

    #[tokio::test]
    async fn empty_comment_is_refused() {
        let router = router(Database::in_memory().unwrap());
        let comment = Comment::new("1.2.3", "   ", None);

        let status = post_to(
            &router,
            COMMENTS_PATH,
            serde_json::to_string(&comment).unwrap(),
        )
        .await;

        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}
