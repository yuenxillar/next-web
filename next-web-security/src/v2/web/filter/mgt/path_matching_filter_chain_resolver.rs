//! The resolver that picks the chain of a request by its path: Apache Shiro's
//! `PathMatchingFilterChainResolver`.
//!
//! The names of the chains are the path patterns the application defined, so the
//! resolver asks the manager for every name in order and runs the filters of the
//! first one that matches. A request that matches no chain runs the rest of the
//! chain alone, which is the application itself.
//!
//! # The routes are read once
//!
//! The names of the chains and their trailing-slash variant are computed when the
//! resolver is built, not for every request: a request walks the routes without
//! asking the manager for a list of names, and a chain definition is immutable
//! once the manager is shared. A custom matcher is consulted for each route, so
//! the cost of a request is one match per route until one matches.

use std::sync::Arc;

use next_web_core::{
    http::{HttpRequest, HttpResponse, filter::HttpFilterChain},
    util::matcher::{AntPathMatcher, PatternMatcher},
};
use tracing::debug;

use crate::web::filter::mgt::{
    default_filter_chain_manager::DefaultFilterChainManager,
    filter_chain_manager::FilterChainManager,
};

/// The pattern of a chain, and the same pattern without a trailing slash.
///
/// The second form is what a request that ends in a slash is compared with, so
/// `/resource/menus/` reaches the chain declared for `/resource/menus`.
#[derive(Debug, Clone)]
struct ChainRoute {
    pattern: String,
    without_trailing_slash: String,
}

impl ChainRoute {
    fn new(pattern: &str) -> Self {
        Self {
            pattern: pattern.to_string(),
            without_trailing_slash: without_trailing_slash(pattern).to_string(),
        }
    }
}

/// The resolver from the path of a request to the chain that serves it.
///
/// Apache Shiro's `PathMatchingFilterChainResolver`. It holds the manager with the
/// chains and the matcher that compares a pattern with a path, both behind an
/// `Arc` so the resolver can be cloned into the layer that serves requests.
///
/// The order of the chain definitions decides which chain serves a request: the
/// first pattern that matches wins, so a broad pattern defined before a narrow one
/// hides the narrow one. A pattern is matched against the path of the request as it
/// arrived and, when that fails, against the same path with one trailing slash
/// removed.
#[derive(Clone)]
pub struct PathMatchingFilterChainResolver {
    filter_chain_manager: Arc<dyn FilterChainManager>,
    pattern_matcher: Arc<dyn PatternMatcher + Send + Sync>,
    routes: Arc<[ChainRoute]>,
}

impl PathMatchingFilterChainResolver {
    /// Creates a resolver over a manager of chains.
    ///
    /// The matcher is an [`AntPathMatcher`]; it can be replaced with
    /// [`Self::set_path_matcher`]. The chains of the manager are finalized before
    /// they are resolved, so a manager that was built directly can be handed over
    /// as it is.
    ///
    /// # Arguments
    ///
    /// * `filter_chain_manager` - The manager that holds the chains.
    pub fn new<T: FilterChainManager + 'static>(mut filter_chain_manager: T) -> Self {
        filter_chain_manager.finalize();

        let routes = routes_of(&filter_chain_manager);

        Self {
            filter_chain_manager: Arc::new(filter_chain_manager),
            pattern_matcher: Arc::new(AntPathMatcher::default()),
            routes: Arc::from(routes),
        }
    }

    /// Returns the chain that serves the request, if one matches.
    ///
    /// Returns [`None`] when the manager holds no chain, and when no pattern
    /// matches. The caller then runs the chain it passed in, which is the
    /// application itself without the filters of this tree.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served; its path is matched.
    /// * `_response` - The response of the request; unused.
    /// * `original_chain` - The chain that continues after the filters of the
    ///   matched chain.
    pub fn get_chain(
        &self,
        request: &dyn HttpRequest,
        _response: &dyn HttpResponse,
        original_chain: &dyn HttpFilterChain,
    ) -> Option<Box<dyn HttpFilterChain>> {
        if self.routes.is_empty() {
            debug!("No filter chains defined");
            return None;
        }

        let request_uri = request.path();
        let request_uri_no_trailing_slash = without_trailing_slash(request_uri);

        // The chain names of the manager are the path patterns the application
        // defined, and the first one that matches serves the request.
        for route in self.routes.iter() {
            if self.path_matches(&route.pattern, request_uri) {
                debug!(
                    "The chain [{}] matches the path [{}].",
                    route.pattern, request_uri
                );
                return Some(
                    self.filter_chain_manager
                        .proxy(original_chain, &route.pattern),
                );
            }

            // In Spring Web, both `/resource/menus` and `/resource/menus/` reach
            // the resource, and a chain declared for the first must not be
            // bypassed by the slash of the second.
            if (request_uri_no_trailing_slash != request_uri
                || route.without_trailing_slash != route.pattern)
                && self.path_matches(&route.without_trailing_slash, request_uri_no_trailing_slash)
            {
                debug!(
                    "The chain [{}] matches the path [{}] without its trailing slash.",
                    route.pattern, request_uri_no_trailing_slash
                );
                return Some(
                    self.filter_chain_manager
                        .proxy(original_chain, &route.pattern),
                );
            }
        }

        None
    }

    /// Returns whether a pattern matches a path.
    ///
    /// The comparison is the one of the matcher the resolver holds, so it follows
    /// the grammar of that matcher rather than the plain equality of strings.
    ///
    /// # Arguments
    ///
    /// * `pattern` - The path pattern of a chain definition.
    /// * `path` - The path of the request.
    pub fn path_matches(&self, pattern: &str, path: &str) -> bool {
        self.pattern_matcher.matches(pattern, path)
    }

    /// Returns the path without one trailing slash.
    ///
    /// The root `/` and the empty path are returned unchanged, so the result never
    /// becomes empty by accident.
    ///
    /// # Arguments
    ///
    /// * `path` - The path to shorten, which is borrowed from the input.
    pub fn remove_trailing_slash<'a>(&'a self, path: &'a str) -> &'a str {
        without_trailing_slash(path)
    }
}

/// Returns the path without one trailing slash, keeping `/` and the empty path.
fn without_trailing_slash(path: &str) -> &str {
    if !path.is_empty() && path != "/" && path.ends_with('/') {
        return &path[..path.len() - 1];
    }

    path
}

/// Reads the routes of the chains of a manager, in the order of the definitions.
fn routes_of(manager: &dyn FilterChainManager) -> Vec<ChainRoute> {
    manager
        .get_chain_names()
        .into_iter()
        .map(ChainRoute::new)
        .collect()
}

impl PathMatchingFilterChainResolver {
    /// Returns the matcher the resolver compares a pattern with a path.
    pub fn get_path_matcher(&self) -> &dyn PatternMatcher {
        self.pattern_matcher.as_ref()
    }

    /// Replaces the matcher the resolver compares a pattern with a path.
    ///
    /// # Arguments
    ///
    /// * `path_matcher` - The matcher to use from now on.
    pub fn set_path_matcher<T>(&mut self, path_matcher: T)
    where
        T: PatternMatcher + 'static,
        T: Send + Sync,
    {
        self.pattern_matcher = Arc::new(path_matcher);
    }

    /// Returns the manager that holds the chains.
    pub fn get_filter_chain_manager(&self) -> &dyn FilterChainManager {
        self.filter_chain_manager.as_ref()
    }

    /// Replaces the manager that holds the chains.
    ///
    /// # Arguments
    ///
    /// * `manager` - The manager to resolve chains with from now on.
    pub fn set_filter_chain_manager<T: FilterChainManager + 'static>(&mut self, mut manager: T) {
        manager.finalize();

        self.routes = Arc::from(routes_of(&manager));
        self.filter_chain_manager = Arc::new(manager);
    }
}

impl Default for PathMatchingFilterChainResolver {
    fn default() -> Self {
        Self::new(DefaultFilterChainManager::default())
    }
}
