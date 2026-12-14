//! The utilities the rest of the tree is built on.

/// The contract of a value that is destroyed explicitly.
pub mod destroyable;
/// A map that holds the attributes of a context.
pub mod map_context;
// pub mod object;
/// A redirect to a URL, with the model of the view as query parameters.
pub mod redirect_view;

// The helpers that read a servlet-style request and response. They belong to
// the web integration, not to the core tree.
#[cfg(feature = "web")]
/// The helpers that read a request and write a response.
pub mod web;
