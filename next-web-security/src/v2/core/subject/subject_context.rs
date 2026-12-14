//! What a subject is built from: the identity, the session and the manager.
//!
//! A subject cannot be built from a request alone. The code that read the
//! request knows the identifier of the session or the subject of the previous
//! call, and the manager knows what a realm said about the identity. The context
//! is where the two meet: the caller writes down what it knows, the manager
//! resolves the rest, and the subject is built from the result.
//!
//! Every getter answers with the value that was written into the context. Every
//! `resolve` method answers with what the value really is, falling back to the
//! authentication info, to the subject the context was built from, or to the
//! session. A manager calls the `resolve` methods; code that fills a context in
//! calls the getters.

use std::sync::Arc;

use next_web_core::{any::AnyValue, async_trait};

use crate::core::{
    authc::{authentication_info::AuthenticationInfo, authentication_token::AuthenticationToken},
    session::{Session, SessionError, SessionId},
    subject::{Subject, principal_collection::PrincipalCollection},
};

#[cfg(not(feature = "web"))]
use crate::core::mgt::security_manager::SecurityManager;
#[cfg(feature = "web")]
use crate::web::mgt::web_security_manager::WebSecurityManager;

/// The state a subject is built from.
///
/// It is Shiro's `SubjectContext`, the bag of values a manager resolved while it
/// worked on a call: the identity, the session, whether the identity was
/// authenticated, the host, and the manager itself. A manager fills one in, or
/// starts from the context of the subject the call already had, and hands it to
/// the code that builds the next [`Subject`], so the identity, the session and
/// the host survive from one subject to the next without the application
/// carrying them around.
///
/// A context is also a map of named values, and [`SubjectContext::values`] hands
/// those values out, which is how one context is copied into another. A value is
/// read back as the type it was written with; a reader that names another type
/// reads an absent value rather than an error.
///
/// The getters of this trait answer with what is in the context and nothing
/// else. The `resolve` methods are the ones a manager calls: they fall back to
/// the other places a value can come from, and they are the only ones that can
/// fail, because they are the only ones that read a session store.
#[async_trait]
pub trait SubjectContext
where
    Self: Send + Sync,
{
    /// Returns the identifier of the session the built subject is to use, when
    /// one was recorded.
    ///
    /// The identifier is what a manager resolves the session with, so it is the
    /// usual way to carry a session from one call to the next: a caller holds
    /// the identifier before it knows whether the session still exists.
    fn get_session_id(&self) -> Option<&SessionId>;

    /// Records the identifier of the session the built subject is to use.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session, as the caller presented
    ///   it.
    ///
    /// A context that holds an identifier is resolved into a session before the
    /// subject is built. A session that is no longer in the store is not an
    /// error of the context: the manager builds a subject without a session, or
    /// opens a new one, as its policy says.
    fn set_session_id(&mut self, session_id: SessionId);

    /// Returns the subject that was in use when the new one is being built, when
    /// the context was given one.
    ///
    /// It is how the state of a call survives a login: the subject of the
    /// unauthenticated call is put into the context, and the subject that comes
    /// out of the login takes the session, the host and the manager from it
    /// rather than starting from nothing.
    fn get_subject(&self) -> Option<&dyn Subject>;

    /// Records the subject that is in use while the new one is built.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject of the current call. The context takes
    ///   ownership of it.
    fn set_subject(&mut self, subject: Box<dyn Subject>);

    /// Returns the principals the built subject is to hold, when they were
    /// recorded.
    ///
    /// It answers with what was written into the context and nothing else. A
    /// manager that also has to look at the login and the session calls
    /// [`SubjectContext::resolve_principals`] instead.
    fn get_principals(&self) -> Option<&Arc<dyn PrincipalCollection>>;

    /// Returns the manager the built subject works through, when the context was
    /// given one.
    ///
    /// The manager is not an entry of the context map: it is the value the
    /// context was created with, and a context copied from another one is given
    /// the manager of the original explicitly. A context without a manager
    /// cannot build a subject that checks a permission.
    ///
    /// The method is `async` so a manager that resolves a default of its own can
    /// do so while it answers; the implementation of the port answers from the
    /// value it holds without waiting.
    #[cfg(not(feature = "web"))]
    async fn resolve_security_manager(&self) -> Option<&Arc<dyn SecurityManager>>;

    /// Returns the manager the built subject works through, when the context was
    /// given one.
    ///
    /// The manager is not an entry of the context map: it is the value the
    /// context was created with, and a context copied from another one is given
    /// the manager of the original explicitly. A context without a manager
    /// cannot build a subject that checks a permission.
    ///
    /// The method is `async` so a manager that resolves a default of its own can
    /// do so while it answers; the implementation of the port answers from the
    /// value it holds without waiting.
    #[cfg(feature = "web")]
    async fn resolve_security_manager(&self) -> Option<&Arc<dyn WebSecurityManager>>;

    /// Returns the principals the built subject is to hold, looking beyond the
    /// value that was written into the context.
    ///
    /// The sources are tried in this order:
    ///
    /// 1. the principals the context holds;
    /// 2. the principals of the authentication info of a login that just
    ///    happened;
    /// 3. the principals of the subject the context was built from;
    /// 4. the principals the session of the call records.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session of the call cannot be read. The
    /// last source is a read of the session store, which is why the method is
    /// `async` and why it is the only source that can fail.
    async fn resolve_principals(
        &self,
    ) -> Result<Option<Arc<dyn PrincipalCollection>>, SessionError>;

    /// Records the principals the built subject is to hold.
    ///
    /// # Arguments
    ///
    /// * `principals` - The identity of the subject, grouped by realm.
    ///
    /// An empty collection is not recorded, because it carries no identity: the
    /// context keeps reading as one that was not told anything.
    fn set_principals(&mut self, principals: Arc<dyn PrincipalCollection>);

    /// Returns the session the built subject is to use, when it was recorded.
    ///
    /// It does not look for a session anywhere else. Use
    /// [`SubjectContext::resolve_session`] when the session of the subject the
    /// context was built from also counts.
    fn get_session(&self) -> Option<&Arc<dyn Session>>;

    /// Records the session the built subject is to use.
    ///
    /// # Arguments
    ///
    /// * `session` - The session of the identity.
    ///
    /// Recording the session is less common than recording its identifier
    /// through [`SubjectContext::set_session_id`], because a caller normally
    /// holds the identifier of a session it did not open itself.
    fn set_session(&mut self, session: Arc<dyn Session>);

    /// Returns the session the built subject is to use, looking beyond the value
    /// that was written into the context.
    ///
    /// The session of the context is answered first. A context without one
    /// answers with the session of the subject it was built from, when that
    /// subject still holds one. It never opens a session and never reads the
    /// store, so it cannot fail and it cannot wait.
    fn resolve_session(&self) -> Option<&Arc<dyn Session>>;

    /// Returns whether the built subject is to count as authenticated, as
    /// recorded by [`SubjectContext::set_authenticated`].
    ///
    /// The answer is the recorded flag alone, not a claim about the credentials
    /// of the identity. A context that was never told answers `false`, so a
    /// manager that has other evidence calls
    /// [`SubjectContext::resolve_authenticated`].
    fn is_authenticated(&self) -> bool;

    /// Records whether the built subject is to count as authenticated.
    ///
    /// # Arguments
    ///
    /// * `authc` - Whether the credentials of the identity were checked.
    ///
    /// The flag is how a manager carries the outcome of a login into the subject
    /// it builds. Setting it without a login that checked the credentials
    /// produces a subject that reports an authentication nobody performed, so it
    /// is the last resort rather than the normal path.
    fn set_authenticated(&mut self, authc: bool);

    /// Returns whether a session may be opened for the built subject.
    ///
    /// A context that was never told answers `true`, which is the default of
    /// Shiro: most applications want a session, and only a stateless one turns
    /// the flag off.
    fn is_session_creation_enabled(&self) -> bool;

    /// Records whether a session may be opened for the built subject.
    ///
    /// # Arguments
    ///
    /// * `enabled` - Whether the subject may start a session of its own.
    ///
    /// With `false`, a request of the subject that would open a session gets
    /// none, and the code that asked has to work without one.
    fn set_session_creation_enabled(&mut self, enabled: bool);

    /// Returns whether the built subject is to count as authenticated, looking
    /// beyond the value that was written into the context.
    ///
    /// The recorded flag, or the authentication info of a login that just
    /// happened, answers `true`. Otherwise the flag the session of the call
    /// records is read, and a context without a session answers `false`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session of the call cannot be read.
    async fn resolve_authenticated(&self) -> Result<bool, SessionError>;

    /// Returns the authentication info of the login that just happened, when
    /// the manager put it here.
    ///
    /// It is what a realm returned for a token, and the context keeps it for the
    /// rest of the build: the principals and the authenticated flag of the new
    /// subject can both be read from it.
    fn get_authentication_info(&self) -> Option<&dyn AuthenticationInfo>;

    /// Records the authentication info of a login.
    ///
    /// # Arguments
    ///
    /// * `info` - What the realm returned for the token of the login.
    fn set_authentication_info(&mut self, info: Box<dyn AuthenticationInfo>);

    /// Returns the token of the login that is in progress, when one was recorded.
    ///
    /// The token is where the host of the subject can be read from when the
    /// request did not name one; see [`SubjectContext::resolve_host`].
    fn get_authentication_token(&self) -> Option<&dyn AuthenticationToken>;

    /// Records the token of a login.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
    fn set_authentication_token(&mut self, token: Box<dyn AuthenticationToken>);

    /// Returns the host the built subject originates from, when one was recorded.
    ///
    /// It answers with what was written into the context and nothing else. Use
    /// [`SubjectContext::resolve_host`] when the host of the token or of the
    /// session also counts.
    fn get_host(&self) -> Option<&str>;

    /// Records the host the built subject originates from.
    ///
    /// # Arguments
    ///
    /// * `host` - The address or the name the call came from.
    ///
    /// An empty host is not recorded: it says that the caller does not know
    /// where the call came from, which is a different thing from a host that has
    /// no name.
    fn set_host(&mut self, host: String);

    /// Returns the host the built subject originates from, looking beyond the
    /// value that was written into the context.
    ///
    /// The host of the context is answered first. A context without one reads
    /// the host of a token that carries it, then the host the session of the
    /// call records, and answers [`None`] when none of them has one. A host is
    /// optional, so having none is not an error.
    async fn resolve_host(&self) -> Option<String>;

    /// Returns whether the context holds no value at all.
    ///
    /// A context that holds only a manager is empty, because the manager is not
    /// an entry of the map. The answer tells a manager whether anything about
    /// the call is known, not whether a subject can be built.
    fn is_empty(&self) -> bool;

    /// Returns every entry of the context as a key and value pair.
    ///
    /// It is how a context is copied: the entries are read out of one context
    /// and written into another, which is what a context built from the context
    /// of the call it continues does.
    fn values(&self) -> Vec<(String, AnyValue)>;
}
