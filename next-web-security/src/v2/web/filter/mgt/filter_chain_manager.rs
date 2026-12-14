//! The contract of the manager that holds the filters and the chains of the
//! application: Apache Shiro's `FilterChainManager`.
//!
//! The manager keeps two collections: the filters, by the name a definition refers
//! to them with, and the chains, by the path pattern they were defined for. The
//! resolver asks it for the chain of a request, and the configuration adds filters
//! and chain definitions to it.

use std::sync::Arc;

use next_web_core::http::filter::{HttpFilter, HttpFilterChain};
use next_web_core::util::indexmap::IndexMap;

use crate::web::filter::mgt::named_filter_list::NamedFilterList;

/// The filters and the chains an application configured.
///
/// Apache Shiro's `FilterChainManager`. A chain definition names filters and, in
/// brackets, the configuration of each: `authc, roles[admin]`.
///
/// A manager collects the definition of the chains first and publishes them with
/// [`Self::finalize`]: a filter is shared by every chain that names it, and the
/// configuration of a path is handed to it while no chain holds it yet.
pub trait FilterChainManager
where
    Self: Send + Sync,
{
    /// Returns the pool of filters, by the name a chain refers to them with.
    ///
    /// The values are the filters the chains run, shared with them.
    fn get_filters(&mut self) -> &mut IndexMap<String, Arc<dyn HttpFilter>>;

    /// Returns the chain defined for a name, which is the path pattern it serves.
    ///
    /// # Arguments
    ///
    /// * `chain_name` - The name the chain was defined under.
    fn get_chain(&self, chain_name: &str) -> Option<&dyn NamedFilterList>;

    /// Returns whether any chain was defined.
    fn has_chains(&self) -> bool;

    /// Returns the names of the defined chains, in the order they were defined.
    fn get_chain_names(&self) -> Vec<&str>;

    /// Wraps the rest of the chain in the chain of the given name.
    ///
    /// # Arguments
    ///
    /// * `original` - The chain that continues after the configured filters.
    /// * `chain_name` - The name of the chain to run.
    ///
    /// # Panics
    ///
    /// An implementation may panic when no chain is defined under the name; the
    /// manager of this tree does.
    fn proxy(&self, original: &dyn HttpFilterChain, chain_name: &str) -> Box<dyn HttpFilterChain>;

    /// Adds a filter to the pool, under the name a chain refers to it with.
    ///
    /// # Arguments
    ///
    /// * `name` - The name the chains use.
    /// * `filter` - The filter to add.
    fn add_filter(&mut self, name: String, filter: Box<dyn HttpFilter>);

    /// Defines a chain from the text of a definition.
    ///
    /// The definition is a comma separated list of filter names, each optionally
    /// followed by its configuration in brackets:
    /// `authc, roles[admin, auditor], perms[printer:print]`.
    ///
    /// # Arguments
    ///
    /// * `chain_name` - The path pattern the chain serves.
    /// * `chain_definition` - The filters of the chain, in order.
    fn create_chain(&mut self, chain_name: String, chain_definition: String);

    /// Defines a chain that runs the global filters only.
    ///
    /// The chain is created when none is defined under the name and the application
    /// configured global filters; otherwise nothing happens.
    ///
    /// # Arguments
    ///
    /// * `chain_name` - The path pattern the chain serves.
    fn create_default_chain(&mut self, chain_name: String);

    /// Adds one filter to a chain, with the configuration of that chain.
    ///
    /// # Arguments
    ///
    /// * `chain_name` - The name of the chain, which the filter is configured
    ///   for.
    /// * `filter_name` - The name of the filter in the pool.
    /// * `chain_specific_filter_config` - The configuration in the brackets of the
    ///   definition, or [`None`] for none.
    ///
    /// # Panics
    ///
    /// An implementation may panic when no filter is in the pool under the name;
    /// the manager of this tree does.
    fn add_to_chain(
        &mut self,
        chain_name: &str,
        filter_name: String,
        chain_specific_filter_config: Option<&str>,
    );

    /// Sets the filters every chain runs before its own.
    ///
    /// # Arguments
    ///
    /// * `global_filter_names` - The names of the filters, in the order the chains
    ///   run them.
    ///
    /// # Panics
    ///
    /// An implementation may panic when a name is not in the pool of filters; the
    /// manager of this tree does.
    fn set_global_filters(&mut self, global_filter_names: Vec<String>);

    /// Publishes the chains the manager collected.
    ///
    /// A manager may collect the filters of its chains and share one filter
    /// between the chains that name it, which requires every path of the filter
    /// to be recorded before a chain runs it. This is the step that makes the
    /// chains servable, and the configuration calls it once the definitions and
    /// the global properties are complete. The default does nothing, for a
    /// manager that publishes its chains as it builds them.
    fn finalize(&mut self) {}
}
