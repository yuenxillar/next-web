//! A runnable v2 security application using Next Web's context and Axum routes.
//!
//! Run it with `cargo run -p next-web-examples --bin v2_security`. The demo
//! account passwords are deliberately local-only examples. Replace the in-memory
//! realm with an application-owned Realm that reads accounts from its identity
//! store before deploying.
//!
//! The `/login.jsp` POST is handled by Shiro's form filter. The security
//! configuration is declared as a singleton, and `V2WebSecurityAutoConfiguration`
//! installs its filter proxy in the application context during the
//! auto-configuration phase; Axum handlers receive its request subject through
//! `CurrentSubject`.

use std::sync::Arc;

use axum::{
    Router,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use next_web::macros::bind::singleton;
use next_web::{Application, ConfigurableApplicationContext, NextWebApplication};
use next_web_core::util::indexmap::IndexMap;
use next_web_security::{
    core::{
        authc::credential::BcryptCredentialsMatcher,
        authz::authorization_error::AuthorizationError,
        realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
    },
    requires_permissions, requires_roles,
    web::{
        autoconfigure::V2WebSecurityAutoConfiguration,
        extract::CurrentSubject,
        filter_proxy_configure::FilterProxyConfigure,
        mgt::{
            default_web_security_manager::DefaultWebSecurityManager,
            web_security_manager::WebSecurityManager,
        },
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
            AuthorizationError::Session(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, self.0.to_string()).into_response()
    }
}

#[requires_roles("admin")]
async fn admin_route(CurrentSubject(subject): CurrentSubject) -> Result<&'static str, ApiError> {
    Ok("admin route: allowed")
}

#[requires_permissions("invoice:read")]
async fn invoice_route(CurrentSubject(subject): CurrentSubject) -> Result<&'static str, ApiError> {
    Ok("invoice route: allowed")
}

/// Declares the v2 security configuration of the application.
///
/// The provider is discovered with the other singletons of the application; the
/// auto-configuration of the tree installs its filter proxy into the context, so
/// the application does not call `register` itself.
#[singleton]
fn security_configuration() -> V2WebSecurityAutoConfiguration {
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

    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::from(realm));
    let mut chains = IndexMap::new();
    chains.insert("/login.jsp".to_string(), "authc".to_string());
    chains.insert("/logout".to_string(), "logout".to_string());
    chains.insert("/**".to_string(), "anon".to_string());

    let mut filters = FilterProxyConfigure::default();
    filters.set_login_url("/login.jsp");
    filters.set_success_url("/home");
    filters.set_filter_chain_definition_map(chains);

    V2WebSecurityAutoConfiguration::with_shared_manager(manager, filters)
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
    }
}

#[tokio::main]
async fn main() {
    NextWebApplication::<SecurityApplication>::default()
        .run()
        .await;
}
