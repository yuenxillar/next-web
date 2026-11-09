//! The classes that hold the filters and the chains of the application, and the
//! resolver that picks the chain a request is served by.

/// The filters the port registers under the names of a chain definition.
pub mod default_filter;
/// The manager that holds the filters and the chains of the application.
pub mod default_filter_chain_manager;
/// The contract of the manager that holds the filters and the chains.
pub mod filter_chain_manager;
/// The contract of the list of filters one chain runs.
pub mod named_filter_list;
/// The resolver that picks the chain of a request by its path.
pub mod path_matching_filter_chain_resolver;
/// The list of filters of one chain.
pub mod simple_mamed_filter_list;
