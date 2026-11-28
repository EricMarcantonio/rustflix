//! Test support, compiled only for this crate's tests or with the `testing` feature.
//!
//! [`mock_server`] is a loopback HTTP/1.1 fixture built on `tokio::net` only; no extra
//! dev-dependency is added to the workspace for it.

pub mod mock_server;

pub use mock_server::{MockResponse, MockRoute, MockServer, RecordedRequest};
