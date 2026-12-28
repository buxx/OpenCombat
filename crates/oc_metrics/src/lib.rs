// No panic in production code: errors are returned, never unwrapped
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod comment;
pub mod event;
pub mod report;
#[cfg(feature = "server")]
pub mod server;

/// Path of the reports endpoint
pub const REPORTS_PATH: &str = "/v1/reports";
/// Path of the comments endpoint
pub const COMMENTS_PATH: &str = "/v1/comments";
/// Default server port
pub const DEFAULT_PORT: u16 = 6999;
/// Reports endpoint of the official server
pub const DEFAULT_URL: &str = "http://oc.bux.fr:6999/v1/reports";
/// Comments endpoint of the official server
pub const DEFAULT_COMMENTS_URL: &str = "http://oc.bux.fr:6999/v1/comments";
/// Biggest comment text kept (bytes)
pub const MAX_COMMENT_SIZE: usize = 16 * 1024;
/// Biggest accepted comment (bytes of its JSON form): its text and its battle texts
pub const MAX_COMMENT_REQUEST_SIZE: usize = MAX_COMMENT_SIZE + 8 * MAX_TEXT_SIZE;
/// Biggest accepted report (bytes of its JSON form)
pub const MAX_REPORT_SIZE: usize = 256 * 1024;
/// Biggest captured output kept in a report (bytes)
pub const MAX_OUTPUT_SIZE: usize = 512 * 1024;
/// Most events kept in a report
pub const MAX_EVENTS: usize = 1000;
/// Biggest text (event field) kept in a report (bytes)
pub const MAX_TEXT_SIZE: usize = 4 * 1024;
