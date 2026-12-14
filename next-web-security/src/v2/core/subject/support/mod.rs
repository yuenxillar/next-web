//! The subject implementations of the port.
//!
//! A subject is built by a manager from a context, and every authorization
//! question it is asked is answered by that manager. These modules hold the
//! context a subject is built from and the subject itself.

/// The subject context the port builds its subjects from.
pub mod default_subject_context;
/// The subject that hands its work to a manager.
pub mod delegating_subject;
