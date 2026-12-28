// No panic in production code: errors are returned, never unwrapped
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use clap::Parser;
use oc_metrics::server::{Config, db::Database, router};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env()?,
        )
        .init();

    let config = Config::parse();
    let options = config.options().map_err(anyhow::Error::msg)?;
    if options.credentials.is_none() {
        tracing::warn!("No login and password given: summary page is not served");
    }
    let database = Database::open(&config.database)
        .map_err(|e| anyhow::anyhow!("Open database {}: {e}", config.database.display()))?;
    tracing::info!(
        reports = database.reports_count()?,
        comments = database.comments_count()?,
        database = %config.database.display(),
        "Database opened"
    );

    let listener = tokio::net::TcpListener::bind((config.address, config.port)).await?;
    tracing::info!(address = ?listener.local_addr()?, "Metrics server listening");
    axum::serve(listener, router(database, options))
        .with_graceful_shutdown(wait_signal())
        .await?;

    Ok(())
}

#[cfg(unix)]
async fn wait_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let Ok(mut terminate) = signal(SignalKind::terminate()) else {
        let _ = tokio::signal::ctrl_c().await;
        return;
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
    tracing::info!("Stop signal received");
}

#[cfg(not(unix))]
async fn wait_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
