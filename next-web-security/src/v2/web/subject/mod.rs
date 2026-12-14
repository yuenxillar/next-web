//! The subject of a web call: the interface a route works through, the context
//! it is built from, and the delegating implementation.

/// The implementations of [`WebSubject`](web_subject::WebSubject).
pub mod support;
/// Shiro's `WebSubject`: a subject that also carries the request it serves.
pub mod web_subject;
/// Shiro's `WebSubjectContext`: the context a web subject is built from.
pub mod web_subject_context;
