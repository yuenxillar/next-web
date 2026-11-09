//! Shiro's `DefaultSubjectContext`: the state of a subject held in a map.
//!
//! It is the context a manager fills in while it resolves a call. Every value it
//! holds is an entry of a map, keyed by a constant of the type, except the
//! manager, which is the object the built subject works through rather than
//! state of the call.

use std::{any::Any, fmt::Display, sync::Arc};

use next_web_core::{any::AnyValue, async_trait};

use crate::core::{
    authc::{
        authentication_info::AuthenticationInfo, authentication_token::AuthenticationToken,
        bearer_token::BearerToken, host_authentication_token::HostAuthenticationToken,
    },
    session::{Session, SessionError, SessionId},
    subject::{
        Subject, principal_collection::PrincipalCollection, subject_context::SubjectContext,
    },
    util::map_context::MapContext,
};

#[cfg(not(feature = "web"))]
use crate::core::mgt::security_manager::SecurityManager;
#[cfg(feature = "web")]
use crate::web::mgt::web_security_manager::WebSecurityManager;

/// The subject context of the port: a map of values beside the manager.
///
/// A context is the bag of state a subject is built from. The identity, the
/// session, the authenticated flag, the host and the token of a login are all
/// entries of the [`MapContext`], each under the key of the constant that names
/// it; the manager is a field, because it is the object the subject works
/// through rather than something the call resolved.
///
/// A value is read back as the type it was written with. A reader that names
/// another type reads an absent value rather than an error, so a context is only
/// as typed as the code that fills it in: a key written with one type and read
/// as another looks the same as a key that was never written.
///
/// Cloning the context copies the map and the manager handle, and the two copies
/// are then independent.
#[derive(Clone)]
pub struct DefaultSubjectContext {
    map_context: MapContext,

    #[cfg(not(feature = "web"))]
    security_manager: Option<Arc<dyn SecurityManager>>,

    #[cfg(feature = "web")]
    security_manager: Option<Arc<dyn WebSecurityManager>>,
}

impl DefaultSubjectContext {
    /// The key of the entry that records whether a session may be opened for
    /// the subject.
    ///
    /// A context that does not hold the entry answers `true`, so only a caller
    /// that turns sessions off writes it.
    pub const SESSION_CREATION_ENABLED: &str = stringify!(format!(
        "{}.SESSION_CREATION_ENABLED",
        std::any::type_name::<Self>()
    ));

    /// The session attribute that records the principals of the identity.
    ///
    /// A later call that presents the same session is built from this value, so
    /// an identity survives a request that carries nothing but a session
    /// identifier. It is public because the code that writes the attribute of a
    /// login and the code that reads it back are not always in this crate.
    pub const PRINCIPALS_SESSION_KEY: &str = stringify!(format!(
        "{}_PRINCIPALS_SESSION_KEY",
        std::any::type_name::<Self>()
    ));

    /// The session attribute that records whether the identity was
    /// authenticated.
    ///
    /// It is what makes a subject of a later call authenticated without a new
    /// login: the session says that the credentials were checked in it.
    pub const AUTHENTICATED_SESSION_KEY: &str = stringify!(format!(
        "{}_AUTHENTICATED_SESSION_KEY",
        std::any::type_name::<Self>()
    ));

    const SESSION_ID: &str = stringify!(format!("{}.SESSION_ID", std::any::type_name::<Self>()));

    const AUTHENTICATION_TOKEN: &str = stringify!(format!(
        "{}.AUTHENTICATION_TOKEN",
        std::any::type_name::<Self>()
    ));

    const AUTHENTICATION_INFO: &str = stringify!(format!(
        "{}.AUTHENTICATION_INFO",
        std::any::type_name::<Self>()
    ));

    const SUBJECT: &str = stringify!(format!("{}.SUBJECT", std::any::type_name::<Self>()));

    const PRINCIPALS: &str = stringify!(format!("{}.PRINCIPALS", std::any::type_name::<Self>()));

    const SESSION: &str = stringify!(format!("{}.SESSION", std::any::type_name::<Self>()));

    const AUTHENTICATED: &str =
        stringify!(format!("{}.AUTHENTICATED", std::any::type_name::<Self>()));

    const HOST: &str = stringify!(format!("{}.HOST", std::any::type_name::<Self>()));

    /// Creates a context that starts from the values of another one.
    ///
    /// # Arguments
    ///
    /// * `context` - The context to copy. Every entry of it is copied, and so is
    ///   the manager it answers with.
    ///
    /// The entries are shared rather than deep-copied: changing a value in the
    /// new context leaves the context it was copied from untouched, but a value
    /// that itself holds shared state is shared by both. It is `async` because
    /// the manager of the source context is resolved before it is taken over.
    pub async fn new(context: &dyn SubjectContext) -> Self {
        Self {
            map_context: MapContext::from_context(context),
            security_manager: context.resolve_security_manager().await.map(Clone::clone),
        }
    }

    /// Creates a context that holds nothing but the manager it is given.
    ///
    /// # Arguments
    ///
    /// * `manager` - The manager the built subject is to work through.
    #[cfg(not(feature = "web"))]
    pub fn from_security_manager(manager: Arc<dyn SecurityManager>) -> Self {
        Self {
            map_context: Default::default(),
            security_manager: Some(manager),
        }
    }

    /// Creates a context that holds nothing but the manager it is given.
    ///
    /// # Arguments
    ///
    /// * `manager` - The manager the built subject is to work through.
    #[cfg(feature = "web")]
    pub fn from_security_manager(manager: Arc<dyn WebSecurityManager>) -> Self {
        Self {
            map_context: Default::default(),
            security_manager: Some(manager),
        }
    }

    /// Reads an entry back as the type it was written with.
    ///
    /// # Arguments
    ///
    /// * `key` - The key the value was written under.
    ///
    /// A value that was written as another type reads as [`None`] rather than
    /// as an error, and so does an entry that was never written.
    fn get_type_value<T: 'static>(&self, key: &str) -> Option<&T> {
        self.map_context
            .get(key)
            .and_then(|value| value.as_value::<T>())
    }

    /// Writes an entry, replacing the value under the same key.
    ///
    /// # Arguments
    ///
    /// * `key` - The key of the entry.
    /// * `value` - The value to write.
    fn set_value(&mut self, key: impl ToString, value: AnyValue) {
        self.map_context.insert(key.to_string(), value);
    }

    /// Replaces the manager the built subject works through.
    ///
    /// # Arguments
    ///
    /// * `manager` - The manager to hand the subject to.
    #[cfg(not(feature = "web"))]
    pub fn set_security_manager(&mut self, manager: Arc<dyn SecurityManager>) {
        self.security_manager = Some(manager);
    }

    /// Replaces the manager the built subject works through.
    ///
    /// # Arguments
    ///
    /// * `manager` - The manager to hand the subject to.
    #[cfg(feature = "web")]
    pub fn set_security_manager(&mut self, manager: Arc<dyn WebSecurityManager>) {
        self.security_manager = Some(manager);
    }
}

#[async_trait]
impl SubjectContext for DefaultSubjectContext {
    fn get_session_id(&self) -> Option<&SessionId> {
        self.get_type_value::<SessionId>(Self::SESSION_ID)
    }

    fn set_session_id(&mut self, session_id: SessionId) {
        self.set_value(Self::SESSION_ID, AnyValue::BoxedValue(Box::new(session_id)));
    }

    fn get_subject(&self) -> Option<&dyn Subject> {
        self.get_type_value::<Box<dyn Subject>>(Self::SUBJECT)
            .map(AsRef::as_ref)
    }

    fn set_subject(&mut self, subject: Box<dyn Subject>) {
        self.set_value(Self::SUBJECT, AnyValue::BoxedValue(Box::new(subject)));
    }

    fn get_principals(&self) -> Option<&Arc<dyn PrincipalCollection>> {
        self.get_type_value::<Arc<dyn PrincipalCollection>>(Self::PRINCIPALS)
    }

    fn set_principals(&mut self, principals: Arc<dyn PrincipalCollection>) {
        if !principals.is_empty() {
            self.set_value(Self::PRINCIPALS, AnyValue::BoxedValue(Box::new(principals)));
        }
    }

    #[cfg(not(feature = "web"))]
    async fn resolve_security_manager(&self) -> Option<&Arc<dyn SecurityManager>> {
        self.security_manager.as_ref()
    }

    #[cfg(feature = "web")]
    async fn resolve_security_manager(&self) -> Option<&Arc<dyn WebSecurityManager>> {
        self.security_manager.as_ref()
    }

    async fn resolve_principals(
        &self,
    ) -> Result<Option<Arc<dyn PrincipalCollection>>, SessionError> {
        if let Some(principals) = self.get_principals() {
            return Ok(Some(principals.clone()));
        }

        // The principals of the login that just happened.
        if let Some(info) = self.get_authentication_info() {
            if let Some(principals) = info.get_principals() {
                return Ok(Some(principals.clone()));
            }
        }

        // The principals of the subject the context was built from.
        if let Some(subject) = self.get_subject() {
            if let Some(principals) = subject.get_principals().await {
                return Ok(Some(principals.clone()));
            }
        }

        // The principals the session of the request holds.
        if let Some(session) = self.resolve_session() {
            let principals = session
                .get_attribute(Self::PRINCIPALS_SESSION_KEY)
                .await?
                .and_then(|value| value.to_value::<Arc<dyn PrincipalCollection>>().cloned());

            if let Some(principals) = principals {
                return Ok(Some(principals));
            }
        }

        Ok(None)
    }

    fn get_session(&self) -> Option<&Arc<dyn Session>> {
        self.get_type_value::<Arc<dyn Session>>(Self::SESSION)
    }

    fn set_session(&mut self, session: Arc<dyn Session>) {
        self.set_value(Self::SESSION, AnyValue::BoxedValue(Box::new(session)));
    }

    fn resolve_session(&self) -> Option<&Arc<dyn Session>> {
        match self.get_session() {
            Some(session) => Some(session),
            None => {
                let subject = self.get_subject();
                if let Some(subject) = subject {
                    return subject.get_session();
                }
                None
            }
        }
    }

    fn is_authenticated(&self) -> bool {
        self.map_context
            .get(Self::AUTHENTICATED)
            .map(|value| value.as_boolean().unwrap_or_default())
            .unwrap_or_default()
    }

    fn set_authenticated(&mut self, authc: bool) {
        self.set_value(Self::AUTHENTICATED, AnyValue::Boolean(authc));
    }

    fn is_session_creation_enabled(&self) -> bool {
        self.map_context
            .get(Self::SESSION_CREATION_ENABLED)
            .map(|value| value.as_boolean().unwrap_or(true))
            .unwrap_or(true)
    }

    fn set_session_creation_enabled(&mut self, enabled: bool) {
        self.set_value(Self::SESSION_CREATION_ENABLED, AnyValue::Boolean(enabled));
    }

    async fn resolve_authenticated(&self) -> Result<bool, SessionError> {
        if self.is_authenticated() || self.get_authentication_info().is_some() {
            return Ok(true);
        }
        if let Some(session) = self.resolve_session() {
            return Ok(session
                .get_attribute(Self::AUTHENTICATED_SESSION_KEY)
                .await?
                .and_then(|value| value.as_boolean())
                .unwrap_or_default());
        }
        Ok(false)
    }

    fn get_authentication_info(&self) -> Option<&dyn AuthenticationInfo> {
        self.get_type_value::<Arc<dyn AuthenticationInfo>>(Self::AUTHENTICATION_INFO)
            .map(AsRef::as_ref)
    }

    fn set_authentication_info(&mut self, info: Box<dyn AuthenticationInfo>) {
        // The context hands the authentication back as the shared value a
        // subject and the filters of its call read it through, so it is stored
        // the way `get_authentication_info` reads it.
        self.map_context.insert(
            Self::AUTHENTICATION_INFO.to_string(),
            AnyValue::BoxedValue(Box::new(Arc::<dyn AuthenticationInfo>::from(info))),
        );
    }

    fn get_authentication_token(&self) -> Option<&dyn AuthenticationToken> {
        self.get_type_value::<Arc<dyn AuthenticationToken>>(Self::AUTHENTICATION_TOKEN)
            .map(AsRef::as_ref)
    }

    fn set_authentication_token(&mut self, token: Box<dyn AuthenticationToken>) {
        // See `set_authentication_info`: the context stores the token as the
        // shared value `get_authentication_token` reads back.
        self.set_value(
            Self::AUTHENTICATION_TOKEN,
            AnyValue::BoxedValue(Box::new(Arc::<dyn AuthenticationToken>::from(token))),
        );
    }

    fn get_host(&self) -> Option<&str> {
        self.map_context.get(Self::HOST).map(|obj| obj.as_str())?
    }

    fn set_host(&mut self, host: String) {
        if !host.is_empty() {
            self.map_context
                .insert(Self::HOST.to_string(), AnyValue::String(host));
        }
    }

    async fn resolve_host(&self) -> Option<String> {
        let mut host = self.get_host().map(ToString::to_string);
        if host.is_none() {
            //check to see if there is an AuthenticationToken from which to retrieve it:
            let token = self.get_authentication_token();
            if let Some(token) = token {
                if let Some(host_authentication_token) =
                    (token as &dyn Any).downcast_ref::<BearerToken>()
                {
                    host = host_authentication_token
                        .get_host()
                        .map(ToString::to_string);
                }
            }
        }

        if host.is_none() {
            if let Some(session) = self.resolve_session() {
                host = session.host().await.ok().flatten();
            }
        }

        host
    }

    fn is_empty(&self) -> bool {
        self.map_context.is_empty()
    }

    fn values(&self) -> Vec<(String, AnyValue)> {
        self.map_context
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }
}

impl Display for DefaultSubjectContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DefaultSubjectContext")
    }
}

impl Default for DefaultSubjectContext {
    fn default() -> Self {
        Self {
            map_context: Default::default(),
            security_manager: Default::default(),
        }
    }
}
