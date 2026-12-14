use next_web_core::http::HttpRequest;

use crate::authorization::AuthenticationManager;

/// An trait for resolving an AuthenticationManager based on the provided context
pub trait AuthenticationManagerResolver {
    /// Resolve an [`AuthenticationManager`] from the provided context.
    ///
    /// # Arguments
    ///
    /// * `context` - The context used to look up the appropriate manager.
    ///
    /// # Returns
    ///
    /// The [`AuthenticationManager`] to use, wrapped in a `Result`.
    fn resolve(&self, context: &dyn HttpRequest) -> &dyn AuthenticationManager;
}
