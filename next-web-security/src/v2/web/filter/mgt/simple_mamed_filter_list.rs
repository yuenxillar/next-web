//! The list of filters of one chain: Apache Shiro's `SimpleNamedFilterList`.
//!
//! The list is a name and the filters the chain definition named, in order. It is
//! created by the filter chain manager for a chain the application defined, and it
//! is what the resolver proxies the rest of the chain with.

use std::sync::Arc;

use next_web_core::{
    Required, clone_box,
    http::filter::{HttpFilter, HttpFilterChain},
};

use crate::web::{
    filter::mgt::named_filter_list::NamedFilterList, proxied_filter_chain::ProxiedFilterChain,
};

/// The filters of one chain, in the order the definition named them.
///
/// Apache Shiro's `SimpleNamedFilterList`. The name of the list is the path pattern
/// of the chain, so the resolver can find the chain by the path of a request.
///
/// The list holds the filters behind one [`Arc`], so proxying the chain for a
/// request clones a single handle rather than the filters of the chain.
#[derive(Clone)]
pub struct SimpleNamedFilterList {
    name: String,
    backing_list: Arc<Vec<Arc<dyn HttpFilter>>>,
}

impl SimpleNamedFilterList {
    /// Creates an empty list under a name.
    ///
    /// # Arguments
    ///
    /// * `name` - The name of the chain, which is the path pattern it serves.
    pub fn new<T: ToString>(name: T) -> Self {
        Self {
            name: name.to_string(),
            backing_list: Arc::new(Vec::new()),
        }
    }

    /// Renames the list.
    ///
    /// # Arguments
    ///
    /// * `name` - The new name of the chain.
    ///
    /// # Panics
    ///
    /// Panics when the name is empty, the way Apache Shiro's
    /// `setName` rejects a null or empty name.
    pub fn set_name<T: ToString>(&mut self, name: T) {
        let name = name.to_string();
        assert!(!name.is_empty(), "Cannot specify a null or empty name.");

        self.name = name;
    }

    /// Returns the name of the chain.
    pub fn get_name(&self) -> &str {
        &self.name
    }
}

impl NamedFilterList for SimpleNamedFilterList {
    fn name(&self) -> &str {
        &self.name
    }

    fn proxy(&self, orig: &dyn HttpFilterChain) -> Box<dyn HttpFilterChain> {
        Box::new(ProxiedFilterChain::new(
            clone_box(orig),
            Arc::clone(self.get_object()),
        ))
    }
}

impl Required<Arc<Vec<Arc<dyn HttpFilter>>>> for SimpleNamedFilterList {
    fn get_object(&self) -> &Arc<Vec<Arc<dyn HttpFilter>>> {
        &self.backing_list
    }

    fn get_mut_object(&mut self) -> &mut Arc<Vec<Arc<dyn HttpFilter>>> {
        &mut self.backing_list
    }
}
