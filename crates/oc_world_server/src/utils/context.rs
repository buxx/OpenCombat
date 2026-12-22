use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::Sender,
};

use oc_network::ToClient;
use oc_root::Client;
#[cfg(feature = "debug")]
use oc_root::side::Side;

#[cfg(feature = "tracker")]
use crate::tracker::Tracker;
use crate::{routing::Listening, runner::Signal, state::State};

/// Message for a client. Shared (not cloned) when broadcast to several clients.
pub type Outgoing<E> = (E, Arc<ToClient>);

#[derive(Clone)]
pub struct Context<E: Client> {
    pub cpus: usize,
    pub state: Arc<State<E>>,
    pub output: Sender<Outgoing<E>>,
    #[cfg(feature = "tracker")]
    pub tracker: Tracker,
    #[cfg(feature = "debug")]
    direct: Option<(E, Side)>,
    /// When set, runner threads must stop
    stopped: Arc<AtomicBool>,
    /// Signals to runner (like battle end)
    signal: Sender<Signal>,
}

impl<E: Client> Context<E> {
    pub fn new(
        state: Arc<State<E>>,
        output: Sender<Outgoing<E>>,
        #[cfg(feature = "tracker")] tracker: Tracker,
        #[cfg(feature = "debug")] direct: Option<(E, Side)>,
        stopped: Arc<AtomicBool>,
        signal: Sender<Signal>,
    ) -> Self {
        let cpus = num_cpus::get();

        Self {
            cpus,
            state,
            output,
            #[cfg(feature = "tracker")]
            tracker,
            #[cfg(feature = "debug")]
            direct,
            stopped,
            signal,
        }
    }

    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }

    pub fn signal(&self, signal: Signal) {
        let _ = self.signal.send(signal);
    }

    pub fn broadcast<T>(&self, filter: Listening, messages: Vec<T>)
    where
        T: Into<ToClient>,
    {
        let messages: Vec<Arc<ToClient>> = messages
            .into_iter()
            .map(|message| Arc::new(message.into()))
            .collect();

        #[cfg(feature = "debug")]
        let direct = {
            // In cases like e2e tests, we want ensure gui receive all event. So, send all events
            if let Some((direct, side)) = &self.direct
                && filter.match_side(*side)
            {
                for message in &messages {
                    if self.output.send((direct.clone(), message.clone())).is_err() {
                        tracing::debug!("Output channel closed, message not sent");
                        return;
                    }
                }
            }
            self.direct.as_ref().map(|(direct, _)| direct)
        };

        #[cfg(not(feature = "debug"))]
        let direct: Option<&E> = None;

        // Direct endpoint already received messages, others (like a recorder) use their filters
        let listeners: Vec<E> = self
            .state
            .listeners()
            .find(filter)
            .into_iter()
            .filter(|l| Some(l) != direct)
            .collect();

        // Each message sent to all listeners in a row (network encodes it once for all of them)
        for message in &messages {
            for listener in &listeners {
                if self
                    .output
                    .send((listener.clone(), message.clone()))
                    .is_err()
                {
                    tracing::debug!("Output channel closed, message not sent");
                    return;
                }
            }
        }
    }
}
