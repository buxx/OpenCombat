use std::{
    io,
    net::SocketAddr,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use tokio::net::TcpListener;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{config::Config, connection, relay::Relay};

/// Time given to connections to say goodbye on shutdown
const SHUTDOWN_DELAY: Duration = Duration::from_secs(5);

pub struct Server {
    listener: TcpListener,
    relay: Arc<Relay>,
}

impl Server {
    pub async fn bind(config: Config) -> io::Result<Self> {
        let listener = TcpListener::bind((config.address, config.port)).await?;
        Ok(Self {
            listener,
            relay: Arc::new(Relay::new(config)),
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Serve connections until shutdown
    pub async fn run(self, shutdown: CancellationToken) {
        tracing::info!(address = ?self.local_addr().ok(), "Relay listening");
        let connections = TaskTracker::new();
        connections.spawn(log_metrics(self.relay.clone(), shutdown.clone()));

        loop {
            tokio::select! {
                _ = shutdown.cancelled() => break,
                accepted = self.listener.accept() => match accepted {
                    Ok((socket, address)) => {
                        tracing::debug!(%address, "Connection accepted");
                        connections.spawn(connection::serve(self.relay.clone(), socket, shutdown.clone()));
                    }
                    Err(error) => tracing::warn!(%error, "Accept connection"),
                },
            }
        }

        tracing::info!("Relay shutting down");
        connections.close();
        if tokio::time::timeout(SHUTDOWN_DELAY, connections.wait())
            .await
            .is_err()
        {
            tracing::warn!("Some connections did not close in time");
        }
    }
}

/// Relay served by a background thread of this process, until dropped
pub struct Background {
    pub address: SocketAddr,
    shutdown: CancellationToken,
}

impl Background {
    /// Bind `config` address, then serve from a background thread
    pub fn start(config: Config) -> io::Result<Self> {
        let runtime = tokio::runtime::Runtime::new()?;
        let server = runtime.block_on(Server::bind(config))?;
        let address = server.local_addr()?;
        let shutdown = CancellationToken::new();
        let stop = shutdown.clone();
        std::thread::spawn(move || runtime.block_on(server.run(stop)));
        Ok(Self { address, shutdown })
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

async fn log_metrics(relay: Arc<Relay>, shutdown: CancellationToken) {
    let interval = relay.config.metrics_interval();
    let mut ticks = tokio::time::interval(interval);
    ticks.tick().await;

    while shutdown.run_until_cancelled(ticks.tick()).await.is_some() {
        let (rooms, players) = relay.occupancy();
        let bytes_in = relay.bytes_in.swap(0, Ordering::Relaxed);
        let bytes_out = relay.bytes_out.swap(0, Ordering::Relaxed);
        tracing::info!(
            rooms,
            players,
            connections = relay.connections.load(Ordering::Relaxed),
            in_bytes_per_sec = bytes_in / interval.as_secs().max(1),
            out_bytes_per_sec = bytes_out / interval.as_secs().max(1),
            "Metrics"
        );
    }
}
