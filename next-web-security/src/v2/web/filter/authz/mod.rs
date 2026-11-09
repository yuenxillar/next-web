//! The filters that authorize a request: the roles and permissions a chain
//! requires, the HTTP method of `rest`, the client address of `ip`, the port and
//! the transport of `port` and `ssl`, and the unconditional refusal of
//! `noAccess`.

/// The base of a filter that refuses a request with a redirect or a `401`.
pub mod authorization_filter;
/// The IP source that names no address, so only the filter's own lists decide.
pub mod default_ip_source;
/// The `rest` filter: derives the action of a permission from the HTTP method.
pub mod http_method_permission_filter;
/// The matcher of a client address against an address or a CIDR range.
pub mod ip_address_matcher;
/// The `ip` filter: admits an allowlist of client addresses and refuses a
/// denylist.
pub mod ip_filter;
/// The contract of a component that supplies the address lists of the IP
/// filter.
pub mod ip_source;
/// The `noAccess` filter: refuses every request with a `403`.
pub mod no_access_filter;
/// The `perms[...]` filter: requires the permissions a chain names.
pub mod permissions_authorization_filter;
/// The `port` filter: requires the request to arrive on the configured port.
pub mod port_filter;
/// The `roles[...]` filter: requires the roles a chain names.
pub mod roles_authorization_filter;
/// The `ssl` filter: requires a secure request and can add the HSTS header.
pub mod ssl_filter;
