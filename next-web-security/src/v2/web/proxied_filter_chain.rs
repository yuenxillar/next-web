//! Shiro's `ProxiedFilterChain`: a filter chain built from a list of filters
//! that runs in front of another chain.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use next_web_core::{
    async_trait,
    http::{
        HttpRequest, HttpResponse,
        filter::{FilterError, HttpFilter, HttpFilterChain},
    },
};

/// A chain that runs the filters of an inner chain in front of an outer one.
///
/// The position it reached is shared by the clones of the instance, so a filter
/// that hands the chain on as an owned value continues the chain where it was.
///
/// The filters are the shared values of the chain the request is served by: the
/// proxy holds one [`Arc`] to the list and never copies a filter.
#[derive(Clone)]
pub struct ProxiedFilterChain {
    orig: Box<dyn HttpFilterChain>,
    filters: Arc<Vec<Arc<dyn HttpFilter>>>,
    index: Arc<AtomicUsize>,
}

impl ProxiedFilterChain {
    /// Creates a chain that runs `filters` and then `orig`.
    ///
    /// # Arguments
    ///
    /// * `orig` - The chain that runs once the filters of this one are done.
    /// * `filters` - The filters of the chain, shared with the chain definition.
    pub fn new(orig: Box<dyn HttpFilterChain>, filters: Arc<Vec<Arc<dyn HttpFilter>>>) -> Self {
        Self {
            orig,
            filters,
            index: Arc::new(AtomicUsize::default()),
        }
    }

    /// Returns the chain that runs after the filters of this one.
    pub fn orig(&self) -> &dyn HttpFilterChain {
        self.orig.as_ref()
    }

    /// Returns the filters of this chain, in the order they run.
    pub fn filters(&self) -> &[Arc<dyn HttpFilter>] {
        self.filters.as_slice()
    }
}

#[async_trait]
impl HttpFilterChain for ProxiedFilterChain {
    async fn do_filter(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) -> Result<(), FilterError> {
        if self.filters.len() == self.index.load(Ordering::Relaxed) {
            self.orig.do_filter(request, response).await
        } else {
            let index = self.index.fetch_add(1, Ordering::Relaxed);

            if let Some(filter) = self.filters.get(index) {
                return filter.do_filter(request, response, self).await;
            }

            Ok(())
        }
    }
}
