//! The contract of a value that is destroyed explicitly.

/// A trait for types that can be explicitly consumed and destroyed.
///
/// Unlike [`Drop`], which runs implicitly when a value goes out of scope,
/// `Destroyable` requires the caller to give up ownership of the value
/// (`self`) and trigger destruction explicitly at a chosen point.
pub trait Destroyable {
    /// Consumes `self` and performs destruction.
    ///
    /// # Notes
    /// - Because this method takes `self` by value, the value cannot be used
    ///   afterward; ownership is transferred to the implementation.
    /// - Implementations should release any owned resources (memory, file
    ///   handles, connections, etc.) and must not leave the value in a
    ///   partially valid state that could be observed later.
    /// - This is *not* a substitute for [`Drop`]; `Drop` still runs for any
    ///   remaining fields unless explicitly handled.
    fn destroy(self);
}
