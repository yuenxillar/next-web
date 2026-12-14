use std::{
    any::{Any, type_name_of_val},
    borrow::Cow,
    collections::{HashMap, HashSet},
    error::Error,
    panic::AssertUnwindSafe,
    sync::{Arc, OnceLock},
};

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::{
    Router,
    response::{IntoResponse, Response},
};

use next_web_context::{APPLICATION_ARGUMENTS_SINGLETON_NAME, ApplicationContextExt};
use next_web_core::{
    ApplyRouter,
    any::AnyValue,
    config::auto_configuration::AutoConfiguration,
    constants::application_constants::APPLICATION_DEFAULT_PORT,
    env::{
        COMMAND_LINE_PROPERTY_SOURCE_NAME, CompositePropertySource, ConfigurableEnvironment,
        DEFAULT_NON_OPTION_ARGS_PROPERTY_NAME, MutablePropertySources, PropertySource,
        SimpleCommandLinePropertySource,
    },
    http::{DefaultResourceDispatcher, ResourceDispatcher},
    io::{DefaultResourceLoader, ResourceLoader},
    metrics::{ApplicationStartup, DefaultApplicationStartup, StartupStep},
    service::BackgroundService,
    util::indexmap::IndexMap,
};
use next_web_singletons::factory::{SingletonFactory, config::SingletonRegistry, support::Key};
use reqwest::StatusCode;
use tokio::sync::RwLock;
use tracing::{Level, enabled};

use crate::manager::background_service_manager::BackgroundServiceManager;
use crate::{
    ApplicationArguments, ApplicationBannerPrinter, ApplicationContextFactory,
    ApplicationContextInitializer, ApplicationEnvironment, ApplicationEventHandler,
    ApplicationInfoPropertySource, ApplicationProperties, ApplicationRunner,
    ApplicationShutdownHook, Banner, ConfigurableApplicationContext, DefaultApplicationArguments,
    DefaultApplicationContextFactory, ErrorHandler, Event, NextWebErrorReporter, StartupInfoLogger,
    application_banner_printer::PrintedBanner,
    autoconfigure::web_auto_configuration::WebAutoConfiguration,
    autoregister::http_handler_autoregister::HttpHandlerAutoRegister,
    banner::BannerMode,
    context::{
        ContextIdApplicationContextInitializer, RouterContext, logging::LoggingEventHandler,
        properties::source::ConfigurationPropertySources,
    },
    diagnostics::error_analyzers::ErrorAnalyzers,
    env::{DefaultPropertiesPropertySource, MapPropertySource},
    support::EnvironmentPostProcessorEventHandler,
    util::InventoryHelper,
    web::server::{Server, WebServer},
};

#[cfg(feature = "tls-rustls")]
use crate::web::server::TlsWebServer;
use crate::web::server::autoconfigure::ServerProperties;

/// The application shutdown hook, used to clean up resources on shutdown.
pub static APPLICATION_SHUTDOWN_HOOK: OnceLock<ApplicationShutdownHook> = OnceLock::new();

/// The result type for application operations.
pub type ApplicationResult<T> = Result<T, Box<dyn Error>>;

/// The application state, wrapped in an [`Arc`] and [`RwLock`] to allow shared access.
pub type ApplicationState = Arc<RwLock<Box<dyn ConfigurableApplicationContext>>>;

/// The entry point of an application.
///
/// The trait describes what the framework needs to know about an application:
/// the routes it serves, the OpenAPI document that describes them, and the
/// responses it returns for a request that no route matches and for a handler
/// that panics. An application implements the trait on its root type and hands
/// that type to [`NextWebApplication`], which prepares the environment, creates
/// the application context, applies the auto-configurations, and runs the
/// server:
///
/// ```ignore
/// #[derive(Default)]
/// struct MyApplication;
///
/// impl Application for MyApplication {}
///
/// #[tokio::main]
/// async fn main() {
///     NextWebApplication::<MyApplication>::default().run().await
/// }
/// ```
///
/// Every method has a default implementation, and the routes do not have to be
/// declared by hand: [`Application::router`] collects the handlers that are
/// annotated with the request mapping macros, so an application that only
/// serves routes is often an empty `impl` block. A method is overridden when the
/// default behavior is not the right one, for example to describe the API with a
/// custom OpenAPI document or to format the errors the framework generates
/// itself.
///
/// The methods are called by [`NextWebApplication`] while it starts, so an
/// implementation must not assume that the application context of the
/// application is available before [`Application::router`] is called.
///
/// # Type Parameters
///
/// * `E` - The [`ErrorHandler`] that formats the responses the framework
///   generates itself: the `404 Not Found` response of
///   [`Application::fallback`] and the `500 Internal Server Error` response of
///   [`Application::catch_panic`]. The default is `()`, which serves the
///   message of the error as plain text.
pub trait Application<E = ()>
where
    E: ErrorHandler,
{
    /// Returns the background services the application contributes.
    ///
    /// A background service is a long-running task that runs next to the web
    /// server, for example a UDP listener, a message consumer, or a maintenance
    /// worker. The framework registers and starts these services before it
    /// binds the web server, checks their health periodically, restarts a
    /// service whose task exits or reports unhealthy, and shuts them down
    /// through [`APPLICATION_SHUTDOWN_HOOK`] when the application stops. The
    /// default implementation returns an empty collection.
    ///
    /// # Arguments
    ///
    /// * `ctx` - The application context of the application.
    ///
    /// # Returns
    ///
    /// The services the application contributes.
    fn background_services(
        &self,
        _ctx: &mut dyn ConfigurableApplicationContext,
    ) -> Vec<Arc<dyn BackgroundService>> {
        Vec::new()
    }

    /// Builds the router of the application.
    ///
    /// The default implementation collects every handler that is registered
    /// with the request mapping macros, lets each handler register its route in
    /// a [`RouterContext`], and folds the routes into a single [`Router`]. When
    /// the `enable-open-api` feature is enabled it also builds the OpenAPI
    /// document of the application with [`Application::open_api`], stores the
    /// document in the context, and mounts the JSON document and the Swagger UI
    /// that serve it.
    ///
    /// The framework completes the router before the server binds: the routers
    /// of the [`ApplyRouter`] singletons are merged into it, the fallback of
    /// [`Application::fallback`] is installed, and the layers that handle
    /// timeouts, panics, CORS, and tracing are added.
    ///
    /// # Arguments
    ///
    /// * `ctx` - The application context of the application, which the OpenAPI
    ///   document is stored in.
    ///
    /// # Returns
    ///
    /// The router the web server serves.
    #[allow(unused_variables)]
    fn router(&self, ctx: &mut dyn ConfigurableApplicationContext) -> Router {
        #[cfg(feature = "enable-open-api")]
        let mut context = RouterContext::with_openapi(self.open_api(ctx));

        #[cfg(not(feature = "enable-open-api"))]
        let mut context = RouterContext::new();

        #[allow(unused)]
        let mut router = InventoryHelper::iter::<&dyn HttpHandlerAutoRegister>()
            .into_iter()
            .fold(Router::new(), |router, handler| {
                handler.register(router, &mut context)
            });

        #[cfg(feature = "enable-open-api")]
        {
            ctx.insert_singleton_with_default_name(
                context.open_api.take().expect("open_api is not available"),
            );

            // Expose the collected OpenAPI document as a JSON endpoint. The handler
            // pulls the `OpenApi` singleton from the application context, so it always
            // serves the same document that the handlers registered above contributed to.
            router = router
                .route("/api-docs/openapi.json", axum::routing::get(openapi))
                .merge(
                    utoipa_swagger_ui::SwaggerUi::new("/swagger-ui").config(
                        utoipa_swagger_ui::Config::new(["/api-docs/openapi.json"])
                            .filter(true)
                            .with_credentials(true)
                            .persist_authorization(true),
                    ),
                );
        }

        router
    }

    /// Builds the OpenAPI document that describes the API of the application.
    ///
    /// The default implementation describes the API with the
    /// [`OpenApiProperties`](crate::open_api::OpenApiProperties) that the
    /// framework binds from the `next.open_api` prefix of the environment and
    /// registers as a singleton, and falls back to the defaults of the
    /// properties when the application configures none of them. The document
    /// starts without paths or components: the handlers contribute their
    /// operations to it while [`Application::router`] registers them.
    ///
    /// The method only exists when the crate is built with the
    /// `enable-open-api` feature, which is what mounts the endpoints that serve
    /// the document.
    ///
    /// # Arguments
    ///
    /// * `ctx` - The application context of the application, which holds the
    ///   properties the document is described by.
    ///
    /// # Returns
    ///
    /// The OpenAPI document of the application.
    #[cfg(feature = "enable-open-api")]
    fn open_api(
        &self,
        ctx: &mut dyn ConfigurableApplicationContext,
    ) -> next_web_open_api::openapi::OpenApi {
        use crate::open_api::OpenApiProperties;

        // The properties are registered as a singleton while the application
        // starts, and an application that configures none falls back to the
        // defaults of the framework.
        let info = ctx
            .get_singleton_option_with_default_name::<OpenApiProperties>()
            .map(OpenApiProperties::to_info)
            .unwrap_or_else(|| OpenApiProperties::default().to_info());

        next_web_open_api::openapi::OpenApiBuilder::new()
            .info(info)
            .paths(next_web_open_api::openapi::path::Paths::new())
            .components(Some(next_web_open_api::openapi::Components::new()))
            .build()
    }

    /// Handles a request that no route matches.
    ///
    /// The framework installs this as the fallback of the router, so the
    /// response it returns is served for every request the application does not
    /// route. The default implementation delegates to
    /// [`ErrorHandler::handle_error`] and sets the status of the response to
    /// [`StatusCode::NOT_FOUND`].
    ///
    /// # Returns
    ///
    /// The response the framework serves for an unmatched request.
    fn fallback() -> impl IntoResponse {
        let mut resp = E::handle_error("Not Found").into_response();
        *resp.status_mut() = StatusCode::NOT_FOUND;
        resp
    }

    /// Turns the payload of a panicking handler into a response.
    ///
    /// The framework registers this as the panic handler of the router, so a
    /// handler that panics does not take the server down with it. The default
    /// implementation recovers the message of the panic from the payload, logs
    /// it at the error level, delegates to [`ErrorHandler::handle_error`], and
    /// sets the status of the response to
    /// [`StatusCode::INTERNAL_SERVER_ERROR`].
    ///
    /// # Arguments
    ///
    /// * `err` - The payload the panic was resumed with, which is the boxed
    ///   value a [`std::panic::catch_unwind`] yields. The message is read from
    ///   the [`String`] and `&str` payloads a panic carries, and the other
    ///   payloads are reported as `Unknown error`.
    ///
    /// # Returns
    ///
    /// The response the framework serves for the failed request.
    fn catch_panic(err: Box<dyn Any + Send + 'static>) -> Response {
        let error = err
            .downcast_ref::<String>()
            .map(String::as_str)
            .unwrap_or_else(|| {
                err.downcast_ref::<&str>()
                    .map(|s| *s)
                    .unwrap_or("Unknown error")
            });

        tracing::error!("Service panicked: {}", error);
        Self::to_error_response(error)
    }

    /// Converts an error into an HTTP 500 Internal Server Error response.
    ///
    /// The provided error is converted into a `Cow<'static, str>` and passed to
    /// the framework-specific error handler `E::handle_error`. The resulting
    /// response is then forced to use `StatusCode::INTERNAL_SERVER_ERROR`,
    /// regardless of the status code originally produced by the handler.
    ///
    /// # Arguments
    ///
    /// * `err` - The error value to convert. It can be any type that implements
    ///   `Into<Cow<'static, str>>`, such as `&'static str`, `String`, or
    ///   `Cow<'static, str>`.
    ///
    /// # Returns
    ///
    /// A `Response` representing an HTTP 500 Internal Server Error.
    fn to_error_response<'a>(err: impl Into<Cow<'a, str>>) -> Response {
        let error = err.into();
        let mut resp = E::handle_error(error.as_ref()).into_response();
        *resp.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
        resp
    }
}

pub struct NextWebApplication<T> {
    add_command_line_properties: bool,
    banner: Option<Box<dyn Banner>>,
    resource_loader: Option<Arc<dyn ResourceLoader>>,
    environment: Option<Box<dyn ConfigurableEnvironment>>,
    initializers: Vec<Box<dyn ApplicationContextInitializer>>,
    event_handlers: Vec<Box<dyn ApplicationEventHandler>>,
    default_properties: Option<HashMap<String, AnyValue>>,
    additional_profiles: HashSet<String>,
    application_context_factory: Box<dyn ApplicationContextFactory>,
    application_startup: Box<dyn ApplicationStartup>,
    properties: ApplicationProperties,
    application: T,
    handler_singleton_dependencies: Vec<Key>,
}

impl<T> NextWebApplication<T>
where
    T: Application,
    T: Default,
    T: 'static,
{
    /// Creates a new `NextWebApplication` with the given resource loader.
    pub fn new(resource_loader: Option<Arc<dyn ResourceLoader>>) -> Self {
        Self {
            resource_loader,
            add_command_line_properties: true,
            banner: None,
            environment: None,
            initializers: vec![Box::new(ContextIdApplicationContextInitializer::default())],
            event_handlers: vec![
                // The logging properties are bound from the environment, so
                // the config data is loaded before the logging is initialized.
                Box::new(EnvironmentPostProcessorEventHandler::default()),
                Box::new(LoggingEventHandler::default()),
            ],
            default_properties: None,
            additional_profiles: HashSet::new(),
            properties: Default::default(),
            application_context_factory: Box::new(DefaultApplicationContextFactory::default()),
            application_startup: Box::new(DefaultApplicationStartup::default()),
            application: T::default(),
            handler_singleton_dependencies: Vec::new(),
        }
    }

    /// Run the application.
    ///
    /// A panic that stops the startup is reported once, by the framework: the hook
    /// of the framework keeps the message and the location of the panic while the
    /// startup runs, and the analysis of the failure names both. See
    /// [startup_panic](crate::diagnostics::startup_panic).
    pub async fn run(mut self) {
        use futures::FutureExt;

        crate::diagnostics::startup_panic::install_hook();

        let future = async {
            // The guard is what keeps the hook of the framework in charge of the
            // panics of this startup: it holds the count while it is alive and
            // releases it when the startup ends, whether it ends well or unwinds.
            // The binding therefore has to live for the whole startup — `let _ =`
            // would drop it at the end of this statement, and the hook of the
            // standard library would report the panic again.
            //
            // The startup ends before the server is awaited, not when `run`
            // returns: a server answers requests for the rest of the life of the
            // process, so a guard held across it would silence every panic of the
            // process — of a request handler, of a background task, of a test
            // thread — for good. `release` is called right before serving, and a
            // panic raised before it still reaches `handle_run_panic` through
            // `take_recorded`.
            let mut startup_guard = crate::diagnostics::startup_panic::StartupPanicGuard::new();
            APPLICATION_SHUTDOWN_HOOK.get_or_init(|| Default::default());

            // Start
            let mut startup = StandardStartup::default();
            self.send_event(|handlers| handlers.starting(std::any::type_name::<T>()));

            let application_arguments = DefaultApplicationArguments::new(std::env::args());
            let environment = self.prepare_environment(&application_arguments);
            let _ = self.print_banner(environment.as_ref());
            let mut context = self.create_application_context()?;
            let application_startup = std::mem::replace(
                &mut self.application_startup,
                Box::new(DefaultApplicationStartup::default()),
            );
            context.set_application_startup(application_startup);
            self.prepare_context(
                context.as_mut(),
                environment.clone(),
                &application_arguments,
            )?;
            self.refresh_context(context.as_mut()).await?;
            self.after_refresh(context.as_mut(), &application_arguments)
                .await?;
            let time_taken_to_started = startup.started();
            if self.properties.is_log_startup_info() {
                StartupInfoLogger::new(
                    Some(type_name_of_val(&self.application)),
                    environment.as_ref(),
                )
                .log_started(&startup);
            }
            self.send_event(|handlers| handlers.started(context.as_mut(), time_taken_to_started));
            self.call_runners(context.as_mut(), &application_arguments)
                .await?;
            if !context.is_closed() {
                self.send_event(|handlers| handlers.ready(context.as_mut(), startup.ready()));
            }

            // Everything the startup can fail on has happened: the context is
            // refreshed, the routes are built and the singletons are resolved. The
            // guard is handed to the server so it is released once the router is
            // built and the server is about to answer requests: from there on a
            // panic is an ordinary panic again, and it is the hook of the standard
            // library that prints it.
            self.run_web_server(environment.as_ref(), context, &mut startup_guard)
                .await?;
            ApplicationResult::<()>::Ok(())
        };

        match AssertUnwindSafe(future).catch_unwind().await {
            Ok(Err(error)) => self.handle_run_error(error.as_ref()).await,
            Err(payload) => self.handle_run_panic(payload.as_ref()).await,
            Ok(_) => return,
        }
    }

    /// Binds the web server to the specified environment and context.
    ///
    /// The `startup_guard` is released right before the server is awaited, which
    /// is where the startup of the application ends: every step that can fail on
    /// a panic has run by then, and the panics of the requests the server answers
    /// have to reach the hook of the standard library instead of being kept quiet.
    ///
    /// # Arguments
    ///
    /// * `environment` - The environment the address, the port and the TLS
    ///   settings are read from.
    /// * `context` - The refreshed context the router and its services are built
    ///   from.
    /// * `startup_guard` - The guard that keeps the hook of the framework in
    ///   charge of the panics of the startup.
    async fn run_web_server(
        &mut self,
        environment: &dyn ConfigurableEnvironment,
        mut ctx: Box<dyn ConfigurableApplicationContext>,
        startup_guard: &mut crate::diagnostics::startup_panic::StartupPanicGuard,
    ) -> ApplicationResult<()> {
        let port = environment
            .get_property_or_default("next.server.port", "11000")
            .parse::<u16>()
            .unwrap_or(APPLICATION_DEFAULT_PORT);
        let address = environment.get_property_or_default("next.server.address", "0.0.0.0");
        let socket_addr = format!("{}:{}", address, port).parse::<std::net::SocketAddr>()?;
        let mut router = self
            .application
            .router(ctx.as_mut())
            .fallback(|| async { T::fallback() })
            // Prevent program panic caused by users not setting routes
            .route("/_20250101", axum::routing::get(|| async { "a new year!" }));

        // Take ownership of the singleton dependencies registered in the router context,
        // so they can be preloaded below if lazy initialization is disabled.
        self.handler_singleton_dependencies =
            RouterContext::default().take_singleton_dependencies();

        // When lazy initialization is off, eagerly preload all singleton handlers so that
        // any initialization errors surface at startup rather than on first use.
        if !self.properties.is_lazy() {
            self.preload_handler_singletons(ctx.as_mut()).await?;
        }

        let background_services = self.application.background_services(ctx.as_mut());
        self.start_background_services(ctx.as_mut(), background_services)
            .await?;

        router = self.apply_routers(ctx.as_mut(), router)?;
        router = self.add_layers(ctx.as_mut(), router);
        router = self.add_state(ctx, router);

        if let Some(context_path) = environment
            .get_property("next.server.context_path")
            .as_ref()
            .and_then(|s| ServerProperties::normalize_context_path(s))
        {
            let new_router = Router::new();
            router = new_router.nest(&context_path, router);
        }

        // The router is built, the chain definitions of the application are
        // parsed and the filters are resolved: the startup is over.
        startup_guard.release();

        // TLS is used when it is enabled for the environment, which requires
        // the crate to be built with its TLS support.
        #[cfg(feature = "tls-rustls")]
        if TlsWebServer::is_enabled(environment) {
            let mut tls_web_server =
                TlsWebServer::from_environment(environment, socket_addr, router).await?;
            return tls_web_server.run().await;
        }

        let mut web_server = WebServer::new(socket_addr, router);
        web_server.run().await?;

        Ok(())
    }

    /// Starts the given background services.
    ///
    /// This method merges the provided `services` with any additional
    /// `BackgroundService` instances resolved from the application context,
    /// registers them all with a newly created `BackgroundServiceManager`,
    /// starts them together, and finally stores the manager as a singleton
    /// in the context.
    ///
    /// If the combined service list is empty, it returns successfully
    /// without doing anything.
    ///
    /// # Arguments
    /// - `ctx`: The application context, used to resolve additional background
    ///   services and to register the manager as a singleton.
    /// - `services`: The list of background services to start, each passed as an
    ///   `Arc<dyn BackgroundService>`. Additional services of the same type are
    ///   appended from the context.
    ///
    /// # Returns
    /// - `Ok(())`: All services were successfully registered, started, and the
    ///   manager was stored in the context.
    /// - `Err(_)`: An error occurred during registration or startup, and is
    ///   returned early.
    ///
    /// # Errors
    /// This function returns an error if `manager.register` fails for any service,
    /// or if any result returned by `manager.start_all` contains an error. In both
    /// cases, the error is propagated upward via the `?` operator.
    ///
    /// # Notes
    /// - Services resolved from `ctx` are appended after the explicitly provided
    ///   ones, so the final start order follows the combined list.
    /// - The manager is only inserted into the context after all services have
    ///   started successfully.
    async fn start_background_services(
        &self,
        ctx: &mut dyn ConfigurableApplicationContext,
        mut services: Vec<Arc<dyn BackgroundService>>,
    ) -> ApplicationResult<()> {
        // Register all background services
        services.extend(ctx.resolve_by_type::<Arc<dyn BackgroundService>>());

        if services.is_empty() {
            return Ok(());
        }

        let background_service_manager = BackgroundServiceManager::new();

        for service in services {
            background_service_manager.register(service).await?;
        }

        for started_result in background_service_manager.start_all().await {
            started_result.result?;
        }

        ctx.insert_singleton_with_default_name(background_service_manager);

        Ok(())
    }

    /// Preloads all registered handler singletons into the given application context.
    ///
    /// Iterates over every key in `handler_singleton_dependencies`, draining the list
    /// as it goes. For each key, it checks whether the singleton is already available
    /// in one of three ways:
    ///
    /// 1. The key is registered as-is (`contains_singleton_boxed`).
    /// 2. A "default" variant of the key (with an empty `name`) is registered.
    /// 3. The key can be resolved asynchronously via `resolve_boxed_async`.
    ///
    /// If none of these succeed, the function returns an error, ensuring that
    /// missing singletons are caught at startup rather than on first use.
    ///
    /// # Errors
    ///
    /// Returns [`ApplicationResult`] if any handler singleton cannot be resolved.
    async fn preload_handler_singletons(
        &mut self,
        context: &mut dyn ConfigurableApplicationContext,
    ) -> ApplicationResult<()> {
        for key in self.handler_singleton_dependencies.drain(..) {
            let mut default_key = key.clone();
            default_key.name = std::borrow::Cow::Borrowed("");

            let is_available = context.contains_singleton_boxed(&key)
                || context.contains_singleton_boxed(&default_key)
                || context.resolve_boxed_async(&key).await.is_some();

            if !is_available {
                return Err(format!("failed to resolve handler singleton: {key:?}").into());
            }
        }
        Ok(())
    }

    /// Adds the necessary layers to the router.
    ///
    /// The filter layer is installed first, so the panic, the timeout, and the
    /// CORS layers that are added afterwards wrap it: a filter that panics or
    /// that takes too long is still handled by them, and the CORS headers are
    /// added to the response of a filter that rejects the request.
    ///
    /// The layer that prepares a request is installed last, so it is the
    /// outermost layer: the per-request state is read before every other layer
    /// runs and is therefore available to all of them.
    fn add_layers(&self, ctx: &mut dyn ConfigurableApplicationContext, router: Router) -> Router {
        use crate::web::server::{PrepareRequestState, add_filter_layer, prepare_request_layer};

        // The resolver of the locale of a request is resolved when the router is
        // built, because the layer that prepares a request runs before the
        // layers that add an extension to it.
        #[cfg(feature = "enable-i18n")]
        let locale_resolver = ctx
            .get_singleton_option_with_name::<Arc<dyn crate::web::i18n::LocaleResolver>>(
                "localeResolver",
            )
            .cloned();
        #[cfg(feature = "enable-i18n")]
        let prepare_state = Arc::new(PrepareRequestState::new(locale_resolver));
        #[cfg(not(feature = "enable-i18n"))]
        let prepare_state = Arc::new(PrepareRequestState::new());

        add_filter_layer::<T>(ctx, router)
            .route_layer(tower_http::catch_panic::CatchPanicLayer::custom(
                T::catch_panic,
            ))
            .route_layer(tower_http::timeout::TimeoutLayer::with_status_code(
                StatusCode::REQUEST_TIMEOUT,
                std::time::Duration::from_secs(5),
            ))
            .layer(
                tower_http::cors::CorsLayer::new()
                    .allow_origin(tower_http::cors::AllowOrigin::mirror_request())
                    // SockJS fallback POSTs may include browser credentials. Scope
                    // credential permission to SockJS endpoints instead of
                    // enabling it for every application route.
                    .allow_credentials(tower_http::cors::AllowCredentials::predicate(|_, parts| {
                        let segments = parts
                            .uri
                            .path()
                            .trim_matches('/')
                            .split('/')
                            .collect::<Vec<_>>();
                        let is_sockjs_transport = segments.len() >= 4
                            && segments.get(segments.len() - 3).is_some_and(|server| {
                                server.len() == 3
                                    && server.bytes().all(|byte| byte.is_ascii_digit())
                            })
                            && matches!(
                                segments.last().copied(),
                                Some("xhr" | "xhr_send" | "xhr_streaming" | "websocket")
                            );
                        is_sockjs_transport
                    }))
                    .allow_methods(tower_http::cors::AllowMethods::mirror_request())
                    .allow_headers(tower_http::cors::AllowHeaders::mirror_request())
                    .max_age(std::time::Duration::from_secs(60) * 10),
            )
            .route_layer(tower_http::trace::TraceLayer::new_for_http())
            .route_layer(axum::middleware::from_fn_with_state(
                prepare_state,
                prepare_request_layer,
            ))
    }

    /// Adds the state of the application to the routes of the router.
    ///
    /// Every request that matches a route is given two extensions:
    ///
    /// * [`ApplicationState`], the context of the running application, which the
    ///   handlers of an application reach through the `FindSingleton`
    ///   extractors, and
    /// * `Arc<dyn ResourceDispatcher>`, the dispatcher that renders a resource
    ///   of the application, which a filter or a handler reaches through
    ///   [`HttpRequest::resource_dispatcher`].
    ///
    /// A dispatcher registered with the context wins, so an application that
    /// renders its views with a dispatcher of its own registers one and this
    /// uses it; without one the dispatcher reads the loader the web layer is
    /// configured with, which the application installed while it started, see
    /// [`resource_loader_from_environment`](crate::resources::resource_loader_from_environment).
    ///
    /// The extensions are added to the routes rather than to the whole router,
    /// so a request that matches no route is answered by the fallback without
    /// the state of the application being built for it.
    ///
    /// [`HttpRequest::resource_dispatcher`]:
    ///     next_web_core::http::HttpRequest::resource_dispatcher
    fn add_state(
        &self,
        mut ctx: Box<dyn ConfigurableApplicationContext>,
        router: Router,
    ) -> Router {
        let dispatcher = ctx
            .resolve_by_type::<Arc<dyn ResourceDispatcher>>()
            .into_iter()
            .next()
            .unwrap_or_else(|| Arc::new(DefaultResourceDispatcher::new()));

        router
            .route_layer(axum::Extension::<ApplicationState>(Arc::new(RwLock::new(
                ctx,
            ))))
            .route_layer(axum::Extension::<Arc<dyn ResourceDispatcher>>(dispatcher))
    }

    /// Applies all routers registered in the application context to the router.
    fn apply_routers(
        &mut self,
        ctx: &mut dyn ConfigurableApplicationContext,
        mut router: Router,
    ) -> Result<Router, Box<dyn Error>> {
        let mut apply_routers = ctx.resolve_by_type::<Box<dyn ApplyRouter>>();
        apply_routers.sort_by_key(|ar| ar.order());

        router = router.merge(
            apply_routers
                .into_iter()
                .map(|mut val| val.apply(&mut *ctx))
                .filter(|val| val.has_routes())
                .fold(axum::Router::new(), |acc, r| acc.merge(r)),
        );

        Ok(router)
    }

    fn prepare_environment(
        &mut self,
        application_arguments: &dyn ApplicationArguments,
    ) -> Arc<dyn ConfigurableEnvironment> {
        // Create and configure the environment
        let mut environment = self.get_or_create_environment();
        self.configure_environment(environment.as_mut(), application_arguments.source_args());
        ConfigurationPropertySources::attach(environment.as_mut());

        let additional_profiles = self
            .additional_profiles()
            .into_iter()
            .map(ToOwned::to_owned)
            .collect::<Vec<_>>();
        let resource_loader = self.effective_resource_loader();
        self.send_event(|handlers| {
            handlers.environment_prepared(
                environment.as_mut(),
                resource_loader,
                additional_profiles,
            )
        });

        ApplicationInfoPropertySource::move_to_end(environment.as_mut());
        DefaultPropertiesPropertySource::move_to_end(environment.as_mut());
        self.bind_to_application(environment.as_ref());
        // The environment is kept as it is. The original converts it when it
        // was not supplied by the caller, but such a conversion has to preserve
        // the property sources and the profiles that have been configured by
        // now. Recreating the environment here would drop the property sources
        // that were contributed by the config data, by the command line and by
        // the application information, so the properties of the configuration
        // files would never be seen by the application.
        ConfigurationPropertySources::attach(environment.as_mut());

        Arc::from(environment)
    }

    fn prepare_context(
        &mut self,
        context: &mut dyn ConfigurableApplicationContext,
        environment: Arc<dyn ConfigurableEnvironment>,
        application_arguments: &DefaultApplicationArguments,
    ) -> ApplicationResult<()> {
        // The loader is built from the environment before the environment is
        // handed to the context, because the context owns it afterwards.
        let resource_loader = self.effective_resource_loader().unwrap_or_else(|| {
            crate::resources::resource_loader_from_environment(environment.as_ref())
        });

        context.set_environment(environment);

        // The views and the dispatches of the process read the loader installed
        // here, so that they serve the resources with the configuration of the
        // application. The first installation wins, which is the loader of the
        // first application of the process.
        if next_web_core::io::install_web_resource_loader(Arc::clone(&resource_loader)).is_err() {
            tracing::debug!("the web layer keeps the resource loader that was installed first");
        }

        context.set_resource_loader(resource_loader);
        context
            .insert_singleton_with_name(self.properties.is_allow_override(), "mainAllowOverride");

        self.apply_initializers(context);
        self.send_event(|handlers| handlers.context_prepared(context));
        if self.properties.is_log_startup_info() {
            self.log_startup_info(context);
            self.log_startup_profile_info(context);
        }

        context
            .singleton_factory()?
            .registry_mut()
            .register_singleton::<Arc<dyn ApplicationArguments>, _>(
                APPLICATION_ARGUMENTS_SINGLETON_NAME,
                Arc::new(application_arguments.to_owned()),
            );

        self.send_event(|handlers| handlers.context_loaded(context));
        Ok(())
    }

    async fn refresh_context(
        &self,
        application_context: &mut dyn ConfigurableApplicationContext,
    ) -> ApplicationResult<()> {
        // Refresh the underlying ApplicationContext. The application waits for
        // the instances of the providers that are created asynchronously, which
        // is what the asynchronous refresh does.
        application_context
            .refresh_async()
            .await
            .map_err(Into::into)
    }

    fn send_event<'a, F>(&'a mut self, handler_action: F)
    where
        F: FnOnce(&mut EventHandlers<'a>),
    {
        let mut event_handlers = EventHandlers {
            handlers: &mut self.event_handlers,
            application_startup: self.application_startup.as_mut(),
        };
        handler_action(&mut event_handlers);
    }

    fn get_or_create_environment(&mut self) -> Box<dyn ConfigurableEnvironment> {
        if let Some(environment) = self.environment.take() {
            return environment;
        }

        match self.application_context_factory.create_environment() {
            Some(environment) => return environment,
            None => {
                return DefaultApplicationContextFactory::default()
                    .create_environment()
                    .unwrap_or(Box::new(ApplicationEnvironment::default()));
            }
        }
    }

    /// Template method delegating to configurePropertySources(ConfigurableEnvironment, String[])
    /// and configureProfiles(ConfigurableEnvironment, String[]) in that order. Override this method for complete
    /// control over Environment customization, or one of the above for fine-grained control
    /// over property sources or profiles, respectively.
    fn configure_environment(
        &self,
        environment: &mut dyn ConfigurableEnvironment,
        args: &[String],
    ) {
        self.configure_property_sources(environment, args);
        self.configure_profiles(environment, args);
    }

    /// Add, remove or re-order any PropertySources in this application's environment.
    fn configure_property_sources(
        &self,
        environment: &mut dyn ConfigurableEnvironment,
        args: &[String],
    ) {
        let sources = environment.property_sources();

        if let Some(default_properties) = self.default_properties.as_ref() {
            if !default_properties.is_empty() {
                let default_properties = default_properties
                    .iter()
                    .map(|(key, value)| (key.clone(), value.to_string()))
                    .collect();

                DefaultPropertiesPropertySource::add_or_merge(default_properties, sources);
            }
        }

        if self.add_command_line_properties && !args.is_empty() {
            configure_command_line_property_source(sources, args);
        }

        environment
            .property_sources()
            .add_last(Box::new(ApplicationInfoPropertySource::default()));
    }

    /// Configure which profiles are active (or active by default) for this application environment.
    ///  Additional profiles may be activated during configuration file processing through the next.profiles.active property.
    #[allow(unused_variables)]
    fn configure_profiles(&self, environment: &dyn ConfigurableEnvironment, args: &[String]) {}

    /// Bind the environment to the ApplicationProperties.
    fn bind_to_application(&mut self, environment: &dyn ConfigurableEnvironment) {
        self.properties.bind(environment);
    }

    fn print_banner<'a>(
        &'a self,
        environment: &dyn ConfigurableEnvironment,
    ) -> Option<PrintedBanner<'a>> {
        if self.properties.get_banner_mode() == BannerMode::Off {
            return None;
        }

        // The banner borrows the loader it was resolved from, so the loader the
        // framework falls back to is the shared one rather than a local of this
        // call. It is also the loader the config data reads its locations from,
        // so the resources directory is read once for both.
        let resource_loader: &'a dyn ResourceLoader = self.resource_loader_ref();

        let banner_printer = ApplicationBannerPrinter::new(resource_loader, self.banner.as_deref());
        if self.properties.get_banner_mode() == BannerMode::Log {
            return Some(banner_printer.print_to_logger(environment));
        }

        Some(
            banner_printer
                .print_to_writer(environment, &mut std::io::stdout())
                .expect("Failed to print banner to stdout"),
        )
    }

    fn embedded_resource_loader() -> Option<Arc<dyn ResourceLoader>> {
        #[cfg(feature = "embed-resources")]
        {
            return crate::resources::embedded_resource_loader();
        }
        None
    }

    fn embedded_resource_loader_ref() -> Option<&'static dyn ResourceLoader> {
        #[cfg(feature = "embed-resources")]
        {
            return crate::resources::embedded_resource_loader_ref();
        }
        None
    }

    /// Returns the resource loader an explicitly configured loader takes
    /// precedence over.
    fn resource_loader_ref(&self) -> &dyn ResourceLoader {
        if let Some(loader) = self.resource_loader.as_deref() {
            return loader;
        }

        if let Some(loader) = Self::embedded_resource_loader_ref() {
            return loader;
        }

        DefaultResourceLoader::shared()
    }

    /// Returns the resource loader the configuration data is read with.
    fn effective_resource_loader(&self) -> Option<Arc<dyn ResourceLoader>> {
        self.resource_loader
            .clone()
            .or_else(Self::embedded_resource_loader)
    }

    /// Strategy method used to create the ApplicationContext.
    fn create_application_context(
        &self,
    ) -> ApplicationResult<Box<dyn ConfigurableApplicationContext>> {
        match self.application_context_factory.create() {
            Some(context) => Ok(context),
            None => Err("ApplicationContextFactory created none context".into()),
        }
    }

    /// Apply any ApplicationContextInitializers to the context before it is refreshed.
    fn apply_initializers(&mut self, context: &mut dyn ConfigurableApplicationContext) {
        for initializer in self.initializers() {
            initializer.initialize(context);
        }
    }

    /// Called to log startup information, subclasses may override to add additional logging.
    fn log_startup_info(&self, context: &dyn ConfigurableApplicationContext) {
        if context.parent().is_none() {
            StartupInfoLogger::new(
                Some(type_name_of_val(&self.application)),
                context.environment(),
            )
            .log_starting();
        }
    }

    /// Called to log active profile information.
    fn log_startup_profile_info(&self, context: &dyn ConfigurableApplicationContext) {
        if enabled!(Level::INFO) {
            let env = context.environment();
            let active_profiles = Self::quote_profiles(env.active_profiles());
            if active_profiles.is_empty() {
                let default_profiles = Self::quote_profiles(env.default_profiles());
                let message = format!(
                    "{} default {}: ",
                    default_profiles.len(),
                    if default_profiles.len() <= 1 {
                        "profile"
                    } else {
                        "profiles"
                    }
                );
                tracing::info!(
                    "No active profile set, falling back to {}{}",
                    message,
                    default_profiles.join(", ")
                );
            } else {
                let message = if active_profiles.len() == 1 {
                    "1 profile is active: ".to_owned()
                } else {
                    format!("{} profiles are active: ", active_profiles.len())
                };

                tracing::info!("The following {}{}", message, active_profiles.join(", "));
            }
        }
    }

    fn quote_profiles(profiles: &[String]) -> Vec<String> {
        profiles
            .iter()
            .map(|profile| format!("\"{profile}\""))
            .collect()
    }

    /// Called after the context has been refreshed.
    async fn after_refresh(
        &mut self,
        context: &mut dyn ConfigurableApplicationContext,
        _application_arguments: &dyn ApplicationArguments,
    ) -> ApplicationResult<()> {
        self.autoconfigure(context).await
    }

    /// Automatically configures the application context.
    async fn autoconfigure(
        &mut self,
        context: &mut dyn ConfigurableApplicationContext,
    ) -> ApplicationResult<()> {
        WebAutoConfiguration.configure(context).await
    }

    async fn call_runners<'a>(
        &'a self,
        context: &'a mut dyn ConfigurableApplicationContext,
        args: &'a dyn ApplicationArguments,
    ) -> ApplicationResult<()> {
        let mut runners = context.resolve_by_type::<Box<dyn ApplicationRunner>>();
        runners.sort_by_key(|runner| runner.order());

        for mut runner in runners.into_iter() {
            runner.run(args).await?;
        }

        Ok(())
    }

    /// Converts a caught panic payload into a referenceable error and delegates
    /// to [`Self::handle_run_error`].
    ///
    /// The panic the hook of the startup kept is the one that is reported, so that
    /// the description of the failure names the file and the line the panic was
    /// raised at. A panic the hook did not see, because it was raised before the
    /// startup installed it, is reported from the payload alone.
    async fn handle_run_panic(self, payload: &(dyn Any + Send)) {
        let error = match crate::diagnostics::startup_panic::take_recorded() {
            Some(panic) => PanicError::from_startup_panic(panic),
            None => PanicError::from_payload(payload),
        };
        self.handle_run_error(&error).await;
    }

    fn get_error_reporters(&self) -> Vec<Box<dyn NextWebErrorReporter>> {
        vec![Box::new(ErrorAnalyzers::with_deault_analyzers())]
    }

    /// Handles a error that occurred while running the application.
    ///
    /// The error is passed by reference so it can be inspected by the
    /// registered [`NextWebErrorReporter`]s (for example to locate a cause in
    /// its `source` chain) before the process exits.
    async fn handle_run_error(mut self, error: &(dyn Error + 'static)) {
        self.send_event(|handlers| handlers.error(error));
        let mut reporters = self.get_error_reporters();
        self.report_error(&mut reporters, error);

        if let Some(shutdown_hook) = APPLICATION_SHUTDOWN_HOOK.get() {
            shutdown_hook.shutdown().await;
            shutdown_hook.wait_for_completion().await;
        }

        // Exit the process with a non-zero status code to indicate failure.
        std::process::exit(1)
    }

    fn report_error(
        &self,
        error_reporters: &mut [Box<dyn NextWebErrorReporter>],
        error: &(dyn std::error::Error + 'static),
    ) {
        for reporter in error_reporters {
            if reporter.report_error(error) {
                return;
            }
        }

        if enabled!(Level::ERROR) {
            tracing::error!(error = ?error, "Application run failed");
        }
    }

    /// Sets the Banner instance which will be used to print the banner when no static banner file is provided.
    pub fn set_banner<B>(&mut self, banner: B)
    where
        B: Banner + 'static,
    {
        self.banner = Some(Box::new(banner));
    }

    /// SSets the mode used to display the banner when the application runs.
    pub fn set_banner_mode(&mut self, banner_mode: BannerMode) {
        self.properties.set_banner_mode(banner_mode);
    }

    /// Sets if the application information should be logged when the application starts. Defaults to true.
    pub fn set_log_startup_info(&mut self, log_startup_info: bool) {
        self.properties.set_log_startup_info(log_startup_info);
    }

    /// Sets whether properties can be overridden by environment variables.
    pub fn set_allow_override(&mut self, allow_override: bool) {
        self.properties.set_allow_override(allow_override);
    }

    /// Sets if a CommandLinePropertySource should be added to the application context in order to expose arguments. Defaults to true.
    pub fn set_add_command_line_properties(&mut self, add_command_line_properties: bool) {
        self.add_command_line_properties = add_command_line_properties;
    }

    /// Set default environment properties which will be used in addition to those in the existing Environment.
    pub fn set_default_properties(&mut self, default_properties: HashMap<String, AnyValue>) {
        self.default_properties = Some(default_properties);
    }

    /// Set additional profile values to use (on top of those set in system or command line properties).
    pub fn set_additional_profiles<I, V>(&mut self, additional_profiles: I)
    where
        I: IntoIterator<Item = V>,
        V: Into<String>,
    {
        self.additional_profiles = additional_profiles.into_iter().map(Into::into).collect();
    }

    /// Returns the additional profiles set on this application.
    pub fn additional_profiles(&self) -> &HashSet<String> {
        &self.additional_profiles
    }

    /// Sets the underlying environment that should be used with the created application context.
    pub fn set_environment<E>(&mut self, environment: Option<E>)
    where
        E: ConfigurableEnvironment,
        E: 'static,
    {
        self.environment = environment
            .map(|environment| Box::new(environment) as Box<dyn ConfigurableEnvironment>);
    }

    /// Returns the sources of the application properties.
    pub fn sources(&self) -> &HashSet<String> {
        &self.properties.get_sources()
    }

    /// Sets the sources of the application properties.
    pub fn set_sources(&mut self, sources: HashSet<String>) {
        self.properties.set_sources(sources);
    }

    pub fn set_lazy(&mut self, lazy: bool) {
        self.properties.set_lazy(lazy);
    }

    pub fn is_lazy(&self) -> bool {
        self.properties.is_lazy()
    }

    /// Returns the shutdown hook used to coordinate application shutdown.
    ///
    /// Register callbacks with [`ApplicationShutdownHook::add_hook`] before
    /// running the application and trigger them with
    /// [`ApplicationShutdownHook::shutdown`] when it is time to stop.
    pub fn shutdown_hook(&self) -> Option<&ApplicationShutdownHook> {
        APPLICATION_SHUTDOWN_HOOK.get()
    }

    /// The ResourceLoader that will be used in the ApplicationContext.
    pub fn resource_loader(&self) -> Option<&Arc<dyn ResourceLoader>> {
        self.resource_loader.as_ref()
    }

    /// Sets the ResourceLoader that will be used in the ApplicationContext.
    pub fn set_resource_loader<R>(&mut self, resource_loader: R)
    where
        R: ResourceLoader,
        R: 'static,
    {
        self.resource_loader = Some(Arc::new(resource_loader));
    }

    /// Sets the application factory that will be used to create the application.
    pub fn set_application_factory<F>(&mut self, application_factory: F)
    where
        F: ApplicationContextFactory,
        F: 'static,
    {
        self.application_context_factory = Box::new(application_factory);
    }

    /// Sets the initializers that will be used to initialize the application context.
    pub fn set_initializers<I>(&mut self, initializers: I)
    where
        I: IntoIterator<Item = Box<dyn ApplicationContextInitializer>>,
    {
        self.initializers = initializers.into_iter().collect();
    }

    /// Adds an initializer to the list of initializers that will be used to initialize the application context.
    pub fn add_initializers<I>(&mut self, initializers: I)
    where
        I: IntoIterator<Item = Box<dyn ApplicationContextInitializer>>,
    {
        self.initializers.extend(initializers.into_iter());
    }

    /// Returns the initializers that will be used to initialize the application context.
    pub fn initializers(&mut self) -> &mut [Box<dyn ApplicationContextInitializer>] {
        &mut self.initializers
    }

    /// Sets the event handlers that will be used to handle application events.
    pub fn set_event_handlers<I>(&mut self, event_handlers: I)
    where
        I: IntoIterator<Item = Box<dyn ApplicationEventHandler>>,
    {
        self.event_handlers = event_handlers.into_iter().collect();
    }

    /// Adds an event handler to the list of event handlers that will be used to handle application events.
    pub fn add_event_handlers<I>(&mut self, event_handlers: I)
    where
        I: IntoIterator<Item = Box<dyn ApplicationEventHandler>>,
    {
        self.event_handlers.extend(event_handlers.into_iter());
    }

    /// Returns the event handlers that will be used to handle application events.
    pub fn event_handlers(&mut self) -> &mut [Box<dyn ApplicationEventHandler>] {
        &mut self.event_handlers
    }

    /// Sets the application startup implementation.
    pub fn set_application_startup<S>(&mut self, startup: S)
    where
        S: ApplicationStartup,
        S: 'static,
    {
        self.application_startup = Box::new(startup);
    }

    /// Returns the application startup implementation, if one has been set.
    pub fn application_startup(&self) -> &dyn ApplicationStartup {
        self.application_startup.as_ref()
    }

    /// Returns the application.
    pub fn application(&self) -> &T {
        &self.application
    }
}

impl<T> Default for NextWebApplication<T>
where
    T: Application,
    T: Default,
    T: 'static,
{
    fn default() -> Self {
        Self::new(None)
    }
}

/// Tracks application startup timing.
///
/// Mirrors the original `StandardStartup` implementation: it captures a
/// wall-clock start time at construction and reports how long it took to reach
/// the "started" state.
pub struct StandardStartup {
    /// The wall-clock start time, in milliseconds since the Unix epoch.
    start_time_millis: u64,
    /// The monotonic instant captured at construction time.
    start_instant: Instant,
    /// The duration taken to reach the "started" state, once recorded.
    time_taken_to_started: Option<Duration>,
}

impl StandardStartup {
    /// The action label reported by this startup tracker.
    const STANDARD_ACTION: &str = "Started";

    /// Returns the wall-clock start time, in milliseconds since the Unix epoch.
    ///
    /// # Returns
    ///
    /// The start time in milliseconds.
    pub fn start_time_millis(&self) -> u64 {
        self.start_time_millis
    }

    /// Returns the process uptime, if it can be determined.
    ///
    /// There is no portable equivalent of the JVM runtime MX singleton, so this
    /// approximates uptime using the elapsed time since construction. A real
    /// implementation could read `/proc/self/stat` on Linux.
    ///
    /// # Returns
    ///
    /// The process uptime in milliseconds, or `None` when it cannot be read.
    pub fn process_uptime_millis(&self) -> Option<u64> {
        match self.start_instant.elapsed() {
            elapsed => Some(elapsed.as_millis() as u64),
        }
    }

    /// Returns the process uptime, if it can be determined.
    ///
    /// There is no portable equivalent of the JVM runtime MX singleton, so this
    /// approximates uptime using the elapsed time since construction. A real
    /// implementation could read `/proc/self/stat` on Linux.
    ///
    /// # Returns
    ///
    /// The process uptime, or `None` when it cannot be read.
    pub fn process_uptime(&self) -> Option<Duration> {
        match self.start_instant.elapsed() {
            elapsed => Some(elapsed),
        }
    }

    /// Returns the action label reported by this startup tracker.
    ///
    /// # Returns
    ///
    /// The action label.
    pub fn action(&self) -> &'static str {
        Self::STANDARD_ACTION
    }

    /// Records the time taken to reach the "started" state and returns it.
    ///
    /// Calling this method more than once overwrites the previously recorded
    /// duration.
    ///
    /// # Returns
    ///
    /// The duration taken to start.
    pub fn started(&mut self) -> Duration {
        let elapsed = self.start_instant.elapsed();
        self.time_taken_to_started = Some(elapsed);
        elapsed
    }

    /// Returns the recorded time taken to start.
    ///
    /// # Returns
    ///
    /// The duration taken to start.
    ///
    /// # Errors
    ///
    /// Returns [`StartupError::NotStarted`] when [`Self::started`] has not been
    /// called yet.
    pub fn time_taken_to_started(&self) -> Result<Duration, &'static str> {
        self.time_taken_to_started.ok_or("Not started")
    }

    /// Returns the time taken since the startup tracker was created.
    ///
    /// This mirrors the original private `ready()` helper.
    ///
    /// # Returns
    ///
    /// The elapsed duration.
    pub fn ready(&self) -> Duration {
        self.start_instant.elapsed()
    }
}

impl Default for StandardStartup {
    fn default() -> Self {
        Self {
            start_time_millis: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
            start_instant: Instant::now(),
            time_taken_to_started: None,
        }
    }
}

/// Error adapter that turns a caught panic payload into a standard error.
///
/// [`std::panic::catch_unwind`] yields `Box<dyn Any + Send>`, which cannot be
/// handed to a [`NextWebErrorReporter`]. This wrapper extracts the usual panic
/// message (`&str` or `String`) and exposes it as a referenceable
/// [`std::error::Error`].
#[derive(Debug)]
struct PanicError {
    message: String,
    /// The file, the line and the column the panic was raised at, when the hook
    /// of the startup saw it.
    location: Option<String>,
}

impl PanicError {
    /// Builds a [`PanicError`] from a panic payload.
    fn from_payload(payload: &(dyn Any + Send)) -> Self {
        let message = payload
            .downcast_ref::<&str>()
            .map(|message| (*message).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "Unknown panic".to_string());

        Self {
            message,
            location: None,
        }
    }

    /// Builds a [PanicError] from the panic the hook of the startup kept.
    ///
    /// # Arguments
    ///
    /// * panic - The panic an application stopped on while it started.
    fn from_startup_panic(panic: crate::diagnostics::startup_panic::StartupPanic) -> Self {
        Self {
            message: panic.message().to_owned(),
            location: panic.location().map(ToOwned::to_owned),
        }
    }
}

impl std::fmt::Display for PanicError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)?;

        // The location of the panic is the part an application needs to find it,
        // so the description names it as well.
        if let Some(location) = self.location.as_deref() {
            write!(f, "\n\n")?;
            write!(f, "Location:")?;
            write!(f, "\n\n")?;
            write!(f, "{location}")?;
        }

        Ok(())
    }
}

impl Error for PanicError {}

struct EventHandlers<'a> {
    handlers: &'a mut [Box<dyn ApplicationEventHandler>],
    application_startup: &'a mut dyn ApplicationStartup,
}

impl<'a> EventHandlers<'a> {
    pub fn starting(&mut self, main_application: &'static str) {
        self.do_with_listeners(
            "next.web.application.starting",
            |handler| {
                handler.handle_event(Event::Starting { args: &[] });
            },
            Some(&mut |step| {
                step.tag("mainApplicationTypeName", main_application.to_owned());
            }),
        );
    }

    pub fn environment_prepared(
        &mut self,
        environment: &'a mut dyn ConfigurableEnvironment,
        resource_loader: Option<Arc<dyn ResourceLoader>>,
        additional_profiles: Vec<String>,
    ) {
        self.do_with_listeners(
            "next.web.application.environment-prepared",
            |handler| {
                handler.handle_event(Event::EnvironmentPrepared(
                    crate::EnvironmentPreparedPayload {
                        args: &[],
                        environment,
                        resource_loader: resource_loader.to_owned(),
                        additional_profiles: additional_profiles.to_owned(),
                    },
                ));
            },
            None,
        );
    }

    pub fn context_prepared(&mut self, context: &'a mut dyn ConfigurableApplicationContext) {
        self.do_with_listeners(
            "next.web.application.context-prepared",
            |handler| {
                handler.handle_event(Event::ContextPrepared { args: &[], context });
            },
            None,
        );
    }

    pub fn context_loaded(&mut self, context: &'a mut dyn ConfigurableApplicationContext) {
        self.do_with_listeners(
            "next.web.application.context-loaded",
            |handler| {
                handler.handle_event(Event::ContextLoaded { args: &[], context });
            },
            None,
        );
    }

    pub fn started(
        &mut self,
        context: &'a mut dyn ConfigurableApplicationContext,
        time_taken: Duration,
    ) {
        self.do_with_listeners(
            "next.web.application.started",
            |handler| {
                handler.handle_event(Event::Started {
                    args: &[],
                    context,
                    time_taken: Some(time_taken),
                });
            },
            None,
        );
    }

    pub fn ready(
        &mut self,
        context: &'a mut dyn ConfigurableApplicationContext,
        time_taken: Duration,
    ) {
        self.do_with_listeners(
            "next.web.application.ready",
            |handler| {
                handler.handle_event(Event::Ready {
                    args: &[],
                    context,
                    time_taken: Some(time_taken),
                });
            },
            None,
        );
    }

    pub fn error(&mut self, err: &(dyn Error + 'static)) {
        self.do_with_listeners(
            "next.web.application.failed",
            |handler| {
                handler.handle_event(Event::Error { args: &[], err });
            },
            Some(&mut |step| {
                step.tag("error", type_name_of_val(err).to_owned());
                step.tag("message", err.to_string());
            }),
        );
    }

    fn do_with_listeners<F>(
        &mut self,
        step_name: &str,
        handler_action: F,
        step_action: Option<&mut dyn FnMut(&mut dyn StartupStep)>,
    ) where
        F: FnMut(&mut Box<dyn ApplicationEventHandler>),
    {
        let mut step = self.application_startup.start(step_name);
        self.handlers.iter_mut().for_each(handler_action);

        if let Some(action) = step_action {
            action(step.as_mut());
        }
        step.end();
    }
}

/// Builds the map representation of the given command line arguments.
///
/// The resulting map can be stored in a [`MapPropertySource`] and combined with
/// other map-backed sources, for example through a [`CompositePropertySource`].
fn command_line_properties(args: &[String]) -> IndexMap<String, String> {
    let source = SimpleCommandLinePropertySource::new(args);
    let mut properties = IndexMap::new();

    for name in source.property_names() {
        if let Some(value) = source.property(name) {
            properties.insert(name.to_string(), value);
        }
    }

    if let Some(value) = source.property(DEFAULT_NON_OPTION_ARGS_PROPERTY_NAME) {
        properties.insert(DEFAULT_NON_OPTION_ARGS_PROPERTY_NAME.to_string(), value);
    }

    properties
}

/// Adds the given command line arguments to the property sources, or merges
/// them with an already registered command line property source.
///
/// When a source named [`COMMAND_LINE_PROPERTY_SOURCE_NAME`] already exists, a
/// composite source holding the new arguments first and the existing source
/// second takes its place. The new arguments therefore keep the highest
/// precedence, and the composite keeps the position of the source it replaces.
/// Otherwise, the new source is added with the highest precedence.
///
/// # Arguments
///
/// * `sources` - The property sources to update.
/// * `args` - The raw command line arguments.
fn configure_command_line_property_source(sources: &mut MutablePropertySources, args: &[String]) {
    let name = COMMAND_LINE_PROPERTY_SOURCE_NAME;

    // Remember the source preceding the command line source, so that the
    // composite can be put back at the same position.
    let previous = sources
        .iter()
        .take_while(|source| source.name() != name)
        .last()
        .map(|source| source.name().to_owned());

    match sources.remove(name) {
        Some(existing) => {
            let mut composite = CompositePropertySource::new(name);
            composite.add_property_source(Box::new(MapPropertySource::new(
                "nextWebApplicationCommandLineArgs".to_owned(),
                command_line_properties(args),
            )));
            composite.add_property_source(existing);

            match previous {
                Some(previous) => sources.add_after(&previous, Box::new(composite)),
                None => sources.add_first(Box::new(composite)),
            }
        }
        None => sources.add_first(Box::new(MapPropertySource::new(
            name.to_owned(),
            command_line_properties(args),
        ))),
    }
}
/// Serves the OpenAPI document as a JSON response.
///
/// The [`next_web_open_api::openapi::OpenApi`] instance is pulled from the application
/// context via [`FindSingleton`], which resolves a singleton of the requested type.
/// This keeps the handler independent of how the document was built: it only needs
/// the context to already contain an `OpenApi` value, which is inserted during router
/// setup when the `enable-open-api` feature is on.
///
/// The handler is gated behind `enable-open-api` because both the extractor's target
/// type and the OpenAPI document only exist when that feature is enabled.
#[cfg(feature = "enable-open-api")]
async fn openapi(
    crate::extract::FindSingleton(openapi): crate::extract::FindSingleton<
        next_web_open_api::openapi::OpenApi,
    >,
) -> axum::Json<next_web_open_api::openapi::OpenApi> {
    axum::Json(openapi)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// An application that keeps the default behavior of the trait.
    #[derive(Default)]
    struct TestApplication;

    impl Application for TestApplication {}

    #[tokio::test]
    async fn global_cors_preserves_credentialed_sockjs_origin_headers() {
        use axum::{body::Body, routing::get};
        use tower::ServiceExt;

        async fn sockjs_response() -> Response {
            Response::builder()
                .header("access-control-allow-origin", "https://client.example")
                .header("access-control-allow-credentials", "true")
                .body(Body::empty())
                .unwrap()
        }

        let application = NextWebApplication::<TestApplication>::default();
        let mut context: Box<dyn ConfigurableApplicationContext> =
            Box::new(crate::context::DefaultApplicationContext::default());
        let router = application.add_layers(
            &mut *context,
            Router::new().route("/sockjs/info", get(sockjs_response)),
        );

        let response = router
            .clone()
            .oneshot(
                axum::extract::Request::builder()
                    .uri("/sockjs/info")
                    .header("origin", "https://client.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .expect("the router answers");

        assert_eq!(
            response
                .headers()
                .get("access-control-allow-origin")
                .unwrap(),
            "https://client.example"
        );
        assert_eq!(
            response
                .headers()
                .get("access-control-allow-credentials")
                .unwrap(),
            "true"
        );

        let preflight = router
            .oneshot(
                axum::extract::Request::builder()
                    .method("OPTIONS")
                    .uri("/sockjs/000/session/xhr_send")
                    .header("origin", "https://client.example")
                    .header("access-control-request-method", "POST")
                    .header("access-control-request-headers", "content-type")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .expect("the preflight is answered");
        assert_eq!(
            preflight
                .headers()
                .get("access-control-allow-origin")
                .unwrap(),
            "https://client.example"
        );
        assert_eq!(
            preflight
                .headers()
                .get("access-control-allow-credentials")
                .unwrap(),
            "true"
        );
        assert_eq!(
            preflight
                .headers()
                .get("access-control-allow-methods")
                .unwrap(),
            "POST"
        );
        assert_eq!(
            preflight
                .headers()
                .get("access-control-allow-headers")
                .unwrap(),
            "content-type"
        );

        let mut ordinary_context: Box<dyn ConfigurableApplicationContext> =
            Box::new(crate::context::DefaultApplicationContext::default());
        let ordinary_router = application.add_layers(
            &mut *ordinary_context,
            Router::new().route("/api/update", get(sockjs_response)),
        );
        let ordinary_preflight = ordinary_router
            .oneshot(
                axum::extract::Request::builder()
                    .method("OPTIONS")
                    .uri("/api/update")
                    .header("origin", "https://client.example")
                    .header("access-control-request-method", "POST")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .expect("the ordinary preflight is answered");
        assert!(
            ordinary_preflight
                .headers()
                .get("access-control-allow-credentials")
                .is_none()
        );
    }

    /// The state of the application and the dispatcher of the resources are
    /// installed on the routes, so a filter or a handler reaches them through
    /// the extensions of the request it was given.
    #[tokio::test]
    async fn the_state_and_the_resource_dispatcher_are_installed_on_the_routes() {
        use axum::{body::Body, routing::get};
        use next_web_core::http::HttpRequest;
        use tower::ServiceExt;

        /// Answers after checking what the request carries.
        async fn inspect(request: axum::extract::Request) -> &'static str {
            assert!(request.extensions().get::<ApplicationState>().is_some());
            assert!(request.resource_dispatcher().is_some());

            "inspected"
        }

        let application = NextWebApplication::<TestApplication>::default();
        let context: Box<dyn ConfigurableApplicationContext> =
            Box::new(crate::context::DefaultApplicationContext::default());
        let router = application.add_state(context, Router::new().route("/inspect", get(inspect)));

        let response = router
            .oneshot(
                axum::extract::Request::builder()
                    .uri("/inspect")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .expect("the router answers");

        assert_eq!(response.status(), StatusCode::OK);
    }

    /// The environment that is prepared is the one that is used: the property
    /// sources that the config data and the command line contributed must still
    /// be there when the preparation is done.
    #[test]
    fn keeps_the_property_sources_of_the_prepared_environment() {
        let root = std::env::temp_dir().join(format!(
            "next-web-prepared-environment-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("application.yaml"),
            "next:\n  test:\n    name: config-data\n",
        )
        .unwrap();

        let mut resource_loader = DefaultResourceLoader::new(&root, None);
        resource_loader.load().unwrap();

        let mut application = NextWebApplication::<TestApplication>::default();
        application.set_resource_loader(resource_loader);

        let arguments = DefaultApplicationArguments::new([
            "test_application".to_owned(),
            "--next.test.name=command-line".to_owned(),
        ]);

        let environment = application.prepare_environment(&arguments);

        let names: Vec<&str> = environment
            .property_sources_ref()
            .iter()
            .map(|source| source.name())
            .collect();
        assert!(
            names.contains(&"application.yaml"),
            "the config data is missing from {names:?}"
        );
        assert!(
            names.contains(&COMMAND_LINE_PROPERTY_SOURCE_NAME),
            "the command line is missing from {names:?}"
        );
        assert_eq!(
            environment.get_property("next.test.name"),
            Some("command-line".to_owned())
        );

        let _ = fs::remove_dir_all(&root);
    }

    /// The values of the configuration files that are marked as encrypted are
    /// decrypted while the environment is prepared, so the application reads
    /// the plaintext through the properties it uses.
    #[cfg(feature = "decrypt-properties")]
    #[test]
    fn decrypts_the_encrypted_values_of_the_configuration_files() {
        let root = std::env::temp_dir().join(format!(
            "next-web-decrypted-configuration-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let ciphertext = crate::util::aes::encrypt("s3cr3t", "password").unwrap();
        fs::write(
            root.join("application.yaml"),
            format!(
                "next:\n  test:\n    password: \"{}{}\"\n",
                crate::env::property_decryptor::SECURE_PROPERTY_PREFIX,
                ciphertext
            ),
        )
        .unwrap();

        let mut resource_loader = DefaultResourceLoader::new(&root, None);
        resource_loader.load().unwrap();

        let mut application = NextWebApplication::<TestApplication>::default();
        application.set_resource_loader(resource_loader);

        let arguments = DefaultApplicationArguments::new([
            "test_application".to_owned(),
            "--next.decrypt.password=password".to_owned(),
        ]);

        let environment = application.prepare_environment(&arguments);

        assert_eq!(
            environment.get_property("next.test.password"),
            Some("s3cr3t".to_owned())
        );

        let _ = fs::remove_dir_all(&root);
    }
}
