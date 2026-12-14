English | [简体中文](README.zh-CN.md)

# Next Web

> Build web applications with joy and simplicity.

[![Crates.io](https://img.shields.io/crates/v/next-web.svg)](https://crates.io/crates/next-web)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Next Web is a Rust web application framework built on Tokio and Axum. It borrows the way a Spring
application is organized — a context, singletons, configuration properties, auto-configuration,
lifecycle, events and scheduling — and brings those ideas to Rust with procedural macros, so a
service that keeps growing stays organized instead of turning into a pile of handlers.

It answers two questions: how to write a route, and how to structure an application that will need
security, data access, messaging, API documentation and observability later on. Start with a small
HTTP service; add the rest when you need it.

## Core Capabilities

- **Macro-driven development** — routes, dependency injection, configuration properties, scheduling,
  retries and validation are declared with procedural macros.
- **Application context and singletons** — `ApplicationContext` owns the components of the
  application; `#[singleton]`, `#[configuration]` and `#[provider]` make the wiring explicit.
- **Configuration and environment variables** — YAML / properties files, profiles, typed
  configuration binding, and `${property:default}` / `#{ENV_VAR:default}` placeholders.
- **Auto-configuration** — starters and application-level configuration are organized with
  `AutoConfiguration` and `#[auto_configuration]`, applied in a declared order and only when their
  conditions hold.
- **Lifecycle, events and background services** — the `Application` trait exposes startup and
  shutdown hooks, application events, and long-running services that run beside the web server.
- **Modular by design** — the framework, the context, the macros and every integration live in
  separate crates, enabled by features.
- **Built for real services** — Redis, databases, MQTT, message queues, mail, WebSocket, OpenAPI,
  security, scheduling, XXL-JOB, a Pingora-based gateway, and more.
- **Mature runtime** — Tokio and Axum underneath; mimalloc on Windows and jemalloc on Linux by
  default.

## Requirements

- Rust `1.98.1` or newer (the workspace uses edition 2024)
- Cargo

## Quick Start

```toml
[dependencies]
next-web = "0.2.4"
tokio = { version = "1.54.1", features = ["macros", "rt-multi-thread"] }
```

To enable most optional capabilities at once, use the `full` feature:

```toml
[dependencies]
next-web = { version = "0.2.4", features = ["full"] }
```

```rust
use next_web::{
    Application, NextWebApplication,
    macros::bind::get_mapping,
};

#[derive(Default)]
struct TestApplication;

impl Application for TestApplication {}

#[get_mapping(path = "/hello")]
async fn hello() -> &'static str {
    "Hello World!"
}

#[tokio::main]
async fn main() {
    NextWebApplication::<TestApplication>::default()
        .run()
        .await
}
```

```bash
cargo run
```

The server listens on `11000` by default. Use `next.server.address` and `next.server.port` to change
it.

## Application Model

| Piece | What it does |
| --- | --- |
| `Application` | The application type: routes, background services, startup and shutdown hooks |
| `#[get_mapping]`, `#[post_mapping]`, … | Declare a handler and the route it answers |
| `#[singleton]` | Register a component in the application context |
| `#[configuration]` + `#[provider]` | Contribute components from a configuration class, before auto-configuration runs |
| `#[auto_configuration]` | Organize starter-style configuration with conditions and ordering |
| `#[configuration_properties]` | Bind a struct to a prefix of the environment |
| `#[scheduled]` | Run a method on a schedule |
| `#[retryable]` | Retry a method with a declared policy |
| `#[desensitize]` | Mask sensitive fields when a value is serialized |

A configuration runs **before** the auto-configurations, which is what lets an application
contribute the state a starter depends on. An auto-configuration runs only when its conditions
hold, and the `before` / `after` names refine the order of both.

## Configuration and Environment Variables

By default, the framework loads `application.yaml`, `application.yml` or `application.properties`.
The sources can be changed with `next.config.location`, `next.config.additional_location` and
`next.config.import`. Profiles are supported as well.

```yaml
next:
  server:
    address: 0.0.0.0
    port: 11000
```

Values support two placeholders:

- `${property:default}` — resolves a configuration property, for example `${next.application.name:demo}`.
- `#{ENV_VAR:default}` — resolves a process environment variable, for example
  `#{DATABASE_URL:jdbc:mysql://localhost:3306/default}`. The text after the first colon is the
  default; without a default and without the variable, binding returns a clear error.

In YAML, a value that starts with `#` has to be quoted:

```yaml
next:
  datasource:
    url: "#{DATABASE_URL:jdbc:mysql://localhost:3306/default}"
```

## Modules

The workspace keeps the framework separate from its integrations:

| Crate | Description |
| --- | --- |
| `next-web` | Application entry point, web server, configuration loading, lifecycle, events, auto-configuration, diagnostics |
| `next-web-core` | Environment and configuration binding, HTTP abstractions, filters, metrics, messaging, common utilities |
| `next-web-context` | `ApplicationContext`, singletons, `MessageSource`, property sources, placeholders |
| `next-web-singletons` | Singleton registration, creation and dependency resolution |
| `next-web-macros` | Routes, dependency injection, configuration properties, scheduling, retries, desensitization, security guards |
| `next-web-util` / `next-web-utils` | Placeholder parsing, and helpers for cron, crypto, dates, files, HTML, images and IO |
| `next-web-security` | Security: authentication, authorization, sessions, and two mutually exclusive trees (`v1`, `v2`) |
| `next-web-websocket` | WebSocket server support |
| `next-web-open-api` | OpenAPI / Swagger documentation based on utoipa |
| `next-web-data-redis` | Redis integration, with optional distributed locking |
| `next-web-data-database` | MySQL / PostgreSQL data access and transactions |
| `next-web-mqtt` / `next-web-mq-kafka` / `next-web-mq-rabbitmq` / `next-web-mq-rocketmq` | MQTT and message-queue integrations |
| `next-web-mail` | Mail sending and MIME message construction |
| `next-web-xxl-job` | XXL-JOB executor integration |
| `next-web-state-machine` | State machine modeling and runtime |
| `next-web-retry` | Retry templates and `#[retryable]` |
| `next-web-resilience` | Circuit breakers, rate limiters, bulkheads, retries and time limiters |
| `next-web-actuator` | Health checks, environment information, thread and system metrics |
| `next-web-gateway` | Gateway capabilities based on Pingora |
| `next-web-ai` | AI / DeepSeek model integrations |
| `next-web-document` | Excel, CSV, PDF and other document parsing and generation |
| `next-web-id-generator` | Identifier generation |
| `next-web-cloud` | Cloud integrations, including Jingyue |
| `next-web-pay-alipay` / `next-web-pay-wechatpay` / `next-web-wechat` / `next-web-sms` | Payment, WeChat and SMS integrations |

## Feature Flags

`next-web` enables `decrypt-properties` by default. Everything else is opt-in:

| Feature | Description |
| --- | --- |
| `full` | Scheduling, web security, WebSocket, retry, i18n, thread pool, OpenAPI, trace log, and configuration decryption |
| `tls-rustls` | TLS based on rustls |
| `enable-web-security` | Installs the layer that runs the `HttpFilter`s registered in the application context; the security support itself lives in `next-web-security` |
| `enable-websocket` | WebSocket support |
| `enable-scheduling` | Scheduled tasks |
| `enable-retry` | Retry support |
| `enable-resilience` | Resilience integration with auto-configuration |
| `enable-i18n` | Internationalization |
| `enable-open-api` | OpenAPI / Swagger documentation |
| `enable-prometheus` | Prometheus metrics |
| `enable-state-machine` | State machine support |
| `enable-thread-pool` | Thread pool support |
| `embed-resources` | Embed resources into the binary |
| `embed-resources-debug` | Embed resources in debug builds too |
| `digester` | Digest algorithms (`md5`, `sha1`, `sha2`) |
| `decrypt-properties` | Configuration decryption (enabled by default) |
| `trace-log` | Trace-level logging of `next-web-core` |

## Security

`next-web-security` carries two complete, mutually exclusive trees:

| Tree | Style | Default |
| --- | --- | --- |
| `v1` | Spring Security style: `HttpSecurity`, configurers, the security context | yes |
| `v2` | Apache Shiro style: security manager, realms, subjects, sessions, filter chain | `--no-default-features --features v2-web` |

A chain is declared by a configuration provider that receives the `HttpSecurity` the framework
contributed and returns the chain:

```rust
use std::sync::Arc;

use next_web::macros::autoconfigure::configuration;
use next_web_security::{
    config::{
        security_builder::SecurityBuilder,
        web::{HttpSecurityBuilder, builders::HttpSecurity},
    },
    web::security_filter_chain::SecurityFilterChain,
};

struct SecurityConfiguration;

#[configuration]
impl SecurityConfiguration {
    #[provider]
    fn security_filter_chain(
        http_security: &mut HttpSecurity,
    ) -> Arc<dyn SecurityFilterChain> {
        http_security
            .form_login(|_| {})
            .authorize_http_requests(|requests| {
                requests.any_request().authenticated();
            });

        Arc::new(http_security.build())
    }
}
```

The parameter has to be named `http_security`: a `&mut` parameter is resolved by the camelCase
name of the parameter, and the HTTP security is registered as `httpSecurity`.

See [`next-web-security/README.md`](next-web-security/README.md) for the full guide, and
[`src/v2/README.md`](next-web-security/src/v2/README.md) for the Shiro-style tree.

## Examples

The `examples` crate contains runnable applications. Most need no feature flag; the security and
OAuth 2.0 examples do.

| Example | Command | Description |
| --- | --- | --- |
| Basic application | `cargo run -p next-web-examples --bin application` | Routing, singletons and application structure |
| Configuration properties | `cargo run -p next-web-examples --bin properties` | `#[configuration_properties]` and binding |
| Auto-configuration | `cargo run -p next-web-examples --bin auto_configuration` | `AutoConfiguration` and conditional wiring |
| Application events | `cargo run -p next-web-examples --bin application_event` | Event listeners and publishing |
| Background services | `cargo run -p next-web-examples --bin background_service` | Long-running services beside the server |
| Scheduling | `cargo run -p next-web-examples --bin scheduled` | `#[scheduled]` and task registration |
| Validation | `cargo run -p next-web-examples --bin vaild` | `Data`, `Validated` and validators |
| Desensitization | `cargo run -p next-web-examples --bin desensitize` | `#[desensitize]` |
| Internationalization | `cargo run -p next-web-examples --bin i18n` | `MessageSource` and localized messages |
| Singletons | `cargo run -p next-web-examples --bin singleton` | Registration and resolution |
| Security (`v1`) | `cargo run -p next-web-examples --bin web_security --features v1` | Pre-authenticated requests, header-driven |
| Security (`v2`) | `cargo run -p next-web-examples --bin web_security --features v2` | Realms, subjects and the filter chain |
| OAuth 2.0 | `cargo run -p next-web-examples --bin oauth2_client --features v1,oauth2` | Client, resource server and authorization server examples |
| WebSocket | `cargo run -p next-web-examples --bin ws` | Registering WebSocket handlers |
| Redis | `cargo run -p next-web-examples --bin redis` | Redis templates and listeners |
| Database | `cargo run -p next-web-examples --bin database` | Database services and transactions |
| Retry | `cargo run -p next-web-examples --bin retry` | Retry templates and `#[retryable]` |
| Resilience | `cargo run -p next-web-examples --bin resilience` | Circuit breakers and rate limiters |
| State machine | `cargo run -p next-web-examples --bin state_machine` | State machine configuration and runtime |
| OpenAPI | `cargo run -p next-web-examples --bin open_api` | API documentation generation |
| Mail | `cargo run -p next-web-examples --bin mail` | Mail sending and MIME messages |
| MQTT | `cargo run -p next-web-examples --bin mqtt` | MQTT publish and subscribe |
| XXL-JOB | `cargo run -p next-web-examples --bin xxl_job` | Executor registration |
| AI | `cargo run -p next-web-examples --bin ai` | DeepSeek chat integration |
| Streaming | `cargo run -p next-web-examples --bin stream` | Streaming responses |
| Templates | `cargo run -p next-web-examples --bin template` | Template rendering |

More examples — payments, WeChat, SMS, Redis locks, retry metrics, state machine variants and
others — are in the `examples/` directory.

## Gateway

`next-web-gateway` is a Spring Cloud Gateway equivalent built on Pingora. Routes, predicates and
filters are declared in YAML, with a validating configuration loader, a static load balancer,
circuit breaking, rate limiting, an in-process response cache, structured access logs and Prometheus
metrics.

```bash
cargo run -p next-web-gateway -- --check --config next-web-gateway/application.yaml
cargo run -p next-web-gateway -- --config next-web-gateway/application.yaml
```

See [`next-web-gateway/README.md`](next-web-gateway/README.md) for the configuration reference, the
predicate and filter tables, the admin endpoints and the differences from Spring Cloud Gateway.

## Status and Feedback

The project is in the `0.x` stage and its APIs are still evolving. Use
[Issues](https://github.com/yuenxillar/next-web/issues) to report problems, suggest use cases or
contribute.

## License

Licensed under MIT OR Apache-2.0. See [LICENSE-MIT](LICENSE-MIT) and
[LICENSE-APACHE](LICENSE-APACHE) for details.
