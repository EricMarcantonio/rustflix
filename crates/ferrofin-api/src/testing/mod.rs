//! Test support, compiled only for this crate's tests or with the `testing` feature.
//!
//! [`mock_server`] is a loopback HTTP/1.1 fixture built on `tokio::net` only; no extra
//! dev-dependency is added to the workspace for it.
//!
//! Use it whenever a test needs to prove what the client put on the wire, or how it copes with a
//! server that misbehaves. Routes match on method + path + query, a route can hold a sequence of
//! responses, and [`MockResponse`] can delay, truncate or abort a body — see the
//! [`mock_server`] module docs for the matching rules and a five-line example.

pub mod mock_server;

pub use mock_server::{
    BodyFault, ContentLength, MockResponse, MockRoute, MockServer, QueryMatch, RecordedRequest,
};
