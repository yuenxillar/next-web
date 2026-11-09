//! The filter that runs work before and after the rest of the chain: Apache
//! Shiro's `AdviceFilter`.
//!
//! A filter of this kind has three hooks — before the chain, after it, and once
//! more when it is over — and answers a request either by letting it continue or
//! by writing the answer itself. The port does not register the type under a
//! name; every filter that runs the chain, rather than deciding about it, is
//! built on it.

use std::ops::{Deref, DerefMut};

use next_web_core::{
    async_trait,
    error::BoxError,
    http::{HttpRequest, HttpResponse},
};

use crate::web::filter::{
    once_per_request_filter::OncePerRequestFilter, path_matching_filter::PathMatchingFilterExt,
};

/// The filter with a hook before and after the rest of the chain.
///
/// Apache Shiro's `AdviceFilter`. The type itself holds only the bookkeeping of
/// [`OncePerRequestFilter`]; the hooks are the methods of [`AdviceFilterExt`],
/// which the concrete filter implements.
#[derive(Clone)]
pub struct AdviceFilter {
    pub(crate) once_per_request_filter: OncePerRequestFilter,
}

impl Deref for AdviceFilter {
    type Target = OncePerRequestFilter;

    fn deref(&self) -> &Self::Target {
        &self.once_per_request_filter
    }
}

impl DerefMut for AdviceFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.once_per_request_filter
    }
}

impl Default for AdviceFilter {
    fn default() -> Self {
        Self {
            once_per_request_filter: Default::default(),
        }
    }
}

/// The three hooks of a filter that wraps the rest of the chain.
///
/// Apache Shiro's `AdviceFilter` as a trait. The chain calls them in order:
/// [`Self::pre_handle`] before the filters that follow, [`Self::post_handle`]
/// after them, and [`Self::cleanup`] last of all.
///
/// The defaults do nothing, so a filter that overrides none of them is a pass
/// through that runs the rest of the chain unchanged.
#[allow(unused_variables)]
#[async_trait]
pub trait AdviceFilterExt: Send + Sync {
    /// Runs before the rest of the chain, and decides whether it runs at all.
    ///
    /// The default returns `true`, which continues the chain. A filter that
    /// returns `false` has answered the request itself — a redirect, a `401`, a
    /// `403` — and the response is committed so the routes do not overwrite it.
    /// Nothing the filter did not write is sent, so a filter that returns
    /// `false` without writing a status leaves the client an empty answer.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    /// * `response` - The response the filter writes its answer to.
    /// * `ext` - The filter itself, when the caller has one to hand on; the
    ///   path matching filter passes its own extension so the requirement of the
    ///   matched path can be consulted.
    async fn pre_handle(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        ext: Option<&dyn PathMatchingFilterExt>,
    ) -> bool {
        true
    }

    /// Runs after the rest of the chain, whether or not it succeeded.
    ///
    /// The default does nothing. An error returned here replaces the error of
    /// the chain, and neither is written to the client — [`Self::cleanup`]
    /// receives it.
    ///
    /// # Arguments
    ///
    /// * `request` - The request that was served.
    /// * `response` - The response of the request.
    async fn post_handle(
        &self,
        request: &dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) -> Result<(), BoxError> {
        Ok(())
    }

    /// Runs last, with the error of the chain or of [`Self::post_handle`].
    ///
    /// The default hands the error on unchanged, so it reaches the layer that
    /// called the chain. A filter that logs the failure and answers the request
    /// itself overrides this and returns `Ok(())`.
    ///
    /// # Arguments
    ///
    /// * `request` - The request that was served.
    /// * `response` - The response of the request.
    /// * `error` - The error of the chain, or [`None`] when it succeeded.
    async fn cleanup(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        error: Option<BoxError>,
    ) -> Result<(), BoxError> {
        match error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Applies the login URL of the application to this filter.
    ///
    /// The default keeps the login URL the filter was built with and reports
    /// `false`; a filter that answers a login page takes the URL of the
    /// application and reports `true`.
    ///
    /// # Arguments
    ///
    /// * `login_url` - The path of the login page of the application.
    fn apply_login_url(&mut self, _login_url: &str) -> bool {
        false
    }

    /// Applies the success URL of the application to this filter.
    ///
    /// The default keeps the URL the filter was built with and reports `false`;
    /// a filter that answers a successful login takes the URL of the
    /// application and reports `true`.
    ///
    /// # Arguments
    ///
    /// * `success_url` - The path of the page a successful login returns to.
    fn apply_success_url(&mut self, _success_url: &str) -> bool {
        false
    }

    /// Applies the unauthorized URL of the application to this filter.
    ///
    /// The default keeps the URL the filter was built with and reports `false`;
    /// a filter that refuses a request takes the URL of the application and
    /// reports `true`.
    ///
    /// # Arguments
    ///
    /// * `unauthorized_url` - The path of the page a refused request returns to.
    fn apply_unauthorized_url(&mut self, _unauthorized_url: &str) -> bool {
        false
    }
}
