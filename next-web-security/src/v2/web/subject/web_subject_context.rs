//! Shiro's `WebSubjectContext`: the marker of a subject context a web subject
//! factory accepts.

use crate::core::subject::subject_context::SubjectContext;

/// The context a web subject is built from.
///
/// The trait adds nothing to [`SubjectContext`]: it marks the contexts a web
/// factory may be given, so the factory names the type it works with.
/// `DefaultWebSubjectContext` is the implementation of the port.
pub trait WebSubjectContext
where
    Self: SubjectContext,
{
}
