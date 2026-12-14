//! A runnable security application with both Next Web security trees.
//!
//! The application of the `v1` tree and the application of the `v2` tree are
//! separate modules. Exactly one of them is compiled:
//!
//! ```text
//! cargo run -p next-web-examples --bin web_security
//! cargo run -p next-web-examples --bin web_security --no-default-features --features v1
//! ```
//!
//! The `v2` feature is the default. The `v1` tree demonstrates the
//! pre-authenticated, header-driven flow; the `v2` tree demonstrates the
//! Shiro-style realms, filter chains and the request subject.

#[cfg(feature = "v1")]
mod v1 {
    //! The security example: requests that are already authenticated when they arrive.
    //!
    //! The deployment authenticates the user before the request reaches the
    //! application: a reverse proxy, a gateway or the identity provider of a single
    //! sign-on writes the name of the user it authenticated into the `X-User` header.
    //! The filter this example configures reads that header and turns it into an
    //! authentication, so no handler of the example ever asks for a password.
    //!
    //! The handlers carry their rules themselves ([`pre_authorize`]), so the
    //! configuration of the chain only says who the users are and what a refused
    //! request answers. The routes show the `GET`, `POST`, `PUT`, `DELETE`, `PATCH`
    //! and all-method mapping macros.
    //!
    //! Try it with:
    //!
    //! ```text
    //! cargo run -p next-web-examples --bin web_security --no-default-features --features v1
    //! curl http://127.0.0.1:11000/app/auth/hello                          # 200
    //! curl http://127.0.0.1:11000/app/auth/user                          # 403
    //! curl -H "X-User: user" http://127.0.0.1:11000/app/auth/user        # 200
    //! curl -H "X-User: user" http://127.0.0.1:11000/app/auth/orders      # 200
    //! curl -H "X-User: other" http://127.0.0.1:11000/app/auth/orders     # 403
    //! curl -X POST http://127.0.0.1:11000/app/auth/echo -d hello         # hello
    //! curl -X PUT http://127.0.0.1:11000/app/auth/put                    # updated
    //! ```

    use std::sync::Arc;

    use next_web::{
        Application, NextWebApplication,
        extract::Json,
        http::{HeaderMap, StatusCode},
        macros::{
            autoconfigure::configuration,
            bind::{
                any_mapping, delete_mapping, get_mapping, patch_mapping, post_mapping, put_mapping,
                request_mapping, singleton,
            },
            security::{post_authorize, pre_authorize},
        },
    };
    use next_web_security::{
        authentication::provider_manager::ProviderManager,
        config::{
            http::SessionCreationPolicy,
            security_builder::SecurityBuilder,
            web::{HttpSecurityBuilder, builders::HttpSecurity},
        },
        core::userdetails::{User, UserDetailsByNameServiceWrapper, UserDetailsService},
        provisioning::InMemoryUserDetailsManager,
        web::{
            access::access_denied_handler_fn_wrapper,
            authentication::{
                AnonymousAuthenticationFilter,
                preauth::{
                    PreAuthenticatedAuthenticationProvider, PreAuthenticatedAuthenticationToken,
                    request_header_authentication_filter::RequestHeaderAuthenticationFilter,
                },
            },
            context::RequestAttributeSecurityContextRepository,
            security_filter_chain::SecurityFilterChain,
        },
    };

    /// The header the deployment writes the authenticated user into.
    const PRINCIPAL_HEADER: &str = "X-User";

    #[derive(Default)]
    struct SecurityApplication;

    impl Application for SecurityApplication {}

    /// Answers every request, whether it carries an authentication or not.
    #[pre_authorize("permitAll()")]
    #[get_mapping(path = "/auth/hello")]
    async fn hello() -> &'static str {
        "Hello!"
    }

    /// Answers a request that carries the authority of the example.
    #[pre_authorize("has_authority('order:read')")]
    #[get_mapping(path = "/auth/get")]
    async fn authorized() -> &'static str {
        "Authorized"
    }

    /// Answers a request that was authenticated with the `USER` role.
    #[pre_authorize("has_role('USER')")]
    #[get_mapping(path = "/auth/user")]
    async fn user_hello() -> &'static str {
        "Hello, user!"
    }

    /// Answers a request that may read the orders and does not carry the banned
    /// role.
    #[pre_authorize("has_authority('order:read') and !has_role('BANNED')")]
    #[get_mapping(path = "/auth/orders")]
    async fn order_reads() -> &'static str {
        "the orders"
    }

    /// The structured spelling of a rule: an auditor, or a reader of the audit.
    #[pre_authorize(has_role = "AUDITOR", has_authority = "audit:read", mode = "Or")]
    #[get_mapping(path = "/auth/audit")]
    async fn audit() -> &'static str {
        "the audit"
    }

    /// Echoes a body through the `POST` mapping macro.
    #[pre_authorize("permitAll()")]
    #[post_mapping(path = "/auth/echo")]
    async fn echo(body: String) -> String {
        body
    }

    /// Answers a `PUT` request through the `PUT` mapping macro.
    #[pre_authorize("permitAll()")]
    #[put_mapping(path = "/auth/put")]
    async fn put_item() -> &'static str {
        "updated"
    }

    /// Answers a `DELETE` request through the `DELETE` mapping macro.
    #[pre_authorize("permitAll()")]
    #[delete_mapping(path = "/auth/delete")]
    async fn delete_item() -> &'static str {
        "deleted"
    }

    /// Answers a `PATCH` request through the `PATCH` mapping macro.
    #[pre_authorize("permitAll()")]
    #[patch_mapping(path = "/auth/patch")]
    async fn patch_item() -> &'static str {
        "patched"
    }

    /// Answers every HTTP method through the `any` mapping macro.
    #[pre_authorize("permitAll()")]
    #[any_mapping(path = "/auth/any")]
    async fn any_method() -> &'static str {
        "any method"
    }

    /// Selects the method explicitly through `request_mapping`.
    #[pre_authorize("permitAll()")]
    #[request_mapping(method = "POST", path = "/auth/request")]
    async fn request_method() -> &'static str {
        "request mapping"
    }

    /// Answers the name of the user the request was made for.
    ///
    /// The handler is guarded after it ran: it computes the name it answers with, and
    /// the rule of the handler holds only when that name is the name of the
    /// authentication of the request. The rule is a Rust expression over `result` and
    /// `authentication`, so a `String` result is compared with the name directly.
    #[post_authorize("result == authentication.name and authentication.has_role('USER')")]
    #[get_mapping(path = "/auth/me")]
    async fn me(headers: HeaderMap) -> String {
        headers
            .get(PRINCIPAL_HEADER)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string()
    }

    /// The account the handler answers with.
    #[derive(Clone, Debug, serde::Serialize)]
    struct Account {
        /// The owner of the account.
        owner: String,
        /// Whether the account is public.
        public: bool,
    }

    /// Answers an account that belongs to the user the request was made for.
    ///
    /// The handler answers with `Json<Account>`, so the rule of the handler reads the
    /// account the handler serializes: `result.owner` is the field of the account and
    /// not the wrapper that writes it.
    #[post_authorize("result.owner == authentication.name or result.public")]
    #[get_mapping(path = "/auth/account")]
    async fn account(headers: HeaderMap) -> Json<Account> {
        let name = headers
            .get(PRINCIPAL_HEADER)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();

        Json(Account {
            owner: name,
            public: false,
        })
    }

    /// Configures the requests of the example as pre-authenticated requests.
    ///
    /// The users of the example are held in memory, because who they are is not what
    /// this example is about: the point is that the name arrives in a header and the
    /// authorities the rules read come from that user, without a login form, without
    /// a password and without a session.
    struct PreAuthenticatedRequests;

    /// Declares the filter chain of the example.
    ///
    /// The provider receives the HTTP security the framework contributed — the one
    /// that already carries CSRF protection, the headers, the session management,
    /// the security context, the request cache, anonymous authentication and logout —
    /// applies the configuration of the example to it, and builds the chain. A chain
    /// declared this way replaces the default one of the web auto-configuration.
    #[configuration]
    impl PreAuthenticatedRequests {
        #[provider]
        fn security_filter_chain(http_security: &mut HttpSecurity) -> Arc<dyn SecurityFilterChain> {
            PreAuthenticatedRequests::configure(http_security);

            Arc::new(http_security.build())
        }
    }

    impl PreAuthenticatedRequests {
        fn configure(http: &mut HttpSecurity) {
            // The user the header names, and what that user may do.
            let user_details_service: Arc<dyn UserDetailsService> =
                Arc::new(InMemoryUserDetailsManager::with_users(vec![Arc::new(
                    User::with_username("user")
                        .authorities_with_strings(&["ROLE_USER", "order:read"])
                        .build(),
                )]));

            // The provider looks the name of the header up and gives the request the
            // authorities of that user.
            let mut provider = PreAuthenticatedAuthenticationProvider::default();
            provider.set_pre_authenticated_user_details_service(Arc::new(
                UserDetailsByNameServiceWrapper::<PreAuthenticatedAuthenticationToken>::new(
                    user_details_service,
                ),
            ));

            // The filter reads the header of every request. A request without it, or
            // with a name the example does not know, is left without an authentication:
            // the handlers that permit everyone answer it, and the ones that demand an
            // authority refuse it.
            let mut filter = RequestHeaderAuthenticationFilter::default();
            filter.set_principal_request_header(PRINCIPAL_HEADER);
            filter.set_error_if_header_missing(false);
            filter.set_authentication_manager(Arc::new(ProviderManager::new(vec![Arc::new(
                provider,
            )])));
            // The request carries its own context: the example is stateless, so the
            // context is not written into a session that the next request would read.
            filter.set_security_context_repository(Arc::new(
                RequestAttributeSecurityContextRepository::default(),
            ));
            http.add_filter_before::<RequestHeaderAuthenticationFilter, AnonymousAuthenticationFilter>(
            filter,
        );

            // The handlers carry their own rules, so the chain itself lets every
            // request through: a request is refused by the rule of the handler it is
            // made for, not by the chain.
            http.authorize_http_requests(|requests| {
                requests.any_request().permit_all();
            })
            .session_management(|session| {
                session.session_creation_policy(SessionCreationPolicy::Stateless);
            })
            .error_handling(|error_handling| {
                error_handling.access_denied_handler(access_denied_handler_fn_wrapper(
                    |_request, response, _error| {
                        response.insert_header("Content-Type", "application/json;charset=UTF-8");
                        response.set_status_code(StatusCode::FORBIDDEN);
                        response.set_body(
                            r#"{"code": 403, "message": "Insufficient permissions"}"#
                                .as_bytes()
                                .to_vec(),
                        );

                        Ok(())
                    },
                ));
            });
        }
    }

    pub(crate) async fn run() {
        NextWebApplication::<SecurityApplication>::default()
            .run()
            .await
    }

    #[cfg(test)]
    mod tests {
        use std::{any::TypeId, collections::HashMap, sync::Arc};

        use axum::{body::Body, http::Request, response::Response};
        use next_web_core::{
            Named,
            any::AnyClone,
            async_trait,
            http::{
                HttpRequest, HttpResponse,
                filter::{ApplicationFilterChain, FilterError, HttpFilter, HttpFilterChain},
            },
        };
        use next_web_security::{
            config::{
                authentication::builders::authentication_manager_builder::AuthenticationManagerBuilder,
                security_builder::SecurityBuilder, web::builders::HttpSecurity,
            },
            core::context::SecurityContextHolder,
            web::{
                security_filter_chain::SecurityFilterChain,
                util::matcher::PathPatternRequestMatcherBuilder,
            },
        };

        use super::PreAuthenticatedRequests;

        /// The terminal of the chains of the tests: it records who the request was
        /// made for, which is what the filter of the example established.
        #[derive(Clone)]
        struct RecordTheUser;

        #[async_trait]
        impl HttpFilter for RecordTheUser {
            async fn do_filter(
                &self,
                _request: &mut dyn HttpRequest,
                response: &mut dyn HttpResponse,
                _filter_chain: &dyn HttpFilterChain,
            ) -> Result<(), FilterError> {
                let recorded = SecurityContextHolder::get_context()
                    .get_authentication()
                    .map(|authentication| {
                        let authorities = authentication
                            .authorities()
                            .iter()
                            .map(|authority| authority.authority().unwrap_or_default().to_string())
                            .collect::<Vec<_>>()
                            .join(",");
                        format!("{} [{authorities}]", authentication.name())
                    })
                    .unwrap_or_else(|| "no authentication".to_string());
                response.set_body(recorded.into_bytes());

                Ok(())
            }
        }

        impl Named for RecordTheUser {
            fn name(&self) -> &str {
                "RecordTheUser"
            }
        }

        /// Returns the filters of the example, in the order they run.
        ///
        /// The chain holds the filters the framework applies to every application 閳?
        /// the CSRF, the headers, the context and the anonymous fallback 閳?and the
        /// ones the example configures.
        fn filters() -> Arc<[Arc<dyn HttpFilter>]> {
            let mut shared_objects: HashMap<TypeId, Box<dyn AnyClone>> = HashMap::new();
            shared_objects.insert(
                TypeId::of::<PathPatternRequestMatcherBuilder>(),
                Box::new(PathPatternRequestMatcherBuilder::default()),
            );
            let mut http =
                HttpSecurity::new(AuthenticationManagerBuilder::default(), shared_objects);
            http.csrf(|_| {})
                .error_handling(|_| {})
                .headers(|_| {})
                .security_context(|_| {})
                .anonymous(|_| {});
            PreAuthenticatedRequests::configure(&mut http);

            let mut filters = http.build().get_filters().to_vec();
            filters.push(Arc::new(RecordTheUser) as Arc<dyn HttpFilter>);

            Arc::from(filters)
        }

        /// Returns the names of the filters of the example, in the order they run.
        fn filter_names() -> Vec<String> {
            filters()
                .iter()
                .map(|filter| filter.name().to_owned())
                .collect()
        }

        /// Runs one request through the filters of the example.
        async fn run(request: Request<Body>) -> Response {
            let chain = ApplicationFilterChain::new(filters());
            let mut request = request;
            request.ready();
            let mut response = Response::new(Body::empty());
            chain
                .do_filter(&mut request, &mut response)
                .await
                .expect("the filter chain handles the request");

            response
        }

        /// Returns the body of a response.
        async fn body_of(response: Response) -> String {
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("the body is collected");

            String::from_utf8_lossy(&body).to_string()
        }

        /// Returns a request for a path, made for the user named by the header.
        fn request(path: &str, user: Option<&str>) -> Request<Body> {
            let mut request = Request::builder().uri(path);
            if let Some(user) = user {
                request = request.header(super::PRINCIPAL_HEADER, user);
            }

            request.body(Body::empty()).expect("the request is built")
        }

        #[tokio::test]
        async fn the_user_of_the_header_is_authenticated_with_its_authorities() {
            let response = run(request("/auth/orders", Some("user"))).await;
            let recorded = body_of(response).await;

            assert_eq!(
                recorded, "user [ROLE_USER,order:read]",
                "the name of the header is the user, and the authorities of that user are the ones \
             the rules read"
            );
        }

        #[tokio::test]
        async fn a_request_without_the_header_is_left_without_an_authentication() {
            let response = run(request("/auth/hello", None)).await;
            let recorded = body_of(response).await;

            assert!(
                recorded.contains("ROLE_ANONYMOUS"),
                "a request the deployment did not authenticate is anonymous, not a user of the \
             example: {recorded}"
            );
            assert!(
                !recorded.contains("user"),
                "the request is not the user of the example: {recorded}"
            );
        }

        #[tokio::test]
        async fn a_user_the_example_does_not_know_is_left_without_an_authentication() {
            let response = run(request("/auth/orders", Some("other"))).await;
            let recorded = body_of(response).await;

            assert!(
                recorded.contains("ROLE_ANONYMOUS"),
                "a name the users of the example do not hold is not an authentication: {recorded}"
            );
            assert!(
                !recorded.contains("other"),
                "the name of the header is not taken as a user of the example: {recorded}"
            );
        }

        #[test]
        fn the_example_authenticates_a_request_before_the_anonymous_fallback() {
            let names = filter_names();

            let pre_authenticated = names
                .iter()
                .position(|name| name == "RequestHeaderAuthenticationFilter")
                .unwrap_or_else(|| {
                    panic!("the filter of the header is part of the chain: {names:?}")
                });
            let anonymous = names
                .iter()
                .position(|name| name == "AnonymousAuthenticationFilter")
                .expect("the anonymous fallback is part of the chain");
            assert!(
                pre_authenticated < anonymous,
                "the header is read before the anonymous fallback runs: {names:?}"
            );
        }

        #[test]
        fn the_example_holds_no_password_authentication() {
            let names = filter_names();

            assert!(
                !names
                    .iter()
                    .any(|name| name == "UsernamePasswordAuthenticationFilter"
                        || name == "BasicAuthenticationFilter"),
                "a pre-authenticated example asks for no password: {names:?}"
            );
        }

        /// Returns the guard of a request signed in as the user of the example.
        ///
        /// The guard is the first argument of a handler that is guarded after it ran.
        /// # Arguments
        ///
        /// * `name` - The name the request is authenticated as.
        fn guard(name: &str) -> next_web::security::PostAuthorizeContext {
            next_web::security::PostAuthorizeContext::for_authentication(
                ["ROLE_USER", "order:read"],
                name,
            )
        }

        #[test]
        fn the_rule_of_a_handler_guarded_after_it_ran_holds_only_for_the_name_of_the_request() {
            // The rule of the route is a Rust expression, so this is what
            // `#[post_authorize("result == authentication.name ...")]` compares.
            let guard = guard("user");
            let authentication = guard.authentication();
            let mine = String::from("user");
            let other = String::from("alex");

            assert!(
                mine == authentication.name,
                "the name of the request is the result"
            );
            assert!(
                !(other == authentication.name),
                "another name is not the name of the request"
            );
            assert!(
                authentication.has_role("USER"),
                "the user of the example carries the role"
            );
        }
    }
}

#[cfg(feature = "v2")]
mod v2 {
    //! A runnable v2 security application using Next Web's context and Axum routes.
    //!
    //! Run it with `cargo run -p next-web-examples --bin web_security`. The demo
    //! account passwords are deliberately local-only examples. Replace the in-memory
    //! realm with an application-owned Realm that reads accounts from its identity
    //! store before deploying.
    //!
    //! The `/login.jsp` POST is handled by Shiro's form filter. The security
    //! configuration is declared through `#[singleton]` and
    //! `#[singleton(eager_create)]` providers, and the auto-configuration installs
    //! the filter proxy in the application context; Axum handlers receive the
    //! request subject through `CurrentSubject`.
    //!
    //! The handlers also show the Shiro authorization macros:
    //! `#[requires_guest]`, `#[requires_user]`, `#[requires_authentication]`,
    //! `#[requires_roles]` (including `logical = "or"`) and
    //! `#[requires_permissions]`.

    use std::collections::HashMap;
    use std::sync::Arc;

    use axum::{
        Router,
        http::StatusCode,
        response::{IntoResponse, Response},
        routing::get,
    };
    use next_web::core::any::AnyValue;
    use next_web::macros::bind::singleton;
    use next_web::{Application, ConfigurableApplicationContext, NextWebApplication};
    use next_web_security::{
        core::{
            authc::credential::BcryptCredentialsMatcher,
            authz::authorization_error::AuthorizationError,
            realm::{
                Realm,
                simple_account_realm::{SimpleAccount, SimpleAccountRealm},
            },
        },
        requires_authentication, requires_guest, requires_permissions, requires_roles,
        requires_user,
        web::{
            config::default_filter_chain_definition::DefaultFilterChainDefinition,
            extract::CurrentSubject,
        },
    };

    #[derive(Debug)]
    struct ApiError(AuthorizationError);

    impl From<AuthorizationError> for ApiError {
        fn from(error: AuthorizationError) -> Self {
            Self(error)
        }
    }

    impl IntoResponse for ApiError {
        fn into_response(self) -> Response {
            let status = match &self.0 {
                AuthorizationError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
                AuthorizationError::Forbidden(_) => StatusCode::FORBIDDEN,
                AuthorizationError::Configuration(_) => StatusCode::INTERNAL_SERVER_ERROR,
                AuthorizationError::Session(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            (status, self.0.to_string()).into_response()
        }
    }

    #[requires_roles("admin")]
    async fn admin_route(
        CurrentSubject(subject): CurrentSubject,
    ) -> Result<&'static str, ApiError> {
        Ok("admin route: allowed")
    }

    #[requires_permissions("invoice:read")]
    async fn invoice_route(
        CurrentSubject(subject): CurrentSubject,
    ) -> Result<&'static str, ApiError> {
        Ok("invoice route: allowed")
    }

    /// Either role is enough: the `logical = "or"` spelling of `requires_roles`.
    #[requires_roles("admin", "billing", logical = "or")]
    async fn billing_route(
        CurrentSubject(subject): CurrentSubject,
    ) -> Result<&'static str, ApiError> {
        Ok("billing route: allowed")
    }

    /// A remembered identity is enough; the credentials do not have to be fresh.
    #[requires_user]
    async fn remembered_route(
        CurrentSubject(subject): CurrentSubject,
    ) -> Result<&'static str, ApiError> {
        Ok("remembered route: allowed")
    }

    /// A remembered identity is not enough: the credentials must be fresh.
    #[requires_authentication]
    async fn authenticated_route(
        CurrentSubject(subject): CurrentSubject,
    ) -> Result<&'static str, ApiError> {
        Ok("authenticated route: allowed")
    }

    /// The login page is only for anonymous callers.
    #[requires_guest]
    async fn login_route(
        CurrentSubject(subject): CurrentSubject,
    ) -> Result<&'static str, ApiError> {
        Ok("login route: allowed")
    }

    /// Declares the account realm of the application.
    #[singleton]
    fn account_realm() -> Arc<dyn Realm> {
        let mut realm = SimpleAccountRealm::with_name("exampleRealm");
        realm.set_credentials_matcher(Arc::new(BcryptCredentialsMatcher));
        realm.add_account(
            SimpleAccount::new("root")
                .with_password(
                    bcrypt::hash("admin-demo-password", 12)
                        .expect("the example password can be hashed"),
                )
                .with_role("admin")
                .with_permission("invoice:read"),
        );
        realm.add_account(
            SimpleAccount::new("reader")
                .with_password(
                    bcrypt::hash("reader-demo-password", 12)
                        .expect("the example password can be hashed"),
                )
                .with_role("user")
                .with_permission("invoice:read"),
        );

        Arc::new(realm)
    }

    /// Declares the filter chains of the application.
    #[singleton(eager_create)]
    fn default_filter_chain_definition() -> DefaultFilterChainDefinition {
        DefaultFilterChainDefinition::default()
            .add_path_definition("/login.jsp", "authc")
            .add_path_definition("/logout", "logout")
            .add_path_definition("/**", "anon")
    }

    #[derive(Default)]
    struct SecurityApplication;

    impl Application for SecurityApplication {
        fn router(&self, _context: &mut dyn ConfigurableApplicationContext) -> Router {
            Router::new()
                .route("/", get(|| async { "public route" }))
                .route("/home", get(|| async { "signed in" }))
                .route(
                    "/login.jsp",
                    get(|| async { "POST username and password to sign in" }),
                )
                .route("/logout", get(|| async { "signed out" }))
                .route("/admin", get(admin_route))
                .route("/invoices", get(invoice_route))
                .route("/billing", get(billing_route))
                .route("/secure/remembered", get(remembered_route))
                .route("/secure/account", get(authenticated_route))
                .route("/login", get(login_route))
        }
    }

    pub(crate) async fn run() {
        let mut application = NextWebApplication::<SecurityApplication>::default();
        application.set_default_properties(HashMap::from([
            (
                "next.security.login_url".to_string(),
                AnyValue::from("/login.jsp"),
            ),
            (
                "next.security.success_url".to_string(),
                AnyValue::from("/home"),
            ),
        ]));

        application.run().await;
    }
}

#[cfg(all(feature = "v1", not(feature = "v2")))]
#[tokio::main]
async fn main() {
    v1::run().await;
}

#[cfg(all(feature = "v2", not(feature = "v1")))]
#[tokio::main]
async fn main() {
    v2::run().await;
}

#[cfg(not(any(feature = "v1", feature = "v2")))]
#[tokio::main]
async fn main() {
    eprintln!(
        "enable one of the security trees: \
         cargo run -p next-web-examples --bin web_security --features v1"
    );
}

#[cfg(all(feature = "v1", feature = "v2"))]
compile_error!("enable only one of the `v1` or `v2` features of next-web-examples");
