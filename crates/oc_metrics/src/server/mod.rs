use std::{
    net::IpAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::Utc;
use tower_http::timeout::{RequestBodyTimeoutLayer, TimeoutLayer};

use crate::{
    COMMENTS_PATH, DEFAULT_PORT, MAX_COMMENT_REQUEST_SIZE, MAX_REPORT_SIZE, REPORTS_PATH,
    comment::Comment, report::Report,
};

pub mod db;
mod page;
pub mod summary;

use db::Database;
use summary::Summary;

/// Most time to receive a request body
pub const BODY_TIMEOUT: Duration = Duration::from_secs(10);
/// Most time to answer a request
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Default most age of the summary page (seconds)
pub const SUMMARY_REFRESH: u64 = 60;

/// Headers of the summary page: nothing but its own inline style is loaded or run, it can't be
/// framed, it is not kept by caches (it is behind a password)
const PAGE_HEADERS: [(header::HeaderName, &str); 5] = [
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; \
         frame-ancestors 'none'",
    ),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::REFERRER_POLICY, "no-referrer"),
    (header::CACHE_CONTROL, "no-store"),
];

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
    /// Login of the summary page (without login and password, the page is not served)
    #[arg(long, env = "OC_METRICS_LOGIN")]
    pub login: Option<String>,
    /// Password of the summary page
    #[arg(long, env = "OC_METRICS_PASSWORD", hide_env_values = true)]
    pub password: Option<String>,
    /// Most age of the summary page (seconds): it is computed again after it
    #[arg(long, default_value_t = SUMMARY_REFRESH)]
    pub summary_refresh: u64,
}

impl Config {
    pub fn options(&self) -> Result<Options, String> {
        let credentials = match (&self.login, &self.password) {
            (Some(login), Some(password)) => Some(Credentials::new(login, password)?),
            (None, None) => None,
            _ => return Err("Login and password must be given together".into()),
        };
        Ok(Options {
            credentials,
            summary_refresh: Duration::from_secs(self.summary_refresh),
            ..Default::default()
        })
    }
}

/// Login and password of the summary page (HTTP basic authentication)
#[derive(Clone)]
pub struct Credentials {
    /// Expected `Authorization` header value
    authorization: Arc<[u8]>,
}

impl Credentials {
    pub fn new(login: &str, password: &str) -> Result<Self, String> {
        if login.is_empty() || login.contains(':') {
            return Err("Login must be non empty, without ':'".into());
        }
        if password.is_empty() {
            return Err("Password must be non empty".into());
        }
        let authorization = format!("Basic {}", STANDARD.encode(format!("{login}:{password}")));
        Ok(Self {
            authorization: authorization.into_bytes().into(),
        })
    }

    fn accept(&self, headers: &HeaderMap) -> bool {
        headers
            .get(header::AUTHORIZATION)
            .is_some_and(|value| constant_time_eq(value.as_bytes(), &self.authorization))
    }
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credentials(..)")
    }
}

/// Equality of `a` and `b`, in a time not telling where they differ
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Summary page credentials (none: the page is not served)
    pub credentials: Option<Credentials>,
    /// Most age of the summary page
    pub summary_refresh: Duration,
    pub body_timeout: Duration,
    pub request_timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            credentials: None,
            summary_refresh: Duration::from_secs(SUMMARY_REFRESH),
            body_timeout: BODY_TIMEOUT,
            request_timeout: REQUEST_TIMEOUT,
        }
    }
}

type Shared = Arc<Mutex<Database>>;

#[derive(Clone)]
struct AppState {
    database: Shared,
    credentials: Option<Credentials>,
    page: Arc<PageCache>,
}

/// Last rendered summary page: it is computed at most once per `refresh` (its queries read the
/// whole database)
struct PageCache {
    refresh: Duration,
    page: tokio::sync::Mutex<Option<(Instant, Bytes)>>,
}

impl PageCache {
    async fn get(&self, database: &Shared) -> Result<Bytes, String> {
        // Held while computing: concurrent requests wait for this computation
        let mut page = self.page.lock().await;
        if let Some((at, html)) = &*page
            && at.elapsed() < self.refresh
        {
            return Ok(html.clone());
        }
        let summary = with_database(database.clone(), |db| Summary::load(db.connection()))
            .await
            .map_err(|e| format!("Load summary task: {e}"))?
            .map_err(|e| format!("Load summary: {e}"))?;
        let html = Bytes::from(page::render(&summary));
        *page = Some((Instant::now(), html.clone()));
        Ok(html)
    }
}

pub fn router(database: Database, options: Options) -> Router {
    let state = AppState {
        database: Arc::new(Mutex::new(database)),
        credentials: options.credentials,
        page: Arc::new(PageCache {
            refresh: options.summary_refresh,
            page: tokio::sync::Mutex::new(None),
        }),
    };
    Router::new()
        .route("/", get(summary_page))
        .route(
            REPORTS_PATH,
            post(receive).layer(DefaultBodyLimit::max(MAX_REPORT_SIZE)),
        )
        .route(
            COMMENTS_PATH,
            post(receive_comment).layer(DefaultBodyLimit::max(MAX_COMMENT_REQUEST_SIZE)),
        )
        .route("/health", get(|| async { "ok" }))
        .layer(RequestBodyTimeoutLayer::new(options.body_timeout))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            options.request_timeout,
        ))
        .with_state(state)
}

async fn receive(State(state): State<AppState>, Json(report): Json<Report>) -> StatusCode {
    stored_status(
        "report",
        with_database(state.database, move |db| db.insert(&report, Utc::now())).await,
    )
}

async fn receive_comment(
    State(state): State<AppState>,
    Json(comment): Json<Comment>,
) -> StatusCode {
    if comment.text.trim().is_empty() {
        return StatusCode::UNPROCESSABLE_ENTITY;
    }
    stored_status(
        "comment",
        with_database(state.database, move |db| {
            db.insert_comment(&comment, Utc::now())
        })
        .await,
    )
}

async fn summary_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(credentials) = &state.credentials else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !credentials.accept(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            [(
                header::WWW_AUTHENTICATE,
                "Basic realm=\"oc_metrics\", charset=\"UTF-8\"",
            )],
        )
            .into_response();
    }
    match state.page.get(&state.database).await {
        Ok(html) => (PAGE_HEADERS, Html(html)).into_response(),
        Err(error) => {
            tracing::error!("{error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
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
    use crate::{MAX_COMMENT_SIZE, report::Exit};

    const LOGIN: &str = "admin";
    const PASSWORD: &str = "secret";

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

    fn options() -> Options {
        Options {
            credentials: Some(Credentials::new(LOGIN, PASSWORD).unwrap()),
            ..Default::default()
        }
    }

    fn server(options: Options) -> Router {
        router(Database::in_memory().unwrap(), options)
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

    async fn post_comment(router: &Router, text: &str) -> StatusCode {
        let comment = Comment::new("1.2.3", text, None);
        post_to(
            router,
            COMMENTS_PATH,
            serde_json::to_string(&comment).unwrap(),
        )
        .await
    }

    /// Get the summary page, with `authorization` header value if any
    async fn page(router: &Router, authorization: Option<&str>) -> Response {
        let mut request = Request::get("/");
        if let Some(authorization) = authorization {
            request = request.header(header::AUTHORIZATION, authorization);
        }
        router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    fn basic(login: &str, password: &str) -> String {
        format!("Basic {}", STANDARD.encode(format!("{login}:{password}")))
    }

    async fn page_html(router: &Router) -> String {
        let response = page(router, Some(&basic(LOGIN, PASSWORD))).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        String::from_utf8(body.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn report_is_created_then_already_known() {
        let router = server(options());
        let body = serde_json::to_string(&report()).unwrap();

        assert_eq!(post(&router, body.clone()).await, StatusCode::CREATED);
        assert_eq!(post(&router, body).await, StatusCode::OK);
    }

    #[tokio::test]
    async fn malformed_report_is_refused() {
        let router = server(options());

        let status = post(&router, r#"{"id": "nope"}"#).await;

        assert!(status.is_client_error(), "{status}");
    }

    #[tokio::test]
    async fn too_big_report_is_refused() {
        let router = server(options());
        let mut report = report();
        report.output = Some("x".repeat(MAX_REPORT_SIZE));

        let status = post(&router, serde_json::to_string(&report).unwrap()).await;

        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn too_big_comment_is_refused() {
        let router = server(options());

        let status = post_comment(&router, &"x".repeat(MAX_COMMENT_REQUEST_SIZE)).await;

        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn biggest_comment_is_accepted() {
        let router = server(options());

        let status = post_comment(&router, &"x".repeat(MAX_COMMENT_SIZE)).await;

        assert_eq!(status, StatusCode::CREATED);
    }

    #[tokio::test]
    async fn comment_is_created_then_shown() {
        let router = server(options());

        assert_eq!(
            post_comment(&router, "Love the <tanks>").await,
            StatusCode::CREATED
        );

        let html = page_html(&router).await;
        assert!(html.contains("Love the &lt;tanks&gt;"), "{html}");
    }

    #[tokio::test]
    async fn empty_comment_is_refused() {
        let router = server(options());

        assert_eq!(
            post_comment(&router, "   ").await,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }

    #[tokio::test]
    async fn page_asks_credentials() {
        let router = server(options());

        let response = page(&router, None).await;

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(
            response.headers()[header::WWW_AUTHENTICATE]
                .to_str()
                .unwrap()
                .starts_with("Basic ")
        );
    }

    #[tokio::test]
    async fn page_refuses_wrong_credentials() {
        let router = server(options());

        for authorization in [
            basic(LOGIN, "wrong"),
            basic("wrong", PASSWORD),
            basic(LOGIN, &format!("{PASSWORD}x")),
            "Bearer secret".into(),
        ] {
            let status = page(&router, Some(&authorization)).await.status();
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{authorization}");
        }
    }

    #[tokio::test]
    async fn page_is_not_served_without_credentials_configured() {
        let router = server(Options::default());

        let status = page(&router, Some(&basic(LOGIN, PASSWORD))).await.status();

        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn page_has_security_headers() {
        let router = server(options());

        let response = page(&router, Some(&basic(LOGIN, PASSWORD))).await;

        let headers = response.headers();
        assert!(
            headers[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .contains("default-src 'none'")
        );
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    }

    #[tokio::test]
    async fn page_is_cached_until_refresh() {
        let router = server(options());
        let before = page_html(&router).await;

        post_comment(&router, "new one").await;

        assert_eq!(page_html(&router).await, before);
    }

    #[tokio::test]
    async fn page_is_computed_again_after_refresh() {
        let router = server(Options {
            summary_refresh: Duration::ZERO,
            ..options()
        });
        page_html(&router).await;

        post_comment(&router, "new one").await;

        assert!(page_html(&router).await.contains("new one"));
    }

    #[tokio::test]
    async fn too_slow_body_is_refused() {
        let router = server(Options {
            body_timeout: Duration::from_millis(50),
            ..options()
        });
        // Body never ending
        let (_sender, receiver) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(1);
        let body = Body::from_stream(futures_util::stream::unfold(
            receiver,
            |mut receiver| async move { receiver.recv().await.map(|chunk| (chunk, receiver)) },
        ));

        let status = tokio::time::timeout(Duration::from_secs(5), post(&router, body))
            .await
            .expect("Request must be ended by the server");

        assert!(status.is_client_error(), "{status}");
    }

    #[test]
    fn credentials_are_checked() {
        assert!(Credentials::new("", "p").is_err());
        assert!(Credentials::new("a:b", "p").is_err());
        assert!(Credentials::new("a", "").is_err());
        assert!(Credentials::new("a", "p:q").is_ok());
    }

    #[test]
    fn login_and_password_go_together() {
        use clap::Parser;

        let config = |args: &[&str]| Config::parse_from([&["oc_metrics"], args].concat());

        assert!(config(&["--login", "a"]).options().is_err());
        assert!(config(&["--password", "a"]).options().is_err());
        assert!(config(&[]).options().unwrap().credentials.is_none());
        let options = config(&["--login", "a", "--password", "p"])
            .options()
            .unwrap();
        assert!(options.credentials.is_some());
    }
}
