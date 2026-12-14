# The `v2` tree — Apache Shiro style

`src/v2` is a Rust translation of [Apache Shiro](https://shiro.apache.org/). It keeps Shiro's
layering: a `SecurityManager` behind the `Subject` the application talks to, realms that look the
accounts up, and realms again that answer the role and permission questions.

The tree is split the way Shiro is split:

| Layer | Module root | What it holds | Feature |
| --- | --- | --- | --- |
| core | `src/v2/core` | subjects, realms, authentication, authorization, sessions, caches, password hashing | `v2` |
| web | `src/v2/web` | the filter chain, the session cookie, the HTTP authentication and authorization filters | `v2-web` |

The core tree compiles without the web module: every reference to `crate::web` in `src/v2/core` sits
behind `feature = "web"`. That is what makes the tree usable by a program that is not an HTTP
application at all — a CLI, a job, a desktop application — the way `shiro-core` is.

```toml
# Core only: no filter chain, no cookies, no `web` module.
next-web-security = { version = "0.2", default-features = false, features = ["v2"] }

# Core plus the web integration. The `v1` tree is what a default build compiles,
# so this tree is asked for explicitly.
next-web-security = { version = "0.2", default-features = false, features = ["v2-web"] }
```

| Feature | Modules it compiles | Extra crates |
| --- | --- | --- |
| `v2` | `src/v2/core` | `dashmap` (the caches of a realm) |
| `v2-web` | `src/v2/core` and `src/v2/web` | `dashmap` |
| `v2-redis` | `src/v2/core`, with the Redis session DAO | `dashmap`, `redis` |
| `v1` | `src/v1`, the Spring Security style tree | — |

The web builds also turn on the `http-filter-config` feature of `next-web-core`: the hooks a filter
accepts while a chain is built — its name, the login/success/unauthorized URLs of the application,
and the path and requirement of the chain. A build that only runs filters, such as `next-web`
itself, leaves them out; an application filter implements only `do_filter`.

`v1` and `v2` are mutually exclusive: each is re-exported at the crate root, so a build enables
exactly one of them. The web integration of `v2` is opt-in on top of the core tree, and `web` is the
marker the two trees share for it.

## Production sessions

The default session DAO keeps sessions in one process. For a multi-replica web
deployment, enable `v2-redis` and install a shared DAO on the web session manager.
Sessions expire on their own: the manager builds its validation scheduler the
first time it creates or reads a session, over whatever DAO it holds, so a Redis
DAO is swept across replicas without any wiring. Each replica sweeps the same
store, which is idempotent; a deployment that prefers one sweeper turns the
others off with `set_session_validation_scheduler_enabled(false)`. Use a Redis
endpoint with authentication and TLS in production, restrict it to the
application network, enable persistence, and give each application an isolated
non-empty key prefix. The library does not read deployment secrets from the
environment; load them from the application's secret provider at startup.

Remember-me uses AES-256-GCM. Configure one stable 32-byte key for every
replica, and mark both cookies `Secure` when serving HTTPS:

```rust,ignore
let mut security = DefaultWebSecurityManager::from(realm);
security.set_remember_me_key_and_cookie_secure(remember_me_key, true);
security.set_session_cookie_secure(true);

let mut sessions = DefaultWebSessionManager::default();
sessions.set_session_dao(RedisSessionDAO::new(redis_url, "my-app:sessions")?);
security.set_session_manager(sessions);
```

The default remember-me key is generated per process. It is suitable for local
development, while a configured secret 32-byte key is required for cookies that
must survive restarts or move between replicas. A manager that was built without
one says so once, the first time it seals an identity, and
`DefaultRememberMeManager::is_encryption_key_process_local` answers the same
question at startup.

Both cookies are written `HttpOnly` and `SameSite=Lax`: a browser sends them for a
same-site request only, which is what keeps another site from posting a form with
the session of a logged-in client. `set_same_site(SameSite::None)` is for a front
end served from another site, and it forces `Secure` — a browser rejects the
combination otherwise.

A session is named by the `JSESSIONID` cookie. A path segment or query parameter
that names a session (`/app;JSESSIONID=...`, `?JSESSIONID=...`) is ignored unless
`DefaultWebSessionManager::set_session_id_url_rewriting_enabled(true)` is set:
an identifier in a URL leaks through logs, bookmarks and referrer headers, and a
link can fix the session a victim adopts. Keep it off for a browser application.

A successful login does not keep the identifier of the session the client brought:
the manager opens a new session, moves the attributes of the old one into it, and
stops the old session, so an identifier an attacker fixed before the login is no
longer authenticated. A chain that forbids session creation keeps its rule and no
new session is opened for it.

## Behind a reverse proxy

A proxy that terminates TLS hands the application a plain HTTP request, so the
`ssl` filter, the `port` filter and the session cookie cannot tell HTTPS from
HTTP: a `ssl[443]` chain redirects to itself, and the session cookie is written
without `Secure`. Name the proxies whose forwarded headers may be believed, and
hand the same policy to every object that reads them:

```rust,ignore
let mut forwarded = ForwardedHeaders::none();
for cidr in ["10.0.0.0/8", "192.168.0.0/16"] {
    forwarded = forwarded.with_trusted_cidr(cidr)?;
}

// The `ssl` filter reads the policy itself; `SslFilter` derefs to `PortFilter`,
// so a `port[...]` token of the same chain is covered as well.
let mut ssl = SslFilter::default();
ssl.set_forwarded_headers(forwarded.clone());

let mut configure = FilterProxyConfigure::default();
configure.add_filter("ssl", ssl);

// The session cookie is marked `Secure` from the same policy.
let mut sessions = DefaultWebSessionManager::default();
sessions.set_forwarded_headers(forwarded.clone());
```

A chain that names `port[...]` without `ssl` takes a `PortFilter` of its own, with the same
`set_forwarded_headers` call; the policy is cheap to clone and every object that reads the headers
has to be handed it.

The policy reads `X-Forwarded-Proto`, `X-Forwarded-Port` and `X-Forwarded-Host`,
and only from a request whose peer address it names; every other request is
judged by its own scheme, port and `Host` header. A deployment whose process is
reachable only through the proxy may use `ForwardedHeaders::trust_every_peer()`,
which trusts a request without a recorded peer address no more than the closed
policy does. The first token of a forwarded header is the one the proxy of the
client wrote, which is what keeps a client from prepending a value of its own.

The `RedisSessionDAO` persists built-in scalar attributes and portable principal
collections; custom object attributes must be encoded by a custom DAO and are
rejected instead of silently dropped.

The Redis runtime test is ignored by the ordinary test suite because it writes
to an external service. Point `NEXT_WEB_REDIS_URL` at a disposable Redis
instance, then run
`cargo test -p next-web-security --no-default-features --features v2-redis redis_sessions_survive_another_dao_and_reject_stale_writes -- --ignored`
to exercise persistence across independent DAO clients, portable run-as state,
stale-write rejection, active-session listing, and deletion. To exercise the web
manager restoring that session through a second manager instance, also run
`cargo test -p next-web-security --features v2-redis --test v2_redis another_web_security_manager_restores_the_same_run_as_session -- --ignored`.

## Without the web integration

An application that has no HTTP layer builds the manager, builds the subject of the call, logs the
subject in with a token, and asks the subject what it may do. The subject of this build is the plain
`DelegatingSubject`; it is built from a `DefaultSubjectContext` that names the manager it works
through.

```rust
use std::sync::Arc;

use next_web_security::core::{
    authc::username_password_token::UsernamePasswordToken,
    mgt::{default_security_manager::DefaultSecurityManager, security_manager::SecurityManager},
    realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
    subject::{support::default_subject_context::DefaultSubjectContext, Subject},
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // The accounts, in code. `IniRealm` reads the same model from a document.
    let mut realm = SimpleAccountRealm::with_name("iniRealm");
    realm.add_account(
        SimpleAccount::new("root")
            .with_password("secret")
            .with_role("admin")
            .with_permission("printer:print"),
    );

    let manager: Arc<dyn SecurityManager> = Arc::new(DefaultSecurityManager::from(realm));

    // The context names the manager the subject works through.
    let mut context = DefaultSubjectContext::default();
    context.set_security_manager(manager.clone());
    let mut subject = manager.create_subject(Arc::new(context)).await;

    subject
        .login(&UsernamePasswordToken::new(
            "root".to_string(),
            "secret".to_string(),
            false,
            None,
        ))
        .await?;

    assert!(subject.is_authenticated().await);
    assert_eq!(
        subject.get_principal().await.map(ToString::to_string),
        Some("root".to_string())
    );

    // The realm of the account answers the authorization questions.
    assert!(subject.has_role("admin").await);
    assert!(subject.has_all_roles(&["admin"]).await);
    assert!(subject.is_permitted("printer:print").await);
    assert!(!subject.is_permitted("user:delete").await);
    assert!(subject.check_roles(&["admin", "auditor"]).await.is_err());

    // Logging out clears the identity and stops the session of the subject.
    subject.logout().await?;
    assert!(!subject.is_authenticated().await);

    Ok(())
}
```

The core tree answers the questions an application has about an identity:

* `Subject::login` / `Subject::logout` with the token of the authentication scheme;
* `has_role`, `has_all_roles`, `has_any_roles`, `is_permitted`, `is_permitted_all`,
  `is_permitted_any`, and the `check_*` variants that return `AuthorizationError` instead of
  `false`;
* `get_session` / `get_session_or_create` — the session of a login is opened by the manager, and the
  state of the subject is written into it;
* realms: `SimpleAccountRealm` in code, `IniRealm` from the Shiro ini document, and any type that
  implements `Realm` for a directory, a database or a remote service;
* credentials: `SimpleCredentialsMatcher`, `HashedCredentialsMatcher`, the SHA matchers,
  `PasswordMatcher` for the `$shiro1$` format, and `AllowAllCredentialsMatcher`.

## Shiro authorization attributes

The `v2` feature enables the Shiro-specific authorization attributes. They apply
to async functions that receive a v2 `Subject` argument named `subject`, and
check the function's requirement before entering its body:

```rust,ignore
use next_web_security::core::subject::Subject;
use next_web_security::shiro::{
    requires_authentication, requires_guest, requires_permissions, requires_roles, requires_user,
};

#[requires_roles("admin", "billing:approver")]
async fn approve(subject: &dyn Subject) -> Result<(), AuthorizationError> {
    Ok(())
}

// Either role is enough, the way Shiro's `logical = Logical.OR` reads.
#[requires_roles("admin", "billing:approver", logical = "or")]
async fn review(subject: &dyn Subject) -> Result<(), AuthorizationError> {
    Ok(())
}

#[requires_permissions("invoice:read")]
async fn read_invoice(subject: &dyn Subject) -> Result<(), AuthorizationError> {
    Ok(())
}

#[requires_authentication]
async fn change_password(subject: &dyn Subject) -> Result<(), AuthorizationError> {
    Ok(())
}

#[requires_user]
async fn account_summary(subject: &dyn Subject) -> Result<(), AuthorizationError> {
    Ok(())
}

#[requires_guest]
async fn login_page(subject: &dyn Subject) -> Result<(), AuthorizationError> {
    Ok(())
}
```

| Attribute | The state it requires | Shiro annotation |
| --- | --- | --- |
| `requires_roles` | every listed role, or one of them with `logical = "or"` | `@RequiresRoles` |
| `requires_permissions` | every listed permission, or one of them with `logical = "or"` | `@RequiresPermissions` |
| `requires_authentication` | the credentials were checked in this session | `@RequiresAuthentication` |
| `requires_user` | an identity, authenticated or remembered | `@RequiresUser` |
| `requires_guest` | no identity at all | `@RequiresGuest` |

`logical` is `"and"` unless it is given, as in Shiro, and may also be written
`logical = AND` or `logical = OR`. The guard uses `Subject::check_roles` /
`Subject::check_any_roles` or `Subject::check_permissions` /
`Subject::check_any_permissions`, so the function must return a `Result` that
accepts `AuthorizationError` with `?`. The macros are enabled by `v2` and are
separate from the Spring-style `pre_authorize` and `post_authorize` macros.

Axum route functions receive the subject established by the Next Web filter
chain through `CurrentSubject`. Declare `V2WebSecurityAutoConfiguration` as a
singleton of the application and the auto-configuration installs its v2 filter
proxy and manager in the context; a `register(context)` call from the router is
also supported for wiring that depends on the router itself. The Shiro route
attributes check the extracted subject before the function body:

```rust,ignore
use next_web_security::{
    shiro::requires_roles,
    web::extract::CurrentSubject,
};

#[requires_roles("admin")]
async fn admin_route(
    CurrentSubject(subject): CurrentSubject,
) -> Result<&'static str, ApiError> {
    Ok("admin route")
}
```

The runnable `web_security` example demonstrates application-context registration,
form login, the `CurrentSubject` extractor, and the Shiro role, permission,
guest, user and authentication guards. Run its v2 module with
`cargo run -p next-web-examples --bin web_security`; the `v1` module is selected
with `--no-default-features --features v1`.
It uses an in-memory realm only to keep the example self-contained. A production
application should implement `Realm` over its identity store and configure a
credential matcher that fits the stored password format. For BCrypt, hash each
password at account creation and store the encoded result; never store plaintext
passwords. Choose the work factor based on the deployment hardware and latency
budget.

For applications whose accounts live in a database, implement `Realm` over the
queries of that store. The crate ships the in-memory `SimpleAccountRealm` for
examples and tests, not a SQL-backed realm; a `Realm` checks the credentials with
the matcher it is given and answers roles and wildcard permissions the way
`SimpleAccountRealm` does. Grant data is cached in each realm instance because
the authorization interface is synchronous; refresh or invalidate every
replica's cache after changing grants. Applications with a different identity
schema can implement `Realm` and `Authorizer` against their own tables.

## With the web integration

The web build adds the filter chain of Shiro on top of the same manager. The application declares
the chains by the paths they serve, and the resolver picks the chain of the request:

```text
/login.jsp  = authc              the form login page
/admin/**   = roles[admin]       the administrative area
/**         = anon               everything else is public
```

A filter is created once per name and shared by every chain that names it, the way Shiro registers
a filter as a singleton: the chains hold `Arc`s to the same value, and a filter that decides per
path (`authc`, `roles`, `port`) records every path and requirement of the chains it serves. A
request never copies a filter, and one chain cannot silently reconfigure a filter another chain
runs.

```rust
use std::sync::Arc;

use axum::{
    body::Body,
    http::{Request, Response, StatusCode},
};
use next_web_core::{
    async_trait,
    http::{
        filter::{FilterError, HttpFilter, HttpFilterChain},
        HttpRequest, HttpResponse, RequestBody, RequestLifecycle,
    },
    util::indexmap::IndexMap,
};
use next_web_security::{
    core::realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
    web::{
        filter_proxy::FilterProxy,
        filter_proxy_configure::FilterProxyConfigure,
        mgt::default_web_security_manager::DefaultWebSecurityManager,
    },
};

/// The end of every chain: the routes of the application.
#[derive(Clone)]
struct Routes;

#[async_trait]
impl HttpFilterChain for Routes {
    async fn do_filter(
        &self,
        _request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) -> Result<(), FilterError> {
        response.set_body(b"reached the application".to_vec());
        Ok(())
    }
}

fn proxy() -> FilterProxy {
    let mut realm = SimpleAccountRealm::with_name("iniRealm");
    realm.add_account(
        SimpleAccount::new("root")
            .with_password("secret")
            .with_role("admin"),
    );

    let mut chains = IndexMap::new();
    chains.insert("/login.jsp".to_string(), "authc".to_string());
    chains.insert("/admin/**".to_string(), "roles[admin]".to_string());
    chains.insert("/**".to_string(), "anon".to_string());

    let mut configure = FilterProxyConfigure::default();
    // The properties an application sets once, instead of on every filter of
    // every chain.
    configure.set_login_url("/login.jsp");
    configure.set_success_url("/");
    configure.set_unauthorized_url("/forbidden");
    configure.set_filter_chain_definition_map(chains);

    FilterProxy::new(DefaultWebSecurityManager::from(realm), configure)
}

/// Runs one request through the proxy, the way the web layer of Next Web does.
async fn call(
    proxy: &FilterProxy,
    method: &str,
    uri: &str,
    form: Option<&str>,
    session: Option<&str>,
) -> Response<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(session) = session {
        builder = builder.header("cookie", session);
    }

    let request = builder.body(Body::empty()).expect("the request is built");
    let (parts, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, 1024 * 1024)
        .await
        .expect("the body is read");
    let mut request = Request::from_parts(parts, Body::from(bytes));
    request.extensions_mut().insert(RequestBody::new(
        form.unwrap_or_default().as_bytes().to_vec(),
    ));

    let lifecycle = RequestLifecycle::begin(&mut request);
    let mut response = Response::default();
    proxy
        .do_filter(&mut request, &mut response, &Routes)
        .await
        .expect("the chain runs");
    lifecycle.end(&mut request, &mut response);

    response
}

#[tokio::main]
async fn main() {
    let proxy = proxy();

    // An anonymous visitor is not allowed into the administrative area: the
    // roles filter refuses the request and the application is not reached.
    let refused = call(&proxy, "GET", "/admin/reports", None, None).await;
    assert_eq!(refused.status(), StatusCode::FOUND);
    assert_eq!(refused.headers()["location"], "/forbidden");

    // The form login: the chain of `/login.jsp` builds the token from the body,
    // authenticates it, opens the session and returns the `Set-Cookie` of it.
    let login = call(
        &proxy,
        "POST",
        "/login.jsp",
        Some("username=root&password=secret"),
        None,
    )
    .await;
    assert_eq!(login.status(), StatusCode::FOUND);
    assert_eq!(login.headers()["location"], "/");
    let cookie = login
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("JSESSIONID="))
        .expect("the login writes the session cookie")
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // The next request presents the session; the roles filter finds the account
    // of the login and lets it through.
    let allowed = call(&proxy, "GET", "/admin/reports", None, Some(&cookie)).await;
    assert_eq!(allowed.status(), StatusCode::OK);
}
```

A web application of Next Web registers the proxy as an `Arc<dyn HttpFilter>` in its application
context. The filter layer of `next-web` resolves the filters of the context and runs them in front
of the routes; `FilterProxy` reads the path of every request, resolves its chain, and runs the
filters of that chain, so the routes only see the requests a chain let through.

`V2WebSecurityAutoConfiguration` performs this registration for the v2 web
integration. The preferred form declares it as a provider of the application:

```rust,ignore
#[singleton]
fn security_configuration() -> V2WebSecurityAutoConfiguration {
    // realm, manager, chains
}
```

The auto-configuration of the tree resolves the provider after the configuration
classes of the application ran, installs the proxy and the manager, and leaves
the security filters alone when the application installed its own. Calling
`register(context)` from the application's `router` method remains supported for
wiring that has to read the router; the same registration stores the shared web
security manager in the context. The runnable example uses the provider form.

An application that depends on the tree must configure at least one Realm. When
the auto-configuration creates the security manager and no realm is registered,
startup fails with a missing-realm error, just as Shiro's
`@ConditionalOnMissingBean(Realm.class)` sentinel fails when no Realm bean is
configured. A custom `WebSecurityManager` does not replace the Realm
requirement: register the Realm as an `Arc<dyn Realm>` or a
`SimpleAccountRealm`. A `shiro.ini` resource can provide the Realm as well.

The default chain is `/** = csrf, authc`. Every session-backed request that
changes state therefore has to carry the CSRF token. For an API-only deployment
that has no browser session, set `next.security.csrf.enabled=false` to fall back
to `/** = authc`; leaving the default on is the safer choice.

The filters of the chain are the Shiro ones, named the way Shiro names them:

| Name | Filter | What it does |
| --- | --- | --- |
| `anon` | `AnonymousFilter` | lets every request through |
| `authc` | `FormAuthenticationFilter` | the form login: reads `username` / `password`, redirects to the login URL |
| `authcBasic` | `BasicHttpAuthenticationFilter` | `Authorization: Basic ...`, answers `401` with a challenge |
| `authcBearer` | `BearerHttpAuthenticationFilter` | `Authorization: Bearer ...`, answers `401` with a challenge |
| `roles[...]` | `RolesAuthorizationFilter` | the subject must hold every role in the brackets |
| `perms[...]` | `PermissionsAuthorizationFilter` | the subject must hold every permission in the brackets |
| `rest[...]` | `HttpMethodPermissionFilter` | `perms` with the HTTP method appended as the action |
| `user` | `UserFilter` | the subject must be known (logged in or remembered) |
| `logout` | `LogoutFilter` | logs the subject out |
| `noSessionCreation` | `NoSessionCreationFilter` | the chain may not open a session |
| `noAccess` | `NoAccessFilter` | refuses every request with `403` |
| `invalidRequest` | `InvalidRequestFilter` | rejects malformed and traversal-style request paths |
| `headers` | `SecurityHeadersFilter` | writes `nosniff`, the frame policy, the referrer policy and HSTS |
| `csrf` | `CsrfFilter` | a request that changes state must carry the token of the session |
| `ssl`, `port`, `ip` | `SslFilter`, `PortFilter`, `IpFilter` | the request must arrive over HTTPS, on a port, from an address |

`headers` is part of the global filters of `FilterProxyConfigure::default()`, so
a configuration that uses the defaults writes the headers on every path, and a
response a later filter returns (a redirect, a `401`, a `403`) carries them too.
The filter writes `Strict-Transport-Security` when the request is known to be
secure: the TLS listener marks its requests, and a deployment behind a proxy that
terminates TLS sets `SecurityHeadersFilter::set_hsts_on_every_request(true)`.
`Content-Security-Policy` is unset by default because it depends on the pages of
the application; set it on a filter instance with
`set_content_security_policy`. To keep a path without the default headers, remove
`headers` from the global filters of the configuration.

`csrf` is the one name Apache Shiro does not have. The default auto-configuration
chain includes it; an application that writes its own chain adds it explicitly:

```rust,ignore
// Every path that changes state carries `csrf`; the pages that render a form keep
// the subject and the session, and the filter writes the token to the request.
chains.insert("/**".to_string(), "csrf, authc".to_string());

// In the handler that renders the form:
let token = request
    .get_attribute(CsrfFilter::TOKEN_ATTRIBUTE_NAME)
    .and_then(|value| value.as_str().map(str::to_string))
    .unwrap_or_default();
```

The token is minted once per session and exposed on the request under
`CsrfFilter::TOKEN_ATTRIBUTE_NAME`. A request that changes state — anything but `GET`, `HEAD`,
`TRACE` and `OPTIONS` — has to present it back in the `X-CSRF-TOKEN` header, in the `_csrf` query
parameter, or in the `_csrf` field of an urlencoded body the filter layer buffered. A request that
carries no session at all is let through, because it holds no credential a browser would attach by
itself; the consequence is that a form which starts the session, such as the login form, is covered
by the `SameSite=Lax` of the session cookie rather than by the filter.

`FilterProxyConfigure` applies the properties of the application — `loginUrl`, `successUrl`,
`unauthorizedUrl` — to the filters of every chain, whether the filter was registered by the
application or built by the chain manager, and a filter the application configured itself keeps its
own URL.

### Login and the saved request

An `authc` or `user` filter that refuses a `GET` remembers its path and query before sending the
client to `loginUrl`. A successful login is then redirected to that URL instead of `successUrl`;
with nothing recorded, the login behaves as before (`fallback_url`, normally `successUrl`). The
URL is consumed on the first redirect, so a later login of the same client does not go back to a
page it already reached.

```text
GET /orders?page=2   -> 302 /login.jsp   (the URL is remembered)
POST /login.jsp      -> 302 /orders?page=2
```

The store is the **session of the framework** — the `NEXT_SESSION` cookie — under
`WebUtils::SAVED_REQUEST_KEY`, not the `JSESSIONID` session of the subject: a client that has not
logged in yet has no subject session, and the request that asks it to log in is the one that has to
be remembered. The application must therefore run its requests through `RequestLifecycle` (as in
the example above) and send both cookies on the next request. A chain that names
`noSessionCreation` stores nothing and the login falls back.

Only a `GET` is remembered: replaying a state-changing request after login would repeat its
effect. The application root, the login page itself, and every value that is not a plain local
path are refused when the URL is read — a `//host`, `/\host`, or control character in the session
must not turn the login into an open redirect or a header injection. Unlike Shiro's `SavedRequest`,
only the URL is kept: the method, headers and body of the interrupted request are not restored.
Applications with their own login endpoint can call `WebUtils::save_request` and
`WebUtils::redirect_to_saved_request` directly.

The web build names the managers of the web layer beside the core ones:

* `DefaultWebSecurityManager` — the manager of an application: it reads the session of the request,
  writes the session cookie, and answers the login with the request and the response at hand;
* `DefaultWebSessionManager` — the session manager that writes and reads `JSESSIONID`;
* `DefaultWebSubjectFactory` and `WebDelegatingSubject` — the subject of a web call, which also
  carries the request and the response;
* `CookieRememberMeManager` — the remember-me identity in a cookie.

## Compatibility boundary

`v2` implements the main Shiro security flows; it is not a drop-in implementation of every
Shiro 3.0.1 API or integration module. The built-in web filter names and their core behaviors
are represented, but the web adapters run through Next Web's `HttpFilter` and Axum request
abstractions rather than Jakarta Servlet.

| Shiro area | v2 status | Boundary |
| --- | --- | --- |
| Subject, authentication, authorization, realms, sessions, caching, events, and password matching | Implemented for the Rust API | The caller supplies the manager in `SubjectContext`; there is no implicit global `SecurityUtils` manager. Applications provide their own storage and integration types where needed. |
| Shiro default web filters | Implemented for the Next Web filter chain | Servlet filters, servlet-container session integration, JSP tags, and Java framework adapters are not part of this crate. |
| INI configuration | Partial | `IniRealm` reads account data; the reflective `IniSecurityManagerFactory` and arbitrary Java object graph configuration are not ported. |
| LDAP and JNDI integrations | Not included | Applications can connect those systems through a custom `Realm` or session DAO. |
| AOP and subject-aware executor wrappers | Not included | These are Java interception/executor integrations; task-local subject scoping is the Rust-side mechanism. |
| Full Shiro plugin ecosystem | Not included | Optional modules and third-party integrations need separate Rust implementations. |

Passing this crate's tests demonstrates the tested Rust flows, not full API or ecosystem parity
with Shiro. Before deployment, configure stable remember-me secrets, secure cookies under HTTPS,
and a shared session DAO for multi-replica deployments as described above. `IpFilter` checks the
transport peer address; behind a reverse proxy it sees the proxy unless a trusted proxy layer
installs the resolved peer address before the filter runs. `ForwardedHeaders` covers the scheme,
the port and the host of a proxied request, but it does not rewrite the peer address: an
`ip[10.0.0.1]` chain behind a proxy matches the proxy, not the client.

## Running the tests

The core tree has its own tests, and they are only compiled without the web integration:

```bash
# The core tree: the login, the roles and permissions of a subject, its session.
cargo test -p next-web-security --no-default-features --features v2

# The core tree and the web integration.
cargo test -p next-web-security --no-default-features --features v2-web

# The Spring Security style tree — the default features of the crate.
cargo test -p next-web-security
```

The complete flow runs on a real Next Web application as well, on a real socket and
through the production filter layer of the framework, and it is driven by a real
HTTP client that keeps its cookies. The framework is a **dev-dependency** of this
crate, never the other way around, so these tests live here:

```bash
# The login form and its session cookie, the roles of the account, the
# unauthorized page, the logout, the HTTP authentication, remember-me, the
# invalid request filter, and several sessions served at once.
cargo test -p next-web-security --no-default-features --features v2-web \
    --test v2_web_security

# The auto-configuration of the tree, in the framework's context and on a real
# socket, and the HTTPS listener.
cargo test -p next-web-security --no-default-features --features v2-web \
    --test v2_auto_configuration --test v2_auto_configuration_web \
    --test v2_security_required --test v2_web_security_tls
```
