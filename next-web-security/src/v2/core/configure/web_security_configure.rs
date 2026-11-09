//! The marker of a web security configuration.

/// A type that marks a configuration of the web security stack.
///
/// The trait declares no method: it is a marker, so a configuration type can be
/// named in a bound without the framework depending on the fields it holds. A
/// type that implements it promises nothing beyond the marker; what a
/// configuration actually does is decided by the values it builds, not here.
pub trait WebSecurityConfigure {}
