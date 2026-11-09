//! The contract of the list of filters that one chain runs: Apache Shiro's
//! `NamedFilterList`.
//!
//! A chain is a name, which is the path pattern of the chain definition, and the
//! filters it runs in order. The list turns itself and the rest of the chain into
//! the chain the request is served by.

use std::sync::Arc;

use next_web_core::{
    Required,
    http::filter::{HttpFilter, HttpFilterChain},
};

/// A named, ordered list of filters.
///
/// Apache Shiro's `NamedFilterList`. The name of a chain is the path pattern it was
/// defined for; the filters are the ones the definition named, in the order it
/// named them.
///
/// The filters are held behind [`Arc`], and the list itself is shared by the
/// requests the chain serves: proxying a chain clones the handle of the list, not
/// the filters, so a request never copies a filter and never duplicates what the
/// filter holds.
pub trait NamedFilterList
where
    Self: Send + Sync,
    Self: Required<Arc<Vec<Arc<dyn HttpFilter>>>>,
{
    /// Returns the name of the chain.
    fn name(&self) -> &str;

    /// Wraps the rest of the chain in this list.
    ///
    /// The chain that is returned runs the filters of this list first, in order,
    /// and then the chain it was given, so the answer of the list decides whether
    /// the rest is reached at all.
    ///
    /// # Arguments
    ///
    /// * `filter_chain` - The chain that continues after the list.
    fn proxy(&self, filter_chain: &dyn HttpFilterChain) -> Box<dyn HttpFilterChain>;
}
