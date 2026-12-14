//! The filter that runs at most once per request, and the wrapper that installs
//! a filter of the port in a chain: Apache Shiro's `OncePerRequestFilter`.
//!
//! Every filter of the port is a `OncePerRequestFilter` underneath. The wrapper
//! is what the chain actually runs; it keeps the once-per-request bookkeeping
//! around the hooks of [`AdviceFilterExt`].

use next_web_core::{
    Named, Required,
    any::AnyValue,
    async_trait,
    error::BoxError,
    http::{
        HttpRequest, HttpResponse,
        filter::{FilterError, HttpFilter, HttpFilterChain, HttpFilterConfig},
    },
};

use tracing::{debug, trace};

use crate::web::filter::{
    advice_filter::AdviceFilterExt,
    path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
};

/// The state a filter of the port carries into a chain.
///
/// Apache Shiro's `OncePerRequestFilter`. The type holds the name the filter is
/// registered under, whether it is enabled, and whether it runs at most once per
/// request; the work itself is the method of [`OncePerRequestFilterExt`].
///
/// A filter that is not [`Self::is_enabled`] passes every request through
/// without running. When [`Self::is_filter_once_per_request`] is set, the mark is a
/// request attribute named after the filter, so a request that re-enters the chain
/// while the filter is still running is recognized as already filtered.
#[derive(Clone)]
pub struct OncePerRequestFilter {
    name: Option<String>,
    enabled: bool,
    filter_once_per_request: bool,
}

impl OncePerRequestFilter {
    const ALREADY_FILTERED_SUFFIX: &str = ".FILTERED";

    /// Returns the name the filter is registered under, if it has one.
    pub fn get_name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Sets the name the filter is registered under.
    ///
    /// # Arguments
    ///
    /// * `name` - The name the chains refer to the filter with.
    pub fn set_name<T: ToString>(&mut self, name: T) {
        self.name = Some(name.to_string())
    }

    /// Returns whether the filter runs at all.
    ///
    /// A filter that is not enabled lets every request through and writes
    /// nothing; the default is enabled.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Sets whether the filter runs at all.
    ///
    /// # Arguments
    ///
    /// * `enabled` - Whether the filter runs; `false` turns it into a pass
    ///   through.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled
    }

    /// Returns whether the filter runs at most once per request.
    ///
    /// The default is `false`: a request that re-enters the chain runs the
    /// filter again.
    pub fn is_filter_once_per_request(&self) -> bool {
        self.filter_once_per_request
    }

    /// Sets whether the filter runs at most once per request.
    ///
    /// # Arguments
    ///
    /// * `filter_once_per_request` - Whether the mark of a finished filter stops
    ///   a second run within the same request.
    pub fn set_filter_once_per_request(&mut self, filter_once_per_request: bool) {
        self.filter_once_per_request = filter_once_per_request
    }

    /// Returns the name of the request attribute that marks the filter as run.
    ///
    /// The name is the name of the filter followed by `.FILTERED`, or the type
    /// name of the filter when it has no name. A filter that shares a name with
    /// another therefore shares the mark as well.
    pub fn get_already_filtered_attribute_name(&self) -> String {
        format!(
            "{}{}",
            self.get_name().unwrap_or(std::any::type_name::<Self>()),
            Self::ALREADY_FILTERED_SUFFIX
        )
    }
}

impl Default for OncePerRequestFilter {
    fn default() -> Self {
        Self {
            name: None,
            enabled: true,
            filter_once_per_request: Default::default(),
        }
    }
}

/// The work of a filter that runs at most once per request.
///
/// Apache Shiro's `OncePerRequestFilter` as a trait. The blanket implementation
/// covers every filter that is both an [`AdviceFilterExt`] and a
/// [`PathMatchingFilterExt`](crate::web::filter::path_matching_filter::PathMatchingFilterExt):
/// it runs the hooks in order and stops after a `pre_handle` that reported
/// `false`.
#[async_trait]
pub trait OncePerRequestFilterExt: Send + Sync {
    /// Runs the filter for a request that has not run it yet.
    ///
    /// The implementation of this tree — the blanket one, over every filter that
    /// is both an [`AdviceFilterExt`] and a
    /// [`PathMatchingFilterExt`](crate::web::filter::path_matching_filter::PathMatchingFilterExt) —
    /// runs `pre_handle`; when that reports `false` the filter has answered the
    /// request, the response is committed, and the chain is not entered. Otherwise
    /// it runs the rest of the chain and then `post_handle` and `cleanup`, so the
    /// error of the chain reaches `cleanup`.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    /// * `response` - The response of the request.
    /// * `chain` - The rest of the chain, entered only when the filter allows
    ///   the request to continue.
    ///
    /// # Errors
    ///
    /// Returns the error of the chain, or the one `cleanup` chose to report.
    async fn do_filter_internal(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        chain: &dyn HttpFilterChain,
    ) -> Result<(), BoxError>;
}

/// A filter of the port, as the chain runs it.
///
/// Apache Shiro applies `OncePerRequestFilter` by wrapping a filter in one; the
/// wrapper is the `HttpFilter` the chain holds, and the filter it wraps is the
/// one that decides. The wrapper consults the mark of
/// [`OncePerRequestFilter`] before it hands the request on, and forwards the name
/// and the login, success and unauthorized URLs to the filter it wraps.
#[derive(Clone)]
pub struct HttpFilterWrapper<T>(pub T);

impl<T> Named for HttpFilterWrapper<T>
where
    T: Named + Required<OncePerRequestFilter>,
{
    fn name(&self) -> &str {
        self.0.name()
    }
}

#[async_trait]
impl<T> HttpFilter for HttpFilterWrapper<T>
where
    T: Clone + 'static,
    T: Required<OncePerRequestFilter> + Required<PathMatchingFilter> + Named,
    T: AdviceFilterExt,
    T: PathMatchingFilterExt,
{
    async fn do_filter(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        filter_chain: &dyn HttpFilterChain,
    ) -> Result<(), FilterError> {
        let _self = <T as Required<OncePerRequestFilter>>::get_object(&self.0);
        let already_filtered_attribute_name = _self.get_already_filtered_attribute_name();
        trace!(
            "already_filtered_attribute_name: {}",
            already_filtered_attribute_name
        );

        if request
            .get_attribute(&already_filtered_attribute_name)
            .is_some()
            && _self.is_filter_once_per_request()
        {
            trace!(
                "Filter '{:?}' already executed.  Proceeding without invoking this filter.",
                _self.get_name()
            );

            filter_chain.do_filter(request, response).await
        } else if !_self.is_enabled() {
            debug!(
                "Filter '{:?}' is not enabled for the current request.  Proceeding without invoking this filter.",
                _self.get_name()
            );
            filter_chain.do_filter(request, response).await
        } else {
            trace!(
                "Filter '{:?}' not yet executed.  Executing now.",
                _self.get_name()
            );

            request.set_attribute(&already_filtered_attribute_name, AnyValue::Boolean(true));
            self.0
                .do_filter_internal(request, response, filter_chain)
                .await?;

            // Once the request has finished, we're done and we don't
            // need to mark as 'already filtered' any more.
            request.remove_attribute(&already_filtered_attribute_name);

            Ok(())
        }
    }

    fn filter_config_mut(&mut self) -> Option<&mut dyn HttpFilterConfig> {
        Some(self)
    }
}

/// The configuration hooks of a chain reach the filter the wrapper holds.
///
/// The wrapper is the `HttpFilter` a chain stores, so it is the value the
/// configuration of the application is handed. The name, the URLs and the path
/// are the ones of the filter it wraps: a filter of the port decides about them,
/// and the wrapper only carries the bookkeeping of the chain.
impl<T> HttpFilterConfig for HttpFilterWrapper<T>
where
    T: 'static,
    T: Required<OncePerRequestFilter> + Required<PathMatchingFilter> + Named,
    T: AdviceFilterExt,
    T: PathMatchingFilterExt,
{
    fn set_name(&mut self, name: &str) {
        <T as Required<OncePerRequestFilter>>::get_mut_object(&mut self.0).set_name(name)
    }

    fn apply_login_url(&mut self, login_url: &str) -> bool {
        // The wrapper is the filter the chain runs; the filter that answers the
        // login page is the one it wraps, so the property is applied there.
        self.0.apply_login_url(login_url)
    }

    fn apply_success_url(&mut self, success_url: &str) -> bool {
        self.0.apply_success_url(success_url)
    }

    fn apply_unauthorized_url(&mut self, unauthorized_url: &str) -> bool {
        self.0.apply_unauthorized_url(unauthorized_url)
    }

    fn process_path(&mut self, path: &str, config: Option<&str>) {
        // The path is what the filter of the port decides about, so it is recorded
        // on the filter the wrapper holds — the one the chain asks about it.
        <T as Required<PathMatchingFilter>>::get_mut_object(&mut self.0)
            .process_path_config(path, config.unwrap_or_default());
    }
}

#[async_trait]
impl<T> OncePerRequestFilterExt for T
where
    T: AdviceFilterExt + PathMatchingFilterExt,
{
    async fn do_filter_internal(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        chain: &dyn HttpFilterChain,
    ) -> Result<(), BoxError> {
        let continue_chain = self.pre_handle(request, response, Some(self)).await;

        if !continue_chain {
            // A filter that does not continue the chain has answered the request
            // itself — a redirect to the login page, an unauthorized status — so
            // the request is over and not failed. Apache Shiro's `AdviceFilter`
            // returns here as well.
            //
            // The response is marked as committed, which is how the layer of the
            // application tells an answered request from one the routes still
            // have to answer: a redirect or a `401` that was not committed would
            // be replaced by the answer of the routes.
            response.commit();

            return Ok(());
        }

        let mut error: Option<Box<dyn std::error::Error + Send + Sync>> = None;
        if let Err(err) = chain.do_filter(request, response).await {
            error = Some(err.into());
        }

        if let Err(err) = self.post_handle(request, response).await {
            error = Some(err);
        }
        trace!("Successfully invoked postHandle method");

        self.cleanup(request, response, error).await
    }
}
