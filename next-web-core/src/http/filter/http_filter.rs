use std::any::Any;

use async_trait::async_trait;

use crate::{
    Named,
    http::{
        HttpRequest, HttpResponse,
        filter::{FilterError, HttpFilterChain},
    },
};

#[async_trait]
pub trait HttpFilter
where
    Self: Send + Sync,
    Self: Any,
    Self: Named,
{
    /// Serves the request, and hands it to the rest of the chain when the filter
    /// lets it through.
    ///
    /// This is the whole runtime contract of a filter. The configuration hooks
    /// that a chain uses while it is built — the name, the URLs of the
    /// application, the path a chain protects — are in `HttpFilterConfig`,
    /// behind the `http-filter-config` feature, so a build that only runs
    /// filters does not carry them.
    async fn do_filter(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        filter_chain: &dyn HttpFilterChain,
    ) -> Result<(), FilterError>;

    /// Returns the configuration hooks of this filter, when it has any.
    ///
    /// A filter that is renamed, configured per path, or handed the URLs of the
    /// application implements [`HttpFilterConfig`](crate::http::filter::HttpFilterConfig)
    /// and returns `Some(self)`; a filter that only serves requests keeps the
    /// default and returns [`None`].
    #[cfg(feature = "http-filter-config")]
    fn filter_config_mut(&mut self) -> Option<&mut dyn crate::http::filter::HttpFilterConfig> {
        None
    }
}
