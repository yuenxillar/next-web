//! Shiro's `DefaultWebSessionManager`: reads and writes the `JSESSIONID` cookie
//! of a request.
//!
//! The sessions themselves are held by the [`DefaultSessionManager`] this type
//! wraps; this layer decides which session a request names, tells the client the
//! identifier of a new one, and removes the cookie when the session ends.

use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
};

use next_web_core::{
    any::AnyValue,
    async_trait,
    http::{HttpRequest, HttpResponse},
};
use tracing::{debug, error, trace};

use crate::{
    core::{
        authz::authorization_error::AuthorizationError,
        cache::{
            cache_manager_aware::CacheManagerAware, default_cache_manager::DefaultCacheManager,
        },
        event::{event_bus_aware::EventBusAware, support::default_event_bus::DefaultEventBus},
        session::{
            Session, SessionError, SessionId,
            mgt::{
                default_session_manager::DefaultSessionManager,
                native_session_manager::NativeSessionManagerExt, session_context::SessionContext,
                session_manager::SessionManager,
                validating_session_manager::ValidatingSessionManagerExt,
            },
        },
    },
    web::{Cookie, SimpleCookie, util::forwarded_headers::ForwardedHeaders},
};

/// Shiro's `DefaultWebSessionManager`: a session manager that names its sessions
/// with a cookie.
///
/// By default a session is named by a `JSESSIONID` cookie that is `HttpOnly` but
/// not `Secure`, and the cookie is marked `Secure` on its own when the request
/// that started the session arrived over HTTPS. A deployment that terminates TLS
/// at a proxy sets a
/// [`ForwardedHeaders`](crate::web::util::forwarded_headers::ForwardedHeaders)
/// policy here as well as on its `ssl` filter, so a session that was started over
/// HTTPS keeps its cookie off plain HTTP even though the application only ever
/// sees the plain request of the proxy.
/// [`DefaultWebSessionManager::set_session_id_cookie_secure`] forces the
/// attribute on for every request and should be used when the application is
/// served over HTTPS.
///
/// The identifier of a session is read from the cookie. A path segment
/// parameter such as `/app;JSESSIONID=abc` and a query parameter of the same
/// name are read only when
/// [`DefaultWebSessionManager::set_session_id_url_rewriting_enabled`] is turned
/// on: an identifier in a URL leaks through logs, bookmarks and referrer
/// headers, and a link can fix the session a victim adopts, so URL rewriting is
/// off by default. The flag is also recorded in the request attribute
/// [`DefaultWebSessionManager::SESSION_ID_URL_REWRITING_ENABLED`].
#[derive(Clone)]
pub struct DefaultWebSessionManager {
    session_id_cookie: Arc<dyn Cookie>,
    default_session_manager: DefaultSessionManager,
    session_id_cookie_enabled: bool,
    session_id_url_rewriting_enabled: bool,
    forwarded_headers: ForwardedHeaders,
}

impl DefaultWebSessionManager {
    /// The request attribute that records where the session identifier came
    /// from: `cookie` or `url`.
    pub const REFERENCED_SESSION_ID_SOURCE: &str = stringify!(format!(
        "{}REFERENCED_SESSION_ID_SOURCE",
        std::std::any::type_name::<Self>()
    ));

    /// The request attribute that marks the session of the request as newly
    /// started.
    pub const REFERENCED_SESSION_IS_NEW: &str = stringify!(format!(
        "{}_REFERENCED_SESSION_IS_NEW",
        std::std::any::type_name::<Self>()
    ));

    /// The request attribute that marks the referenced session identifier as
    /// valid.
    ///
    /// It is set for every identifier a request presents, before the session is
    /// looked up, and removed again when the identifier turns out to name no
    /// session.
    pub const REFERENCED_SESSION_ID_IS_VALID: &str = stringify!(format!(
        "{}_REQUESTED_SESSION_ID_VALID",
        std::std::any::type_name::<Self>()
    ));

    /// The request attribute that holds the session identifier the request
    /// presented.
    pub const REFERENCED_SESSION_ID: &str = stringify!(format!(
        "{}_REQUESTED_SESSION_ID",
        std::std::any::type_name::<Self>()
    ));

    /// The request attribute that records whether session identifiers may be
    /// rewritten into URLs.
    pub const SESSION_ID_URL_REWRITING_ENABLED: &str = stringify!(format!(
        "{}_SESSION_ID_URL_REWRITING_ENABLED",
        std::std::any::type_name::<Self>()
    ));

    /// The name of the session cookie, and of the path and query parameter that
    /// may carry the identifier instead: `JSESSIONID`.
    pub const DEFAULT_SESSION_ID_NAME: &str = "JSESSIONID";
    const COOKIE_SESSION_ID_SOURCE: &str = "cookie";
    const URL_SESSION_ID_SOURCE: &str = "url";
}
impl DefaultWebSessionManager {
    /// Returns the cookie a session identifier is written to.
    pub fn get_session_id_cookie(&self) -> &Arc<dyn Cookie> {
        &self.session_id_cookie
    }

    /// Replaces the cookie a session identifier is written to.
    ///
    /// The attributes of the new cookie are copied for every identifier written.
    /// A template without a path is given the context path of the request, so
    /// the browser sends the cookie back for every path of the application.
    ///
    /// # Arguments
    ///
    /// * `cookie` - The cookie to copy the name and the attributes from.
    pub fn set_session_id_cookie<T: Cookie + 'static>(&mut self, cookie: T) {
        self.session_id_cookie = Arc::new(cookie);
    }

    /// Enables or disables the `Secure` attribute on the session cookie.
    /// Enable it when the application is served over HTTPS.
    pub fn set_session_id_cookie_secure(&mut self, secure: bool) {
        let mut cookie = SimpleCookie::from(self.session_id_cookie.as_ref());
        cookie.set_secure(secure);
        self.session_id_cookie = Arc::new(cookie);
    }

    /// Returns the policy that decides whether the forwarded headers are believed.
    pub fn get_forwarded_headers(&self) -> &ForwardedHeaders {
        &self.forwarded_headers
    }

    /// Sets the policy that decides whether the forwarded headers are believed.
    ///
    /// The policy decides whether the session cookie of a request is marked
    /// `Secure`. A request that arrives over plain HTTP from a proxy that
    /// terminates TLS is otherwise indistinguishable from one a client sent over
    /// plain HTTP, and the cookie would travel in the clear on the way back.
    ///
    /// # Arguments
    ///
    /// * `forwarded_headers` - The policy to apply.
    pub fn set_forwarded_headers(&mut self, forwarded_headers: ForwardedHeaders) {
        self.forwarded_headers = forwarded_headers;
    }

    /// Returns whether the request that started the session arrived over a secure
    /// transport, as far as the policy of the manager can tell.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being answered.
    fn is_secure_request(&self, request: &dyn HttpRequest) -> bool {
        self.forwarded_headers
            .is_secure(request)
            .unwrap_or_else(|| request.is_secure())
    }

    /// Returns whether a session identifier is written to a cookie.
    ///
    /// When it is disabled, a client is not told the identifier of the session
    /// it was given, and the session is only reachable through the session
    /// store.
    pub fn is_session_id_cookie_enabled(&self) -> bool {
        self.session_id_cookie_enabled
    }

    /// Sets whether a session identifier is written to a cookie.
    ///
    /// # Arguments
    ///
    /// * `enabled` - `false` to stop writing the cookie.
    pub fn set_session_id_cookie_enabled(&mut self, enabled: bool) {
        self.session_id_cookie_enabled = enabled;
    }

    /// Returns whether the manager records that session identifiers may be
    /// rewritten into URLs.
    ///
    /// The flag is only recorded, in the request attribute
    /// [`Self::SESSION_ID_URL_REWRITING_ENABLED`]: an identifier is read from the
    /// path and the query string whether the flag is on or off.
    pub fn is_session_id_url_rewriting_enabled(&self) -> bool {
        self.session_id_url_rewriting_enabled
    }

    /// Sets the flag that records whether session identifiers may be rewritten
    /// into URLs.
    ///
    /// # Arguments
    ///
    /// * `enabled` - The value recorded for a request.
    pub fn set_session_id_url_rewriting_enabled(&mut self, enabled: bool) {
        self.session_id_url_rewriting_enabled = enabled;
    }

    fn store_session_id(
        &self,
        session_id: &SessionId,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), &'static str> {
        // A session identifier of nothing names no session, and writing it would
        // give the client a cookie it cannot use.
        if !match session_id {
            SessionId::String(s) => !s.is_empty(),
            SessionId::Number(n) => *n != 0,
        } {
            return Err("session_id cannot be null when persisting for subsequent requests.");
        }

        let mut cookie = SimpleCookie::from(self.session_id_cookie.as_ref());
        cookie.set_value(session_id.to_string());
        // The session of a login belongs to the whole application: a cookie of
        // the login page alone would not be sent back on the next request, and
        // the client would arrive without the session it was given.
        if cookie.get_path().is_none() {
            cookie.set_path(req.context_path().unwrap_or("/").to_string());
        }
        cookie.set_secure(cookie.is_secure() || self.is_secure_request(&*req));
        cookie.save_to(None, resp);

        trace!(
            "Set session ID cookie for session with id {}",
            session_id.to_string()
        );

        Ok(())
    }

    /// Deletes the session cookie in the browser.
    ///
    /// The cookie is deleted under the path it was written for, because a browser
    /// only drops a cookie whose name, path and domain match the one it holds.
    /// A cookie template without a path is deleted under the context path of the
    /// request, and the `Secure` attribute is copied from the template or from
    /// whether the request arrived over HTTPS.
    ///
    /// The `Set-Cookie` header is appended without checking whether the response
    /// accepted it.
    ///
    /// # Arguments
    ///
    /// * `req` - The request of the call, used to resolve the path.
    /// * `resp` - The response the deletion is written to.
    pub fn remove_session_id_cookie(&self, req: &dyn HttpRequest, resp: &mut dyn HttpResponse) {
        // The cookie is removed under the path it was written for, so the
        // browser deletes the one it holds.
        let mut cookie = SimpleCookie::from(self.session_id_cookie.as_ref());
        if cookie.get_path().is_none() {
            cookie.set_path(req.context_path().unwrap_or("/").to_string());
        }
        cookie.set_secure(cookie.is_secure() || self.is_secure_request(&*req));
        cookie.remove_from(req, resp);
    }

    fn get_session_id_cookie_value(
        &self,
        req: &dyn HttpRequest,
        resp: &dyn HttpResponse,
    ) -> Option<String> {
        if !self.is_session_id_cookie_enabled() {
            debug!(
                "Session ID cookie is disabled - session id will not be acquired from a request cookie."
            );
            return None;
        }

        self.get_session_id_cookie().read_value(req, resp)
    }

    fn get_uri_path_segment_param_value(
        &self,
        req: &dyn HttpRequest,
        param_name: &str,
    ) -> Option<String> {
        let uri = req.uri().path();
        if uri.is_empty() {
            return None;
        }

        // Step 1: Remove query string (everything after '?')
        let uri = match uri.find('?') {
            Some(idx) => &uri[..idx],
            None => uri,
        };

        // Step 2: Find first ';' to check for path segment params
        let semicolon_idx = uri.find(';')?;

        // Step 3: Extract substring after first ';'
        let params = &uri[semicolon_idx + 1..];

        // Step 4: Build token: "paramName="
        let token = format!("{}=", param_name);

        // Step 5: Find *last* occurrence of token (to get latest param)
        let token_idx = params.rfind(&token)?;

        // Step 6: Extract value after token
        let mut value = &params[token_idx + token.len()..];

        // Step 7: Truncate at next ';' if exists (strip subsequent params)
        if let Some(next_semi) = value.find(';') {
            value = &value[..next_semi];
        }

        // Return owned String (clone only if needed)
        Some(value.to_string())
    }

    fn get_session_id_name(&self) -> &str {
        let name = self.session_id_cookie.get_name();
        name.unwrap_or(Self::DEFAULT_SESSION_ID_NAME)
    }

    /// Returns the session identifier the request names.
    ///
    /// The identifier is taken from the first of three places that has one: the
    /// session cookie, a path segment parameter named `JSESSIONID`
    /// (`/app;JSESSIONID=abc`), and a query parameter named after the session
    /// cookie. The source and the identifier are left as attributes of the
    /// request, and the identifier is marked valid before it is looked up; a
    /// lookup that then fails removes that mark through the invalidation
    /// callback.
    ///
    /// Nothing is validated here: the value is whatever the client sent, and it
    /// is the session store that decides whether it names a session. An
    /// identifier is a bearer credential, so one that leaks is a session that
    /// leaks.
    ///
    /// # Arguments
    ///
    /// * `req` - The request the identifier is read from, and where the
    ///   attributes are recorded.
    /// * `resp` - The response, which the cookie implementation may need.
    ///
    /// # Returns
    ///
    /// `None` when the request presents no identifier, or when the cookie is
    /// disabled and neither the path nor the query string carries one.
    pub fn get_session_id(
        &self,
        req: &mut dyn HttpRequest,
        resp: &dyn HttpResponse,
    ) -> Option<SessionId> {
        let id = self.get_session_id_cookie_value(req, resp);

        let mut r_id;
        match id {
            Some(id) => {
                // The identifier the client presented as its cookie is the one
                // the request names its session with.
                r_id = Some(id);
                req.set_attribute(
                    Self::REFERENCED_SESSION_ID_SOURCE,
                    AnyValue::String(Self::COOKIE_SESSION_ID_SOURCE.to_string()),
                );
            }
            None => {
                if self.is_session_id_url_rewriting_enabled() {
                    r_id =
                        self.get_uri_path_segment_param_value(req, Self::DEFAULT_SESSION_ID_NAME);
                    match r_id.as_ref() {
                        Some(_id) => {
                            req.set_attribute(
                                Self::REFERENCED_SESSION_ID_SOURCE,
                                AnyValue::String(Self::URL_SESSION_ID_SOURCE.to_string()),
                            );
                        }
                        None => {
                            let name = self.get_session_id_name();
                            let query_string = req.query();
                            if let Some(q_str) = query_string.as_ref() {
                                if q_str.contains(name) {
                                    r_id = req.parameter(name).map(ToString::to_string);
                                }
                            }

                            if r_id.is_none() {
                                if let Some(q_str) = query_string.as_ref() {
                                    let _name = name.to_lowercase();
                                    if q_str.contains(&_name) {
                                        r_id = req
                                            .parameter(&_name.to_lowercase())
                                            .map(ToString::to_string);
                                    }
                                }
                            }
                        }
                    };

                    if r_id.is_some() {
                        req.set_attribute(
                            Self::REFERENCED_SESSION_ID_SOURCE,
                            AnyValue::String(Self::URL_SESSION_ID_SOURCE.to_string()),
                        );
                    }
                } else {
                    // The URL is untrusted by default: an identifier in a path
                    // or a query string leaks through logs, bookmarks and
                    // referrer headers, and a link can fix the session a victim
                    // adopts. Only a deployment that deliberately enables URL
                    // rewriting reads one.
                    r_id = None;
                }
            }
        };
        if let Some(r_id) = r_id.as_ref() {
            req.set_attribute(Self::REFERENCED_SESSION_ID, AnyValue::String(r_id.clone()));
            // automatically mark it valid here.  If it is invalid, the
            // onUnknownSession method below will be invoked and we'll remove the attribute at that time.
            req.set_attribute(
                Self::REFERENCED_SESSION_ID_IS_VALID,
                AnyValue::Boolean(true),
            );
        }
        req.set_attribute(
            Self::SESSION_ID_URL_REWRITING_ENABLED,
            AnyValue::Boolean(self.is_session_id_url_rewriting_enabled()),
        );

        r_id.map(|sid| SessionId::String(sid))
    }

    fn _on_invalidation(&self, req: &mut dyn HttpRequest, resp: &mut dyn HttpResponse) {
        req.remove_attribute(Self::REFERENCED_SESSION_ID_IS_VALID);
        self.remove_session_id_cookie(req, resp);
    }
}

#[async_trait]
impl ValidatingSessionManagerExt for DefaultWebSessionManager {
    async fn on_expiration(
        &self,
        session: &Arc<dyn Session>,
        error: SessionError,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError> {
        self.default_session_manager
            .on_expiration(session, error, req, resp)
            .await?;
        self._on_invalidation(req, resp);
        Ok(())
    }
    async fn on_invalidation(
        &self,
        session: &dyn Session,
        ise: SessionError,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError> {
        self.default_session_manager
            .on_invalidation(session, ise, req, resp)
            .await?;
        self._on_invalidation(req, resp);
        Ok(())
    }

    async fn get_active_sessions(&self) -> Result<Vec<Arc<dyn Session>>, SessionError> {
        self.default_session_manager.get_active_sessions().await
    }
}

#[async_trait]
impl SessionManager for DefaultWebSessionManager {
    async fn start(
        &self,
        context: &dyn SessionContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn Session>, AuthorizationError> {
        let session = self
            .default_session_manager
            .start(context, req, resp)
            .await?;

        // The manager behind this one starts the session without knowing about the
        // cookie, and a session the client is not told the identifier of is a
        // session that the next request cannot present: the cookie is written here.
        if self.is_session_id_cookie_enabled() {
            if let Err(error) = self.store_session_id(session.id(), req, resp) {
                error!("Failed to store session ID cookie: {error}");
            }
        } else {
            debug!(
                "Session ID cookie is disabled. No cookie has been set for new session with id {}",
                session.id()
            );
        }

        Ok(session)
    }

    async fn get_session(&self, id: &SessionId) -> Result<Arc<dyn Session>, SessionError> {
        SessionManager::get_session(&self.default_session_manager, id).await
    }

    async fn start_session(
        &self,
        context: &dyn SessionContext,
    ) -> Result<Arc<dyn Session>, SessionError> {
        SessionManager::start_session(&self.default_session_manager, context).await
    }
}

#[async_trait]
impl NativeSessionManagerExt for DefaultWebSessionManager {
    async fn on_start(
        &self,
        session: &Arc<dyn Session>,
        _ctx: &dyn SessionContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) {
        if self.is_session_id_cookie_enabled() {
            let sesssion_id = session.id();
            if let Err(s) = self.store_session_id(sesssion_id, req, resp) {
                error!("Failed to store session ID cookie: {}", s);
            }
        } else {
            debug!(
                "Session ID cookie is disabled.  No cookie has been set for new session with id {}",
                session.id()
            );
        }

        req.remove_attribute(Self::REFERENCED_SESSION_ID_SOURCE);
        req.set_attribute(Self::REFERENCED_SESSION_IS_NEW, AnyValue::Boolean(true));
    }

    async fn on_stop(
        &self,
        session: &Arc<dyn Session>,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError> {
        self.default_session_manager.on_change(session).await?;
        self.remove_session_id_cookie(req, resp);
        Ok(())
    }

    async fn on_change(&self, session: &Arc<dyn Session>) -> Result<(), SessionError> {
        self.default_session_manager.on_change(session).await
    }
}

impl EventBusAware<DefaultEventBus> for DefaultWebSessionManager {
    fn set_event_bus(&mut self, event_bus: DefaultEventBus) {
        self.default_session_manager.set_event_bus(event_bus);
    }
}

impl CacheManagerAware<DefaultCacheManager> for DefaultWebSessionManager {
    fn set_cache_manager(&mut self, cache_manager: DefaultCacheManager) {
        self.default_session_manager
            .set_cache_manager(cache_manager);
    }
}

impl Deref for DefaultWebSessionManager {
    type Target = DefaultSessionManager;

    fn deref(&self) -> &Self::Target {
        &self.default_session_manager
    }
}

impl DerefMut for DefaultWebSessionManager {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.default_session_manager
    }
}

impl Default for DefaultWebSessionManager {
    fn default() -> Self {
        let mut cookie = SimpleCookie::new(Self::DEFAULT_SESSION_ID_NAME);
        cookie.set_http_only(true);
        Self {
            session_id_cookie: Arc::new(cookie),
            default_session_manager: Default::default(),
            session_id_cookie_enabled: true,
            session_id_url_rewriting_enabled: false,
            forwarded_headers: ForwardedHeaders::none(),
        }
    }
}
