//! Shiro's `FilterProxy`: the filter an application installs in front of its
//! routes.
//!
//! The proxy turns a request into a subject, binds the subject to the request so
//! the route can extract it, and runs the filter chain the path of the request
//! resolves to.

use std::sync::{Arc, Mutex};

use crate::{
    core::subject::{Subject, support::default_subject_context::DefaultSubjectContext},
    web::{
        filter::mgt::path_matching_filter_chain_resolver::PathMatchingFilterChainResolver,
        filter_proxy_configure::FilterProxyConfigure,
        mgt::{
            default_web_security_manager::DefaultWebSecurityManager,
            web_security_manager::WebSecurityManager,
        },
        subject::web_subject::WebSubject,
    },
};

use next_web_core::{
    Named, async_trait,
    http::{
        HttpRequest, HttpResponse, HttpResponseShare,
        filter::{FilterError, HttpFilter, HttpFilterChain},
    },
    util::indexmap::IndexMap,
};

/// Shiro's `FilterProxy`: the single filter an application installs in front of
/// its routes.
///
/// One request goes through it in four steps: the subject of the request is
/// built, the subject is given a response of its own so a filter can write the
/// session cookie through it, the chain of the request's path runs, and the
/// headers that response holds are copied into the real one. The subject is also
/// bound to the request, which is what lets a route handler extract it with
/// [`CurrentSubject`](crate::web::extract::CurrentSubject).
///
/// The chain of a request is chosen by the
/// [`PathMatchingFilterChainResolver`] built from the [`FilterProxyConfigure`]
/// of the application; a request no pattern claims runs the chain the proxy was
/// called with.
#[derive(Clone)]
pub struct FilterProxy {
    security_manager: Arc<dyn WebSecurityManager>,
    filter_chain_resolver: Option<PathMatchingFilterChainResolver>,
}

impl FilterProxy {
    /// Creates a proxy from a security manager it takes ownership of.
    ///
    /// # Arguments
    ///
    /// * `security_manager` - The manager subjects are built and authorized
    ///   through.
    /// * `configure` - The filters and the chains of the application.
    pub fn new<S>(security_manager: S, configure: FilterProxyConfigure) -> Self
    where
        S: WebSecurityManager + 'static,
    {
        Self::with_shared_manager(Arc::new(security_manager), configure)
    }

    /// Creates a proxy from a security manager that is already shared by the
    /// application context and its other web components.
    pub fn with_shared_manager(
        security_manager: Arc<dyn WebSecurityManager>,
        configure: FilterProxyConfigure,
    ) -> Self {
        tracing::debug!("Creating FilterProxy instance.");

        let mut proxy = Self {
            security_manager,
            filter_chain_resolver: Default::default(),
        };
        let manager = configure.create_filter_chain_manager();
        let chain_resolver = PathMatchingFilterChainResolver::new(manager);

        proxy.filter_chain_resolver = Some(chain_resolver);
        proxy
    }

    /// Returns the manager the proxy builds subjects through.
    pub fn get_security_manager(&self) -> &Arc<dyn WebSecurityManager> {
        &self.security_manager
    }

    /// Builds the subject of a request.
    ///
    /// The context handed to the manager names the manager itself; everything
    /// else — the session the request presents, the remembered identity — is
    /// resolved by the manager.
    ///
    /// # Arguments
    ///
    /// * `req` - The request of the call.
    /// * `resp` - The response the subject writes to.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`](crate::core::session::SessionError) when the
    /// session of the request cannot be resolved.
    pub async fn create_subject(
        &self,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn WebSubject>, crate::core::session::SessionError> {
        self.security_manager
            .create_subject(
                Arc::new(DefaultSubjectContext::from_security_manager(
                    self.security_manager.clone(),
                )),
                req,
                resp,
            )
            .await
    }

    /// Returns the resolver that picks the chain of a request.
    ///
    /// # Returns
    ///
    /// `None` only before the proxy has been configured: a proxy built by either
    /// constructor always has a resolver.
    pub fn get_filter_chain_resolver(&self) -> Option<&PathMatchingFilterChainResolver> {
        self.filter_chain_resolver.as_ref()
    }
    /// Returns the chain that guards a request.
    ///
    /// # Arguments
    ///
    /// * `req` - The request whose path is matched.
    /// * `res` - The response of the call.
    /// * `orig_chain` - The chain to continue with when no pattern matches.
    ///
    /// # Returns
    ///
    /// The chain of the first pattern that matches, with `orig_chain` as the
    /// chain it runs in front of; `None` when no pattern matches, in which case
    /// the caller continues with `orig_chain` itself.
    pub fn get_execution_chain(
        &self,
        req: &dyn HttpRequest,
        res: &dyn HttpResponse,
        orig_chain: &dyn HttpFilterChain,
    ) -> Option<Box<dyn HttpFilterChain>> {
        let resolver = self.get_filter_chain_resolver();
        if resolver.is_none() {
            return None;
        }

        let resolver = match resolver {
            Some(resolver) => resolver,
            None => return None,
        };

        resolver.get_chain(req, res, orig_chain)
    }

    /// Saves the session of the subject, which records when it was last used.
    ///
    /// A subject without a session is left alone; that is not an error.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject of the call.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`](crate::core::session::SessionError) when the
    /// session exists but cannot be saved.
    pub async fn update_session_last_access_time(
        &self,
        subject: &dyn Subject,
    ) -> Result<(), crate::core::session::SessionError> {
        if let Some(session) = subject.get_session() {
            session.touch().await?;
        }
        Ok(())
    }
    /// Runs the chain of the request.
    ///
    /// The chain the path resolves to runs; when no pattern matches, the chain
    /// the proxy was called with runs instead, and the request then reaches the
    /// routes without the filters of the application.
    ///
    /// # Arguments
    ///
    /// * `req` - The request of the call.
    /// * `res` - The response of the call.
    /// * `orig_chain` - The chain that continues after the filters, and that runs
    ///   alone when no pattern matches.
    ///
    /// # Errors
    ///
    /// Returns [`FilterError`] when a filter of the chain refuses the request or
    /// fails.
    pub async fn execute_chain<'a>(
        &'a self,
        req: &mut dyn HttpRequest,
        res: &mut dyn HttpResponse,
        orig_chain: &'a dyn HttpFilterChain,
    ) -> Result<(), FilterError> {
        match self.get_execution_chain(req, res, orig_chain) {
            Some(chain) => chain.do_filter(req, res).await,
            None => orig_chain.do_filter(req, res).await,
        }
    }
}

impl Named for FilterProxy {
    fn name(&self) -> &str {
        "FilterProxy"
    }
}

#[async_trait]
impl HttpFilter for FilterProxy {
    async fn do_filter(
        &self,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
        orig_chain: &dyn HttpFilterChain,
    ) -> Result<(), FilterError> {
        req.ready();

        let mut subject = self.create_subject(req, resp).await.map_err(|error| {
            resp.set_status_code(next_web_core::http::StatusCode::INTERNAL_SERVER_ERROR);
            FilterError::from(Box::new(error) as next_web_core::error::BoxError)
        })?;

        // The subject serves this call: it is given the request and a response of
        // its own, shared by `Arc`, so a filter that works through the subject
        // writes the headers of this response — the session id cookie above all —
        // and they reach the client when the chain is done.
        let call_response = Arc::new(Mutex::new(HttpResponseShare::default()));
        subject.attach_shared_context(req.shared_arc(), call_response.clone());

        self.update_session_last_access_time(subject.as_ref())
            .await
            .map_err(
                |error| FilterError::from(Box::new(error) as next_web_core::error::BoxError),
            )?;

        // The filters of the chain reach the subject of the call through the
        // request: the binding is what makes `roles`, `perms` and `user` check the
        // subject that is actually serving this request.
        let subject: Arc<dyn WebSubject> = Arc::from(subject);
        req.set_attribute(
            crate::core::util::web::WebUtils::SHARED_SUBJECT_KEY,
            next_web_core::any::AnyValue::BoxedValue(Box::new(subject.clone())),
        );
        let bound: Arc<dyn Subject> = subject;
        let chain_result = crate::core::subject::subject_context_holder::with_subject(
            bound,
            self.execute_chain(req, resp, orig_chain),
        )
        .await;
        // Keep the request attribute after the security chain returns. Next
        // Web invokes Axum routes after its filter layer, and `CurrentSubject`
        // reads this binding while the route is being extracted.
        chain_result?;

        if let Ok(share) = call_response.lock() {
            for (name, value) in share.header_map().iter() {
                if let Ok(value) = value.to_str() {
                    resp.append_header(name.as_str(), value);
                }
            }
        }

        // The request is not cleaned up here: the state of a request belongs to
        // the lifecycle that prepared it, and a chain that lets the request
        // through hands it to the routes, which still read that state.
        Ok(())
    }
}

impl Default for FilterProxy {
    fn default() -> Self {
        let mut configure = FilterProxyConfigure::default();

        let filter_chain_definition_map = IndexMap::from_iter([
            ("/login.jsp".into(), "anon".into()),
            ("/**".into(), "authc".into()),
        ]);

        configure.set_filter_chain_definition_map(filter_chain_definition_map);

        let security_manager = DefaultWebSecurityManager::default();
        Self::new(security_manager, configure)
    }
}
