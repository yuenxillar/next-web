//! The filter that runs for the paths it was configured for, with the
//! configuration of each: Apache Shiro's `PathMatchingFilter`.
//!
//! A chain definition gives a filter a path and, in brackets, a requirement:
//! `roles[admin]` on `/admin/**` asks the roles filter about every request under
//! `/admin/`. A filter that was given no path passes every request through, so
//! the filter alone never protects anything — the chain definition decides.

use std::ops::{Deref, DerefMut};

use next_web_core::{
    Named,
    any::AnyValue,
    async_trait,
    error::BoxError,
    http::{HttpRequest, HttpResponse},
    util::{
        indexmap::IndexMap,
        matcher::{AntPathMatcher, PatternMatcher},
    },
};
use tracing::trace;

use crate::web::filter::{
    access_control_filter::AccessControlFilterExt,
    advice_filter::{AdviceFilter, AdviceFilterExt},
};

/// The paths a filter serves, and the configuration of each.
///
/// Apache Shiro's `PathMatchingFilter`. The filter is asked about a request only
/// when the path of the request matches one of the paths it holds; the first
/// path that matches wins, in the order the chain definition listed them.
///
/// The type is generic over the matcher, [`AntPathMatcher`] by default, so a
/// filter can be given another pattern grammar.
#[derive(Clone)]
pub struct PathMatchingFilter<T = AntPathMatcher> {
    path_matcher: T,
    pub(crate) applied_paths: IndexMap<String, AnyValue>,
    pub(crate) advice_filter: AdviceFilter,
}

impl<T> PathMatchingFilter<T> {
    /// Returns the paths this filter was configured for, with the configuration
    /// of each path.
    ///
    /// A path-matching filter holds the paths of the chains it serves — the
    /// `appliedPaths` of Apache Shiro — and a filter that was never given one
    /// passes every request through.
    pub fn get_applied_paths(&self) -> &IndexMap<String, AnyValue> {
        &self.applied_paths
    }

    /// Records the configuration of one path.
    ///
    /// A configuration that is not empty is split on commas into a list — the
    /// roles, permissions or methods the path requires — and an empty one is
    /// stored as [`AnyValue::Null`], which a filter reads as "the path is
    /// protected, with no requirement of its own". A path that is recorded again
    /// replaces the earlier configuration in place.
    ///
    /// # Arguments
    ///
    /// * `path` - The path pattern the chain protects.
    /// * `config` - The text in the brackets of the chain definition.
    pub fn process_path_config(&mut self, path: &str, config: &str) {
        if !config.is_empty() {
            let values = config
                .split(',')
                .map(ToString::to_string)
                .map(AnyValue::String)
                .collect::<Vec<_>>();
            self.applied_paths
                .insert(path.to_string(), AnyValue::Vec(values));
        } else {
            self.applied_paths.insert(path.to_string(), AnyValue::Null);
        }
    }
}
impl<T> PathMatchingFilter<T>
where
    T: Send + Sync,
    T: PatternMatcher,
{
    const DEFAULT_PATH_SEPARATOR: &str = "/";

    /// Returns whether the path of the request matches the given pattern.
    ///
    /// The match is tried as it is first. When it fails and either side ends
    /// with a single `/`, the slash is dropped from both and the match is tried
    /// again, so `/orders/` and `/orders` are the same path. Nothing else is
    /// normalized: a doubled slash, a `..` segment or a percent-encoded slash is
    /// not resolved here, and the filter sees the path exactly as the request
    /// carries it.
    ///
    /// # Arguments
    ///
    /// * `path` - The path pattern of the chain definition.
    /// * `request` - The request whose path is matched.
    pub fn paths_match(&self, mut path: &str, request: &dyn HttpRequest) -> bool {
        let mut req_path = request.path();

        let mut result = self.path_matcher.matches(path, req_path);

        if !result {
            if !req_path.is_empty()
                && !Self::DEFAULT_PATH_SEPARATOR.eq(req_path)
                && req_path.ends_with(Self::DEFAULT_PATH_SEPARATOR)
            {
                req_path = &req_path[0..req_path.len() - 1];
            }

            if !path.is_empty()
                && !Self::DEFAULT_PATH_SEPARATOR.eq(path)
                && path.ends_with(Self::DEFAULT_PATH_SEPARATOR)
            {
                path = &path[0..path.len() - 1];
            }

            result = self.path_matcher.matches(path, req_path);
        }

        result
    }

    /// The hook Apache Shiro runs once the request is over.
    ///
    /// The port keeps the signature so a filter can be ported as it is, but no
    /// part of this tree calls it: the chain ends with `cleanup` of
    /// [`AdviceFilterExt`]. The default does nothing and reports success.
    ///
    /// # Arguments
    ///
    /// * `request` - The request that was served.
    /// * `response` - The response of the request.
    /// * `error` - The error the request ended with.
    ///
    /// # Errors
    ///
    /// The default never fails; an override may report the error it was given.
    #[allow(unused_variables)]
    pub fn after_completion(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        error: BoxError,
    ) -> Result<(), BoxError> {
        Ok(())
    }

    async fn is_filter_chain_continued(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        path: &str,
        path_config: Option<AnyValue>,
        path_matching_filter_ext: Option<&dyn PathMatchingFilterExt>,
    ) -> bool {
        if self.is_enabled() {
            trace!(
                "Filter '{:?}' is enabled for the current request under path '{}' with config [{:?}].
                                Delegating to subclass implementation for 'onPreHandle' check.",
                self.get_name(),
                path,
                path_config.as_ref().map(|s| s.to_string())
            );

            // The filter is enabled for this specific request, so delegate to subclass implementations
            // so they can decide if the request should continue through the chain or not:
            return match path_matching_filter_ext {
                Some(ext) => ext.on_pre_handle(request, response, path_config).await,
                None => true,
            };
        }

        trace!(
            "Filter '{:?}' is disabled for the current request under path '{}' with config [{:?}].
                                The next element in the FilterChain will be called immediately.",
            self.get_name(),
            path,
            path_config.map(|s| s.to_string())
        );

        // This filter is disabled for this specific request,
        // return 'true' immediately to indicate that the filter will not process the request
        // and let the request/response to continue through the filter chain:
        true
    }
}

#[async_trait]
impl<T> AdviceFilterExt for PathMatchingFilter<T>
where
    T: Send + Sync,
    T: PatternMatcher,
{
    async fn pre_handle(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        ext: Option<&dyn PathMatchingFilterExt>,
    ) -> bool {
        if self.applied_paths.is_empty() {
            trace!(
                "applied_paths property is null or empty.  This Filter will passthrough immediately."
            );

            return true;
        }

        for path in self.applied_paths.keys() {
            // If the path does match, then pass on to the subclass implementation for specific checks
            //(first match 'wins'):
            if self.paths_match(path, request) {
                trace!(
                    "Current requestURI matches pattern '{}'.  Determining filter chain execution...",
                    path
                );
                let config = self.applied_paths.get(path);
                return self
                    .is_filter_chain_continued(request, response, path, config.cloned(), ext)
                    .await;
            }
        }

        // no path matched, allow the request to go through:
        true
    }
}

impl<T> Named for PathMatchingFilter<T> {
    fn name(&self) -> &str {
        "AdviceFilter"
    }
}

impl<T> Deref for PathMatchingFilter<T> {
    type Target = AdviceFilter;

    fn deref(&self) -> &Self::Target {
        &self.advice_filter
    }
}

impl<T> DerefMut for PathMatchingFilter<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.advice_filter
    }
}

impl<T> Default for PathMatchingFilter<T>
where
    T: Default,
{
    fn default() -> Self {
        Self {
            path_matcher: T::default(),
            applied_paths: IndexMap::new(),
            advice_filter: Default::default(),
        }
    }
}

/// The check a filter runs for the path it was configured for.
///
/// Apache Shiro's `onPreHandle`. The blanket implementation for an
/// [`AccessControlFilterExt`] answers with `is_access_allowed` and falls back to
/// `on_access_denied`, so a filter implements the decision once and gets the
/// path handling from here.
#[async_trait]
pub trait PathMatchingFilterExt
where
    Self: Send + Sync,
{
    /// Returns whether the request may continue for the matched path.
    ///
    /// The default lets the request through, which is what a filter with nothing
    /// to check does. The value is the configuration of the matched path, as
    /// [`PathMatchingFilter::process_path_config`] stored it.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    /// * `response` - The response of the request.
    /// * `mapped_value` - The configuration of the matched path.
    #[allow(unused_variables)]
    async fn on_pre_handle(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        true
    }
}

#[async_trait]
impl<T> PathMatchingFilterExt for T
where
    T: AccessControlFilterExt,
{
    #[allow(unused_variables)]
    async fn on_pre_handle(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        let _mapped_value = mapped_value.clone();
        self.is_access_allowed(request, response, mapped_value)
            .await
            || self
                .on_access_denied(request, response, _mapped_value)
                .await
    }
}
