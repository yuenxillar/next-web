//! Shiro's filter chain configuration: the filters an application brings, the
//! chains of its paths, and the URLs its filters redirect to.
//!
//! An application fills a [`FilterProxyConfigure`] in and hands it to
//! [`FilterProxy`](crate::web::filter_proxy::FilterProxy), which turns it into
//! the chain manager every request is resolved against.

use std::collections::HashMap;
use std::sync::Arc;

use next_web_core::http::filter::HttpFilter;
use next_web_core::util::indexmap::IndexMap;
use tracing::debug;

use crate::web::filter::{
    access_control_filter::AccessControlFilter,
    mgt::{
        default_filter::DefaultFilter, default_filter_chain_manager::DefaultFilterChainManager,
        filter_chain_manager::FilterChainManager,
    },
};

/// The configuration a proxy is built from.
///
/// It collects three things: the filters the application adds by name, the map
/// from URL patterns to chain definitions, and the three URLs the built-in
/// filters answer with — where a login is asked for, where a successful login
/// sends the client, and where a refused request is answered.
///
/// The default adds no filter and no chain. It still runs the built-in
/// invalid-request filter globally, asks for a login at
/// [`AccessControlFilter::DEFAULT_LOGIN_URL`] and sends a logged-in client to
/// `/`.
pub struct FilterProxyConfigure {
    filters: HashMap<String, Box<dyn HttpFilter>>,
    global_filters: Vec<String>,
    filter_chain_definition_map: Option<IndexMap<String, String>>,

    login_url: Option<String>,
    success_url: Option<String>,
    unauthorized_url: Option<String>,
}

impl FilterProxyConfigure {
    /// Adds a filter under a name the chain definitions refer to.
    ///
    /// The chains run this instance rather than a copy of it, so an application
    /// filter sees every request itself.
    ///
    /// # Arguments
    ///
    /// * `name` - The name a chain definition names the filter with, such as
    ///   `authc`. A later call with the same name replaces the filter.
    /// * `filter` - The filter the chains run.
    pub fn add_filter<K, V>(&mut self, name: K, filter: V)
    where
        K: ToString,
        V: HttpFilter + 'static,
    {
        self.filters.insert(name.to_string(), Box::new(filter));
    }

    /// Sets the list of filters that will be executed against every request.
    ///
    /// Defaults to [`InvalidRequestFilter`], which blocks known invalid request attacks.
    ///
    /// # Arguments
    ///
    /// * `global_filters` - The list of filters to execute before specific path filters.
    pub fn set_global_filters(&mut self, global_filters: Vec<String>) {
        self.global_filters = global_filters;
    }

    /// Sets the URL of the page that asks for credentials.
    ///
    /// The authentication filters send a client that is not authenticated
    /// there. An empty URL is not applied.
    ///
    /// # Arguments
    ///
    /// * `login_url` - The path of the login page of the application.
    pub fn set_login_url<T>(&mut self, login_url: T)
    where
        T: ToString,
    {
        self.login_url = Some(login_url.to_string());
    }

    /// Sets the URL a successful login sends the client on to.
    ///
    /// An empty URL is not applied.
    ///
    /// # Arguments
    ///
    /// * `success_url` - The path of the page a logged-in client lands on.
    pub fn set_success_url<T>(&mut self, success_url: T)
    where
        T: ToString,
    {
        self.success_url = Some(success_url.to_string());
    }

    /// Sets the URL a refused request is answered with.
    ///
    /// An empty URL is not applied. When no URL is set, a refusal is answered
    /// with a status code instead of a page.
    ///
    /// # Arguments
    ///
    /// * `unauthorized_url` - The path of the page of an unauthorized client.
    pub fn set_unauthorized_url<T>(&mut self, unauthorized_url: T)
    where
        T: ToString,
    {
        self.unauthorized_url = Some(unauthorized_url.to_string());
    }

    /// Returns the login URL, or `None` when none is configured.
    pub fn get_login_url(&self) -> Option<&str> {
        self.login_url.as_deref()
    }

    /// Returns the URL of a successful login, or `None` when none is
    /// configured.
    pub fn get_success_url(&self) -> Option<&str> {
        self.success_url.as_deref()
    }

    /// Returns the URL of an unauthorized client, or `None` when none is
    /// configured.
    pub fn get_unauthorized_url(&self) -> Option<&str> {
        self.unauthorized_url.as_deref()
    }

    /// Sets the chains of the application.
    ///
    /// The map is ordered: the first pattern that matches the path of a request
    /// names the chain that guards it, and the value is the comma-separated list
    /// of filter names of that chain, such as `authc, roles[admin]`.
    ///
    /// # Arguments
    ///
    /// * `filter_chain_definition_map` - The patterns and their chain
    ///   definitions, in the order they are matched.
    pub fn set_filter_chain_definition_map(
        &mut self,
        filter_chain_definition_map: IndexMap<String, String>,
    ) {
        self.filter_chain_definition_map = Some(filter_chain_definition_map);
    }

    /// Returns the chains of the application, or `None` when none is set.
    pub fn get_filter_chain_definition_map(&self) -> Option<&IndexMap<String, String>> {
        self.filter_chain_definition_map.as_ref()
    }

    /// Returns the filters added so far, for mutation.
    pub fn get_mut_filters(&mut self) -> &mut HashMap<String, Box<dyn HttpFilter>> {
        &mut self.filters
    }

    /// Returns the filters added so far, keyed by the name a chain uses.
    pub fn get_filters(&self) -> &HashMap<String, Box<dyn HttpFilter>> {
        &self.filters
    }

    /// Replaces the whole set of filters.
    ///
    /// # Arguments
    ///
    /// * `filters` - The filters, keyed by the name a chain uses.
    pub fn set_filters(&mut self, filters: HashMap<String, Box<dyn HttpFilter>>) {
        self.filters = filters;
    }

    /// Builds the chain manager a proxy resolves requests against.
    ///
    /// The configuration is consumed: the filters are moved into the manager,
    /// the built-in filters are added beside them, and a chain is created for
    /// every entry of the definition map. A `/**` chain is always created from
    /// the global filters, so a request no pattern claims still runs them. The
    /// login, success and unauthorized URLs are applied last, to the filters of
    /// the manager, and the chains are published once their filters are complete.
    ///
    /// # Returns
    ///
    /// The manager that holds the filters and the chains.
    pub fn create_filter_chain_manager(mut self) -> DefaultFilterChainManager {
        let mut manager = DefaultFilterChainManager::default();

        let len = self.get_filters().len();
        if len > 0 {
            let filters = self.filters.drain().collect::<Vec<_>>();
            for (name, filter) in filters {
                manager.add_application_filter(name, filter);
            }
        }

        // The pool of the manager holds every built-in filter before the chains
        // are created, so the global filters can be checked and run by every
        // chain.
        manager.add_necessary_filters();
        manager.set_global_filters(std::mem::take(&mut self.global_filters));

        // build up the chains:
        if let Some(chains) = self.filter_chain_definition_map.take() {
            if !chains.is_empty() {
                for (url, chain_definition) in chains {
                    manager.create_chain(url, chain_definition);
                }
            }
        }

        // create the default chain, to match anything the path matching would have missed
        // TODO this assumes ANT path matching, which might be OK here
        manager.create_default_chain("/**".into());

        // The chains share the filters of the pool, which are not published yet,
        // so every filter is still the only owner of itself and takes the URLs of
        // the application. A filter is configured once, however many chains name
        // it.
        for filter in manager.get_filters().values_mut() {
            let Some(filter) = Arc::get_mut(filter) else {
                debug!(
                    "The filter is already shared with a chain; the URLs of the application are \
                     not applied to it."
                );
                continue;
            };

            self.apply_global_properties_if_necessary(filter);
        }

        // Publish the chains now that every filter carries its paths and URLs.
        manager.finalize();

        manager
    }

    fn apply_global_properties_if_necessary(&self, filter: &mut dyn HttpFilter) {
        self.apply_login_url_if_necessary(filter);
        self.apply_success_url_if_necessary(filter);
        self.apply_unauthorized_url_if_necessary(filter);
    }

    fn apply_login_url_if_necessary(&self, filter: &mut dyn HttpFilter) {
        if let Some(url) = self.get_login_url() {
            if !url.is_empty() {
                // The filter that answers the login page takes the URL of the
                // application; every other filter has none to take.
                if let Some(config) = filter.filter_config_mut() {
                    config.apply_login_url(url);
                }
            }
        }
    }

    fn apply_success_url_if_necessary(&self, filter: &mut dyn HttpFilter) {
        if let Some(url) = self.get_success_url() {
            if !url.is_empty() {
                // The filter that answers a login sends the client on to the
                // page of the application; for every other filter there is no
                // page to send it to.
                if let Some(config) = filter.filter_config_mut() {
                    config.apply_success_url(url);
                }
            }
        }
    }

    fn apply_unauthorized_url_if_necessary(&self, filter: &mut dyn HttpFilter) {
        if let Some(url) = self.get_unauthorized_url() {
            if !url.is_empty() {
                // The filter that refuses a request answers with the page of
                // the application; a filter that never refuses one has none.
                if let Some(config) = filter.filter_config_mut() {
                    config.apply_unauthorized_url(url);
                }
            }
        }
    }
}

impl Default for FilterProxyConfigure {
    fn default() -> Self {
        Self {
            filters: Default::default(),
            global_filters: vec![
                DefaultFilter::Headers.name().to_string(),
                DefaultFilter::InvalidRequest.name().to_string(),
            ],
            login_url: Some(String::from(AccessControlFilter::<()>::DEFAULT_LOGIN_URL)),
            success_url: Some(String::from("/")),
            unauthorized_url: Default::default(),
            filter_chain_definition_map: Default::default(),
        }
    }
}
