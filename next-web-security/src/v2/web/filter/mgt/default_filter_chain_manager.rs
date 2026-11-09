//! The manager that holds the filters and the chains of the application: Apache
//! Shiro's `DefaultFilterChainManager`.
//!
//! The manager fills its pool with the filters of
//! [`DefaultFilter`](crate::web::filter::mgt::default_filter::DefaultFilter), adds
//! the filters the application registered itself, and builds a chain for each path
//! pattern the configuration defines.
//!
//! # One instance per name
//!
//! A filter is created once and shared by every chain that names it, the way
//! Apache Shiro registers a filter as a singleton. The pool and the chains hold
//! [`Arc`]s to the same value, so a chain never copies a filter: a copy would
//! duplicate whatever the filter holds — a realm, a controller, a manager — and
//! would make the chains disagree about it. A filter that decides per path
//! receives each path of the chains it serves while the chains are built, and
//! resolves a request against all of them (the first matching path wins).
//!
//! The chains of the manager are not published until
//! [`finalize`](DefaultFilterChainManager::finalize) runs: while they are being
//! built, the pool is the only owner of every filter, so the configuration hooks
//! can still reach it through [`Arc::get_mut`]. The configuration of the
//! application calls `finalize` once the chains and the global properties are
//! complete; the resolver calls it again for a manager it was handed directly.

use std::sync::Arc;
use std::vec;

use next_web_core::http::filter::{HttpFilter, HttpFilterChain};
use next_web_core::util::indexmap::{IndexMap, map::Entry};
use tracing::debug;

use crate::web::filter::mgt::{
    default_filter::DefaultFilter, filter_chain_manager::FilterChainManager,
    named_filter_list::NamedFilterList, simple_mamed_filter_list::SimpleNamedFilterList,
};

/// The filters and the chains of the application.
///
/// Apache Shiro's `DefaultFilterChainManager`. The pool of filters is keyed by the
/// name a chain definition uses, and the chains are keyed by the path pattern they
/// were defined for, in the order they were defined — the resolver relies on that
/// order.
///
/// The manager is not shared between requests: the configuration builds it, and the
/// resolver holds it behind an `Arc`.
pub struct DefaultFilterChainManager {
    pub(crate) filters: IndexMap<String, Arc<dyn HttpFilter>>,
    pub(crate) filter_chains: IndexMap<String, Box<dyn NamedFilterList>>,
    pub(crate) global_filter_names: Vec<String>,
    /// The filters of each chain, in the order the definition named them.
    ///
    /// The names are collected while the chains are built and turned into
    /// [`Arc`]s of the pool by [`Self::finalize`]. Deferring the publication is
    /// what lets `add_to_chain` configure a filter that another chain already
    /// names: the pool remains the only owner until every path is recorded.
    pending_chains: IndexMap<String, Vec<String>>,
}

impl DefaultFilterChainManager {
    /// Returns the pool of filters, by the name a chain refers to them with.
    ///
    /// The values are the filters the chains run, not copies, so a caller that
    /// replaces one replaces it for every chain that names it.
    pub fn get_filters(&mut self) -> &mut IndexMap<String, Arc<dyn HttpFilter>> {
        &mut self.filters
    }

    /// Returns the filter in the pool under a name.
    ///
    /// The filter that is returned is the one the chains run.
    ///
    /// # Arguments
    ///
    /// * `filter_name` - The name the chains use.
    pub fn get_filter(&mut self, filter_name: &str) -> Option<&dyn HttpFilter> {
        self.filters.get(filter_name).map(|f| f.as_ref())
    }

    // pub fn get_mut_chain<'a>(&'a mut self, chain_name: &str) -> Option<&'a mut dyn NamedFilterList> {
    //     self.filter_chains.get_mut(chain_name).map(|s| s.as_mut())
    // }

    /// Adds a filter to the pool.
    ///
    /// A name already in the pool is kept unless `overwrite` is set, so the first
    /// registration of a name wins. The filter is shared by every chain that
    /// names it.
    ///
    /// # Arguments
    ///
    /// * `name` - The name the chains refer to the filter with.
    /// * `filter` - The filter to add.
    /// * `overwrite` - Whether a filter already registered under the name is
    ///   replaced.
    pub fn add_filter(
        &mut self,
        name: impl ToString,
        filter: Box<dyn HttpFilter>,
        overwrite: bool,
    ) {
        let name = name.to_string();
        if !self.filters.contains_key(&name) || overwrite {
            let mut filter = filter;
            if let Some(config) = filter.filter_config_mut() {
                config.set_name(&name);
            }
            self.filters.insert(name, Arc::from(filter));
        }
    }

    /// Adds a filter the application registered.
    ///
    /// The filter is shared by every chain that names it, as it is: the
    /// configuration in brackets of a chain is handed to it only when it
    /// implements the configuration hooks of the feature.
    ///
    /// # Arguments
    ///
    /// * `name` - The name the chains refer to the filter with.
    /// * `filter` - The filter of the application.
    pub fn add_application_filter(&mut self, name: impl ToString, filter: Box<dyn HttpFilter>) {
        self.add_filter(name, filter, false);
    }

    /// Fills the pool with every filter of the port that is not there yet.
    pub(crate) fn add_necessary_filters(&mut self) {
        for filter in DefaultFilter::values() {
            if !self.filters.contains_key(filter.name()) {
                let name = filter.name().to_string();
                self.filters.insert(name, Arc::from(filter.new_instance()));
            }
        }
    }

    // pub fn init_filter(&mut self, filter: impl ToString) {}

    fn ensure_chain(&mut self, chain_name: &str) -> &mut dyn NamedFilterList {
        match self.filter_chains.entry(chain_name.to_string()) {
            Entry::Occupied(entry) => entry.into_mut().as_mut(),
            Entry::Vacant(entry) => {
                let chain = SimpleNamedFilterList::new(chain_name);
                entry.insert(Box::new(chain)).as_mut()
            }
        }
    }

    /// Publishes the filters of the chains the manager collected.
    ///
    /// Every chain that was defined receives the [`Arc`]s of the filters its
    /// definition named, in order. The chains are not served before this runs,
    /// and running it more than once has no further effect.
    pub fn finalize(&mut self) {
        if self.pending_chains.is_empty() {
            return;
        }

        let pending = std::mem::take(&mut self.pending_chains);

        for (chain_name, filter_names) in pending {
            let filters = filter_names
                .iter()
                .map(|filter_name| {
                    Arc::clone(self.filters.get(filter_name).unwrap_or_else(|| {
                        panic!(
                            "There is no filter with name [{filter_name}] to apply to chain \
                             [{chain_name}] in the pool of available Filters. Configure a filter \
                             with that name first."
                        )
                    }))
                })
                .collect::<Vec<_>>();

            let chain = self.ensure_chain(&chain_name);
            Arc::make_mut(chain.get_mut_object()).extend(filters);
        }
    }

    /// Splits a chain definition into the tokens of the filters it names.
    ///
    /// A comma separates two tokens only when it is outside the brackets of a
    /// configuration and outside a quoted value, so `roles[admin,user]` is one
    /// token rather than two. It is what Shiro's `splitChainDefinition` does with
    /// its separator and its bracket characters.
    ///
    /// # Arguments
    ///
    /// * `chain_definition` - The definition of the chain, such as
    ///   `authc, roles[admin,user], perms["printer:print,query"]`.
    fn split_chain_definition<'a>(&self, chain_definition: &'a str) -> Vec<&'a str> {
        let mut tokens = Vec::new();
        let mut start = 0;
        let mut depth = 0usize;
        let mut quoted = false;

        for (index, character) in chain_definition.char_indices() {
            match character {
                '"' => quoted = !quoted,
                '[' if !quoted => depth += 1,
                ']' if !quoted => depth = depth.saturating_sub(1),
                ',' if !quoted && depth == 0 => {
                    tokens.push(chain_definition[start..index].trim());
                    start = index + 1;
                }
                _ => {}
            }
        }

        let tail = chain_definition[start..].trim();
        if !tail.is_empty() {
            tokens.push(tail);
        }

        tokens.retain(|token| !token.is_empty());
        tokens
    }

    fn to_name_config_pair(&self, token: &str) -> Vec<String> {
        let parts = token.splitn(2, '[').collect::<Vec<&str>>();
        let name = parts[0].trim();

        assert!(
            !name.is_empty(),
            "Filter name not found for filter chain definition token: {}",
            token
        );
        let mut config = "";
        if parts.len() == 2 {
            config = parts[1].trim();

            // The closing bracket of the configuration is stripped when it is
            // there, so a definition that lost it is read rather than panicking
            // on a slice past the end of the token.
            config = config.strip_suffix(']').unwrap_or(config);
            config = config.trim();

            // backwards compatibility prior to implementing SHIRO-205:
            // prior to SHIRO-205 being implemented, it was common for end-users to quote the config inside brackets
            // if that config required commas.  We need to strip those quotes to get to the interior quoted definition
            // to ensure any existing quoted definitions still function for end users:
            if !config.is_empty() && config.starts_with("\"") && config.ends_with("\"") {
                let mut stripped = &config[1..config.len() - 1];
                stripped = stripped.trim();

                // if the stripped value does not have any internal quotes, we can assume that the entire config was
                // quoted and we can use the stripped value.
                if !stripped.is_empty() && stripped.find("\"").map(|_n| false).unwrap_or(true) {
                    config = stripped;
                }

                // else:
                // the remaining config does have internal quotes, so we need to assume that each comma delimited
                // pair might be quoted, in which case we need the leading and trailing quotes that we stripped
                // So we ignore the stripped value.
            }
        }

        vec![name.to_string(), config.to_string()]
    }

    #[allow(dead_code)]
    fn add_default_filters(&mut self) {
        for filter in DefaultFilter::values() {
            let name = filter.name().to_string();
            self.add_filter(name, filter.new_instance(), false);
        }
    }
}

impl FilterChainManager for DefaultFilterChainManager {
    fn get_filters(&mut self) -> &mut IndexMap<String, Arc<dyn HttpFilter>> {
        &mut self.filters
    }

    fn get_chain(&self, chain_name: &str) -> Option<&dyn NamedFilterList> {
        self.filter_chains.get(chain_name).map(|s| s.as_ref())
    }

    fn has_chains(&self) -> bool {
        !self.filter_chains.is_empty()
    }

    fn get_chain_names(&self) -> Vec<&str> {
        self.filter_chains.keys().map(|s| s.as_str()).collect()
    }

    fn add_filter(&mut self, name: String, filter: Box<dyn HttpFilter>) {
        self.add_filter(name, filter, false);
    }

    fn create_chain(&mut self, chain_name: String, chain_definition: String) {
        assert!(
            !chain_name.is_empty(),
            "chain_name cannot be null or empty."
        );
        assert!(
            !chain_definition.is_empty(),
            "chain_definition cannot be null or empty."
        );
        debug!(
            "Creating chain [{}] with global filters  and from String definition [{:?}]",
            chain_name, self.global_filter_names
        );

        // The chain exists from now on, so the resolver and the configuration
        // see it; its filters are published by `finalize`.
        self.ensure_chain(&chain_name);

        // first add each of global filters
        if !self.global_filter_names.is_empty() {
            for filter_name in self.global_filter_names.clone() {
                self.add_to_chain(&chain_name, filter_name, None);
            }
        }

        //parse the value by tokenizing it to get the resulting filter-specific config entries
        //
        //e.g. for a value of
        //
        //     "authc, roles[admin,user], perms[file:edit]"
        //
        // the resulting token array would equal
        //
        //     { "authc", "roles[admin,user]", "perms[file:edit]" }
        //
        let filter_tokens = self.split_chain_definition(&chain_definition);

        // each token is specific to each filter.
        // strip the name and extract any filter-specific config between brackets [ ]
        for token in filter_tokens {
            let mut name_config_pair = self.to_name_config_pair(token);

            //now we have the filter name, path and (possibly null) path-specific config.  Let's apply them:
            let pair1 = name_config_pair.remove(0);
            let pair2 = name_config_pair.remove(0);

            self.add_to_chain(&chain_name, pair1, Some(&pair2));
        }
    }

    fn create_default_chain(&mut self, chain_name: String) {
        // only create the defaultChain if we don't have a chain with this name already
        // (the global filters will already be in that chain)
        if !self.get_chain_names().contains(&chain_name.as_str())
            && !self.global_filter_names.is_empty()
        {
            debug!("global_filter_names: {:?}", self.global_filter_names);

            self.ensure_chain(&chain_name);

            for filter_name in self.global_filter_names.clone() {
                self.add_to_chain(&chain_name, filter_name, None);
            }
        }
    }

    fn add_to_chain(
        &mut self,
        chain_name: &str,
        filter_name: String,
        chain_specific_filter_config: Option<&str>,
    ) {
        assert!(
            !chain_name.is_empty(),
            "chain_name cannot be null or empty."
        );

        let filter = self.filters.get_mut(&filter_name).unwrap_or_else(|| {
            panic!(
                "There is no filter with name [{filter_name}] to apply to chain [{chain_name}] \
                 in the pool of available Filters. Configure a filter with that name first."
            )
        });

        // The chains are not published yet, so the pool is the only owner of the
        // filter and the configuration hooks can be reached. A filter that is
        // already shared means `finalize` ran too early, and the path of this
        // chain would silently be lost.
        let filter = Arc::get_mut(filter).unwrap_or_else(|| {
            panic!(
                "The filter [{filter_name}] is already shared with a chain; the chains must be \
                 complete before they are finalized."
            )
        });

        if let Some(config) = filter.filter_config_mut() {
            config.set_name(&filter_name);
            // A global filter is added to a chain without a configuration of its
            // own; the path of the chain is still recorded, because that is the
            // path the filter decides about.
            config.process_path(
                chain_name,
                Some(chain_specific_filter_config.unwrap_or_default()),
            );
        } else if chain_specific_filter_config
            .map(|config| !config.is_empty())
            .unwrap_or_default()
        {
            debug!(
                "The filter [{}] implements no configuration hooks; the configuration of the \
                 chain [{}] is not applied to it.",
                filter_name, chain_name
            );
        }

        self.ensure_chain(chain_name);
        self.pending_chains
            .entry(chain_name.to_string())
            .or_default()
            .push(filter_name);
    }

    fn set_global_filters(&mut self, global_filter_names: Vec<String>) {
        if !global_filter_names.is_empty() {
            for filter_name in global_filter_names {
                if self.filters.contains_key(&filter_name) {
                    self.global_filter_names.push(filter_name);
                } else {
                    panic!("There is no filter with name [{filter_name}]
                    to apply to the global filters in the pool of available Filters.  Ensure a
                    filter with that name/path has first been registered with the addFilter method(s).")
                }
            }
        }
    }

    fn proxy(&self, original: &dyn HttpFilterChain, chain_name: &str) -> Box<dyn HttpFilterChain> {
        assert!(
            self.pending_chains.is_empty(),
            "The chains of the manager are not finalized; call `finalize` before serving a request."
        );

        let chain = self.get_chain(chain_name);
        debug!("Proxying the chain [{}].", chain_name);
        match chain {
            Some(configured) => configured.proxy(original),
            None => panic!(
                "There is no configured chain under the name/key [{}]",
                chain_name
            ),
        }
    }

    fn finalize(&mut self) {
        DefaultFilterChainManager::finalize(self);
    }
}

impl Default for DefaultFilterChainManager {
    fn default() -> Self {
        let manager = Self {
            filters: IndexMap::new(),
            filter_chains: IndexMap::new(),
            global_filter_names: Vec::new(),
            pending_chains: IndexMap::new(),
        };
        // manager.add_default_filters();

        manager
    }
}
