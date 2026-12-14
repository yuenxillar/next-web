//! The web filter chain of the Shiro style tree, end to end.
//!
//! An application declares chains by the paths they serve — `/login.jsp` with the
//! anonymous filter, `/**` with the authentication filter — and the resolver
//! picks the chain a request falls into. The tests here hold that path: a request
//! is resolved to the chain of its path, and the filters of that chain run.

#![cfg(all(feature = "v2", feature = "web"))]

use std::sync::{Arc, Mutex};

use axum::{body::Body, http::Request};
use next_web_core::{
    Named, async_trait,
    http::{
        HttpRequest, HttpResponse, StatusCode,
        filter::{FilterError, HttpFilter, HttpFilterChain},
    },
};
use next_web_security::web::filter::mgt::{
    default_filter::DefaultFilter, default_filter_chain_manager::DefaultFilterChainManager,
    filter_chain_manager::FilterChainManager,
    path_matching_filter_chain_resolver::PathMatchingFilterChainResolver,
};

/// The filters of the tests: each records that it ran.
#[derive(Clone)]
struct Recorder {
    name: &'static str,
    log: Arc<Mutex<Vec<String>>>,
}

impl Recorder {
    fn new(name: &'static str, log: &Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            name,
            log: log.clone(),
        }
    }
}

impl Named for Recorder {
    fn name(&self) -> &str {
        self.name
    }
}

#[async_trait]
impl HttpFilter for Recorder {
    async fn do_filter(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        filter_chain: &dyn HttpFilterChain,
    ) -> Result<(), FilterError> {
        self.log
            .lock()
            .expect("the log is not poisoned")
            .push(self.name.to_string());

        filter_chain.do_filter(request, response).await
    }
}

/// The end of a chain: the application itself.
#[derive(Clone)]
struct Terminal {
    log: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl HttpFilterChain for Terminal {
    async fn do_filter(
        &self,
        _request: &mut dyn HttpRequest,
        _response: &mut dyn HttpResponse,
    ) -> Result<(), FilterError> {
        self.log
            .lock()
            .expect("the log is not poisoned")
            .push("terminal".to_string());

        Ok(())
    }
}

/// Builds a manager whose chains are the ones of the tests.
fn manager(log: &Arc<Mutex<Vec<String>>>) -> DefaultFilterChainManager {
    let mut manager = DefaultFilterChainManager::default();
    manager.add_filter("anon", Box::new(Recorder::new("anon", log)), true);
    manager.add_filter("authc", Box::new(Recorder::new("authc", log)), true);
    manager.create_chain("/login.jsp".to_string(), "anon".to_string());
    manager.create_chain("/orders/**".to_string(), "authc".to_string());
    manager.create_chain("/**".to_string(), "authc".to_string());

    manager
}

fn request(path: &str) -> Request<Body> {
    Request::builder()
        .uri(path)
        .body(Body::empty())
        .expect("the request is built")
}

#[test]
fn the_chains_of_a_manager_are_the_paths_it_was_given() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut manager = manager(&log);

    let names = manager.get_chain_names();
    assert_eq!(names, vec!["/login.jsp", "/orders/**", "/**"]);
    assert!(manager.get_filter("anon").is_some());
    assert!(manager.get_filter("missing").is_none());
}

#[tokio::test]
async fn a_request_is_served_by_the_chain_of_its_path() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let resolver = PathMatchingFilterChainResolver::new(manager(&log));
    let terminal = Terminal { log: log.clone() };
    let mut response = axum::response::Response::default();

    let mut login = request("/login.jsp");
    let chain = resolver
        .get_chain(&login, &response, &terminal)
        .expect("the login page has a chain of its own");
    chain
        .do_filter(&mut login, &mut response)
        .await
        .expect("the chain runs");
    assert_eq!(
        *log.lock().expect("the log is not poisoned"),
        vec!["anon".to_string(), "terminal".to_string()]
    );

    log.lock().expect("the log is not poisoned").clear();
    let mut orders = request("/orders/42");
    let chain = resolver
        .get_chain(&orders, &response, &terminal)
        .expect("an order is authenticated");
    chain
        .do_filter(&mut orders, &mut response)
        .await
        .expect("the chain runs");
    assert_eq!(
        *log.lock().expect("the log is not poisoned"),
        vec!["authc".to_string(), "terminal".to_string()]
    );
}

#[tokio::test]
async fn the_deepest_matching_chain_wins() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let resolver = PathMatchingFilterChainResolver::new(manager(&log));

    // `/orders/**` is declared before `/**`, so it is the chain of an order.
    assert!(resolver.path_matches("/orders/**", "/orders/42/items"));
    assert!(resolver.path_matches("/**", "/anything"));
    assert!(!resolver.path_matches("/orders/**", "/users/42"));
}

#[tokio::test]
async fn a_request_without_a_matching_chain_is_left_to_the_application() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let resolver = PathMatchingFilterChainResolver::new(manager(&log));
    let request = request("/anything");

    // The chain names of the manager cover every path here, so the resolver
    // answers; a manager without a chain answers nothing.
    assert!(
        resolver
            .get_chain(
                &request,
                &axum::response::Response::default(),
                &Terminal { log: log.clone() }
            )
            .is_some()
    );

    let empty = PathMatchingFilterChainResolver::new(DefaultFilterChainManager::default());
    assert!(
        empty
            .get_chain(
                &request,
                &axum::response::Response::default(),
                &Terminal { log: log.clone() }
            )
            .is_none()
    );
}

#[tokio::test]
async fn a_filter_the_application_registered_refuses_the_path_of_its_chain() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut manager = DefaultFilterChainManager::default();

    // An application that registers a filter of its own under a name a chain uses —
    // which is how a deployment hands its configured `ssl` or `csrf` to the proxy.
    // The chain has to hand it the path: a filter of the port that was never given
    // one passes every request through, and a filter that passes everything is a
    // filter that protects nothing.
    manager.add_filter(
        "noAccess",
        DefaultFilter::from_str("noAccess")
            .expect("`noAccess` is a name of the port")
            .new_instance(),
        true,
    );
    manager.add_filter("open", Box::new(Recorder::new("open", &log)), true);
    manager.create_chain("/admin".to_string(), "noAccess".to_string());
    manager.create_chain("/public".to_string(), "open".to_string());

    let resolver = PathMatchingFilterChainResolver::new(manager);
    let terminal = Terminal { log: log.clone() };

    let mut refused = request("/admin");
    let mut response = axum::response::Response::default();
    let chain = resolver
        .get_chain(&refused, &response, &terminal)
        .expect("the path has a chain");
    chain
        .do_filter(&mut refused, &mut response)
        .await
        .expect("the chain runs");

    assert_eq!(response.status_code(), StatusCode::FORBIDDEN);
    assert!(
        log.lock().expect("the log is not poisoned").is_empty(),
        "a refused request never reaches the application"
    );

    let mut served = request("/public");
    let mut response = axum::response::Response::default();
    let chain = resolver
        .get_chain(&served, &response, &terminal)
        .expect("the path has a chain");
    chain
        .do_filter(&mut served, &mut response)
        .await
        .expect("the chain runs");

    assert_eq!(response.status_code(), StatusCode::OK);
    assert_eq!(
        *log.lock().expect("the log is not poisoned"),
        vec!["open".to_string(), "terminal".to_string()],
        "the filter of the admin path leaves the public one alone"
    );
}

#[tokio::test]
async fn the_configuration_in_the_brackets_reaches_a_filter_of_the_application() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut manager = DefaultFilterChainManager::default();

    manager.add_filter(
        "port",
        DefaultFilter::from_str("port")
            .expect("`port` is a name of the port")
            .new_instance(),
        true,
    );
    manager.add_filter("open", Box::new(Recorder::new("open", &log)), true);
    manager.create_chain("/api/**".to_string(), "port[8443]".to_string());
    manager.create_chain("/**".to_string(), "open".to_string());

    let resolver = PathMatchingFilterChainResolver::new(manager);
    let terminal = Terminal { log: log.clone() };

    // The client used the port the chain names, so the chain serves it. The port
    // is the one of the request URI, the host the one the client asked for.
    let mut on_the_port = Request::builder()
        .uri("http://api.example:8443/api/orders")
        .header("host", "api.example")
        .body(Body::empty())
        .expect("the request builds");
    let mut response = axum::response::Response::default();
    let chain = resolver
        .get_chain(&on_the_port, &response, &terminal)
        .expect("the path has a chain");
    chain
        .do_filter(&mut on_the_port, &mut response)
        .await
        .expect("the chain runs");

    assert_eq!(
        response.status_code(),
        StatusCode::OK,
        "the port of the brackets is the port the request arrives on"
    );

    // The client used another port, so the chain sends it to the one it names.
    let mut on_another_port = Request::builder()
        .uri("http://api.example:9999/api/orders")
        .header("host", "api.example")
        .body(Body::empty())
        .expect("the request builds");
    let mut response = axum::response::Response::default();
    let chain = resolver
        .get_chain(&on_another_port, &response, &terminal)
        .expect("the path has a chain");
    chain
        .do_filter(&mut on_another_port, &mut response)
        .await
        .expect("the chain runs");

    assert_eq!(response.status_code(), StatusCode::FOUND);
    assert_eq!(
        response.header("location"),
        Some("http://api.example:8443/api/orders"),
        "the redirect names the port of the chain"
    );
}

#[test]
fn the_chains_share_the_filter_they_name() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut manager = DefaultFilterChainManager::default();

    manager.add_filter("shared", Box::new(Recorder::new("shared", &log)), true);
    manager.create_chain("/one/**".to_string(), "shared".to_string());
    manager.create_chain("/two/**".to_string(), "shared".to_string());

    // The configuration finalizes the chains; a manager used directly does it
    // with `finalize`.
    manager.finalize();

    let one = manager
        .get_chain("/one/**")
        .expect("the first chain is defined")
        .get_object();
    let two = manager
        .get_chain("/two/**")
        .expect("the second chain is defined")
        .get_object();

    assert_eq!(one.len(), 1);
    assert_eq!(two.len(), 1);
    assert!(
        Arc::ptr_eq(&one[0], &two[0]),
        "the chains hold one filter, not a copy per chain: a copy would duplicate the state of \
         the filter and make the chains disagree about it"
    );
}

#[tokio::test]
async fn a_shared_filter_protects_every_chain_it_is_named_in() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut manager = DefaultFilterChainManager::default();

    // A filter of the port, registered by the application under a name a chain
    // uses, and named by two chains. Its path matching must cover both.
    manager.add_filter(
        "noAccess",
        DefaultFilter::from_str("noAccess")
            .expect("`noAccess` is a name of the port")
            .new_instance(),
        true,
    );
    manager.create_chain("/admin".to_string(), "noAccess".to_string());
    manager.create_chain("/private".to_string(), "noAccess".to_string());

    let resolver = PathMatchingFilterChainResolver::new(manager);
    let terminal = Terminal { log: log.clone() };

    for path in ["/admin", "/private"] {
        let mut request = request(path);
        let mut response = axum::response::Response::default();
        let chain = resolver
            .get_chain(&request, &response, &terminal)
            .expect("the path has a chain");
        chain
            .do_filter(&mut request, &mut response)
            .await
            .expect("the chain runs");

        assert_eq!(
            response.status_code(),
            StatusCode::FORBIDDEN,
            "the filter refuses the path [{}] of each chain it serves",
            path
        );
    }

    assert!(
        log.lock().expect("the log is not poisoned").is_empty(),
        "a refused request never reaches the application"
    );
}
