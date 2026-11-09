//! The optional configuration hooks of an [`HttpFilter`](super::HttpFilter).
//!
//! A filter is run through [`HttpFilter::do_filter`](super::HttpFilter::do_filter),
//! which is all a filter needs in order to serve a request. The hooks of this
//! module are the ones the configuration of an application uses while it builds
//! its chains: the name the chain knows the filter by, the URLs of the
//! application that answer a login or a refused request, and the path and
//! requirement of the chain the filter serves.
//!
//! They live outside the filter contract, behind the `http-filter-config`
//! feature, so a build that only runs filters does not carry them, and a filter
//! of an application implements only [`HttpFilter`](super::HttpFilter). A filter
//! the configuration of this port builds implements both.

/// The configuration a filter accepts while the chains of an application are
/// built.
///
/// The hooks are called before the application serves a request, with the
/// filter of the chain at hand, and never after. The defaults keep the value
/// the filter was built with, so a filter that accepts none of them implements
/// the trait with an empty block.
pub trait HttpFilterConfig: Send + Sync {
    /// Renames the filter.
    ///
    /// A chain resolves a filter by the name it was registered under; a filter
    /// that reports a name of its own is renamed with this hook.
    ///
    /// # Arguments
    ///
    /// * `name` - The name the filter reports from now on.
    fn set_name(&mut self, _name: &str) {}

    /// Applies the login URL of the application to the filter.
    ///
    /// # Arguments
    ///
    /// * `login_url` - The path of the login page of the application.
    ///
    /// # Returns
    ///
    /// `true` when the filter has a login page and took the URL, `false` when it
    /// has none and kept the URL it was built with.
    fn apply_login_url(&mut self, _login_url: &str) -> bool {
        false
    }

    /// Applies the success URL of the application to the filter.
    ///
    /// # Arguments
    ///
    /// * `success_url` - The path a successful login returns to.
    ///
    /// # Returns
    ///
    /// `true` when the filter sends a client on after a login and took the URL,
    /// `false` when it does not.
    fn apply_success_url(&mut self, _success_url: &str) -> bool {
        false
    }

    /// Applies the unauthorized URL of the application to the filter.
    ///
    /// # Arguments
    ///
    /// * `unauthorized_url` - The path a refused request returns to.
    ///
    /// # Returns
    ///
    /// `true` when the filter answers a refusal with the page of the application
    /// and took the URL, `false` when it does not.
    fn apply_unauthorized_url(&mut self, _unauthorized_url: &str) -> bool {
        false
    }

    /// Records the path of the chain the filter serves, with the requirement the
    /// definition put in brackets.
    ///
    /// A filter that decides per path — `authc`, `roles[admin]`, `port[8443]` —
    /// accepts the path here, before the first request arrives.
    ///
    /// # Arguments
    ///
    /// * `path` - The path pattern of the chain.
    /// * `config` - The text in the brackets of the definition, or [`None`] when
    ///   the definition named none.
    fn process_path(&mut self, _path: &str, _config: Option<&str>) {}
}
