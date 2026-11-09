//! The filters that change how the session of a request is handled. The port
//! carries `noSessionCreation` only: a filter that forbids the creation of a
//! session for the requests it is configured for.

/// The `noSessionCreation` filter: stops the subject of the request from
/// creating a session.
pub mod no_session_creation_filter;
