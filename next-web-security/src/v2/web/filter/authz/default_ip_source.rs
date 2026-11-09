//! The IP source that names no address: Apache Shiro's `DefaultIpSource`.
//!
//! The filter that uses it decides by the lists it was configured with, and
//! refuses a request from an address those lists do not mention.

use crate::web::filter::authz::ip_source::IpSource;

/// The IP source with no addresses of its own.
///
/// Apache Shiro's `DefaultIpSource`, the source an
/// [`IpFilter`](crate::web::filter::authz::ip_filter::IpFilter) starts with. Both
/// lists are empty, so it never admits or refuses an address by itself; a filter
/// that keeps it refuses every request until the filter's own allowlist names the
/// client.
#[derive(Clone, Default)]
pub struct DefaultIpSource;

impl IpSource for DefaultIpSource {
    fn get_authorized_ips(&self) -> Vec<&str> {
        Vec::with_capacity(0)
    }

    fn get_denied_ips(&self) -> Vec<&str> {
        Vec::with_capacity(0)
    }
}
