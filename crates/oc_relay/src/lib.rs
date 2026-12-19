//! Relay server of Open Combat: transmits messages between players of a room when they can't
//! connect each other directly. It runs no game logic and doesn't read messages content.

pub mod address;
pub mod client;
pub mod config;
mod connection;
mod outbox;
pub mod protocol;
mod rate;
mod relay;
mod room;
pub mod server;
