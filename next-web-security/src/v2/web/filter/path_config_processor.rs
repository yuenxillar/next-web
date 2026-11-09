//! The contract of a filter that accepts the configuration of a path: Apache
//! Shiro's `PathConfigProcessor`.
//!
//! A chain definition hands the text in brackets to the filter it names, and a
//! filter that implements this trait decides what happens to the text, while the
//! blanket implementation routes the call to the
//! [`PathMatchingFilter`](crate::web::filter::path_matching_filter::PathMatchingFilter)
//! the filter is built on, which is where the paths and their configurations live.

use next_web_core::Required;

use crate::web::filter::path_matching_filter::PathMatchingFilter;

/// A filter that processes the configuration a chain gives one of its paths.
///
/// Apache Shiro's `PathConfigProcessor`. The blanket implementation covers every
/// filter that holds a [`PathMatchingFilter`], so a filter of the port implements
/// the trait by being built on the path matching filter.
pub trait PathConfigProcessor {
    /// Records the configuration of a path.
    ///
    /// # Arguments
    ///
    /// * `path` - The path pattern the chain protects.
    /// * `config` - The text in the brackets of the chain definition, with the
    ///   enclosing brackets already removed.
    fn process_path_config(&mut self, path: &str, config: &str);
}

impl<T> PathConfigProcessor for T
where
    T: Required<PathMatchingFilter>,
{
    fn process_path_config(&mut self, path: &str, config: &str) {
        // Implementation goes her
        self.get_mut_object().process_path_config(path, config);
    }
}
