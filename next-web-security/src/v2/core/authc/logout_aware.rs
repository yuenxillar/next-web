//! The contract of a component that is told when a subject logs out.

use crate::core::subject::principal_collection::PrincipalCollection;

/// A component that holds state for a logged-in subject and drops it on logout.
///
/// The security manager calls it on the authenticator when a subject logs out,
/// so the state a login left behind does not outlive the session.
pub trait LogoutAware
where
    Self: Send + Sync,
{
    /// Drops the state held for the subject.
    ///
    /// # Arguments
    ///
    /// * `principals` - The principals of the subject that logged out.
    fn on_logout(&self, principals: &dyn PrincipalCollection);
}
