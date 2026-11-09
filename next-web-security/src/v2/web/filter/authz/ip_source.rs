//! The contract of the component that supplies the address lists of the
//! [`IpFilter`](crate::web::filter::authz::ip_filter::IpFilter): Apache Shiro's
//! `IpSource`.

/// A source of the address lists the IP filter decides by.
///
/// Apache Shiro's `IpSource`. The methods are asked on every request, so an
/// implementation may read a changeable store. The addresses are matched with
/// [`IpAddressMatcher`](crate::web::filter::authz::ip_address_matcher::IpAddressMatcher),
/// so an entry is a single address or a CIDR range.
pub trait IpSource
where
    Self: Send + Sync,
{
    /// Returns the addresses and ranges the filter admits.
    ///
    /// An entry the filter cannot parse counts as no match, so it admits nothing;
    /// it is not an error the filter reports.
    fn get_authorized_ips(&self) -> Vec<&str>;

    /// Returns the addresses and ranges the filter refuses.
    ///
    /// An entry the filter cannot parse counts as a match, so a malformed denylist
    /// entry refuses every request rather than admitting the address it was meant
    /// to name.
    fn get_denied_ips(&self) -> Vec<&str>;
}
