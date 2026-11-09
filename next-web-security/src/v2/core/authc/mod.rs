//! Shiro's authentication API: the tokens a subject presents, the info a realm
//! resolves for them, the matchers that compare credentials, and the
//! authenticator that asks the realms of the application.

/// The reasons a login can be refused, and what each of them tells a handler.
pub mod authentication_error;
/// The identity and the credentials a realm looked up for a token.
pub mod authentication_info;
/// What a subject presents to a realm: a principal, and usually credentials.
pub mod authentication_token;
/// The contract of the component that turns a token into an authentication.
pub mod authenticator;
/// A token that carries an opaque string instead of a user name and a password.
pub mod bearer_token;
/// The matchers that decide whether submitted credentials are the stored ones.
pub mod credential;
/// A token that also names the host it was submitted from.
pub mod host_authentication_token;
/// The contract of a component that is told when a subject logs out.
pub mod logout_aware;
/// The multi-realm authenticator and the strategies it applies to the realms.
pub mod pam;
/// A token that asks the subject to be remembered across sessions.
pub mod remember_me_authentication_token;
/// Shiro's in-memory authentication info.
pub mod simple_authentication_info;
/// The token of a user name and a password, the everyday login form.
pub mod username_password_token;

pub use authentication_error::AuthenticationError;
pub use authentication_info::AuthenticationInfo;
pub use authentication_token::AuthenticationToken;
pub use authenticator::Authenticator;
pub use simple_authentication_info::SimpleAuthenticationInfo;
