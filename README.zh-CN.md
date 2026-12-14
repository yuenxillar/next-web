[English](README.md) | 简体中文

# Next Web

> Build web applications with joy and simplicity.

[![Crates.io](https://img.shields.io/crates/v/next-web.svg)](https://crates.io/crates/next-web)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#许可证)

Next Web 是一个基于 Tokio 与 Axum 的 Rust Web 应用框架。它借鉴 Spring 应用的组织方式——应用上下文、
单例、配置属性、自动配置、生命周期、事件与定时任务——再用过程宏把这些能力带进 Rust，让一个持续生长的
服务保持结构清晰，而不是逐渐堆成一堆 handler。

它回答两个问题：路由怎么写，以及一个以后要接入安全、数据访问、消息、API 文档与可观测性的应用该
怎么组织。可以先从很小的 HTTP 服务开始，需要时再逐步加上其余能力。

## 核心能力

- **宏驱动开发**：路由、依赖注入、配置属性、定时任务、重试与校验都用过程宏声明。
- **应用上下文与单例**：`ApplicationContext` 管理应用组件，`#[singleton]`、`#[configuration]` 与
  `#[provider]` 让装配关系清晰可见。
- **配置与环境变量**：支持 YAML / properties 文件、Profile、类型化配置绑定，以及
  `${property:default}` / `#{ENV_VAR:default}` 占位符。
- **自动配置**：用 `AutoConfiguration` 与 `#[auto_configuration]` 组织 starter 与应用级配置，
  按声明的顺序执行，并且只在条件成立时生效。
- **生命周期、事件与后台服务**：`Application` trait 提供启动与关闭钩子、应用事件，以及和 Web 服务器
  并行运行的长驻服务。
- **模块化**：框架、上下文、宏与各项集成分属独立 crate，按 feature 启用。
- **面向真实服务**：Redis、数据库、MQTT、消息队列、邮件、WebSocket、OpenAPI、安全、定时任务、
  XXL-JOB、基于 Pingora 的网关等。
- **成熟的运行时**：底层是 Tokio 与 Axum，Windows 默认使用 mimalloc，Linux 默认使用 jemalloc。

## 环境要求

- Rust `1.98.1` 或更新版本（工作区使用 edition 2024）
- Cargo

## 快速开始

```toml
[dependencies]
next-web = "0.2.4"
tokio = { version = "1.54.1", features = ["macros", "rt-multi-thread"] }
```

需要一次启用大部分可选能力时，可以使用 `full` feature：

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

默认监听 `11000` 端口，可用 `next.server.address` 与 `next.server.port` 调整。

## 应用模型

| 组成 | 作用 |
| --- | --- |
| `Application` | 应用类型：路由、后台服务、启动与关闭钩子 |
| `#[get_mapping]`、`#[post_mapping]` 等 | 声明 handler 及其响应的路由 |
| `#[singleton]` | 把组件注册进应用上下文 |
| `#[configuration]` + `#[provider]` | 在自动配置之前，由配置类贡献组件 |
| `#[auto_configuration]` | 以条件和顺序组织 starter 风格的配置 |
| `#[configuration_properties]` | 把结构体绑定到环境中的某个前缀 |
| `#[scheduled]` | 按计划执行方法 |
| `#[retryable]` | 按声明的策略重试方法 |
| `#[desensitize]` | 序列化时对敏感字段脱敏 |

配置（configuration）在自动配置（auto-configuration）**之前**执行，应用因此可以贡献 starter
所依赖的状态。自动配置只在条件成立时执行，`before` / `after` 名称可以进一步约束两者的顺序。

## 配置与环境变量

框架默认加载 `application.yaml`、`application.yml` 或 `application.properties`，并支持 Profile。
配置来源可通过 `next.config.location`、`next.config.additional_location` 与 `next.config.import`
调整。

```yaml
next:
  server:
    address: 0.0.0.0
    port: 11000
```

配置值支持两类占位符：

- `${property:default}`：读取配置属性，例如 `${next.application.name:demo}`。
- `#{ENV_VAR:default}`：读取进程环境变量，例如 `#{DATABASE_URL:jdbc:mysql://localhost:3306/default}`。
  第一个冒号之后是默认值；既没有默认值、环境变量又不存在时，绑定会返回明确的错误。

在 YAML 中，以 `#` 开头的值需要加引号：

```yaml
next:
  datasource:
    url: "#{DATABASE_URL:jdbc:mysql://localhost:3306/default}"
```

## 功能模块

工作区把框架自身与各项集成分开维护：

| Crate | 说明 |
| --- | --- |
| `next-web` | 应用入口、Web 服务器、配置加载、生命周期、事件、自动配置与诊断 |
| `next-web-core` | 环境与配置绑定、HTTP 抽象、过滤器、指标、消息与通用工具 |
| `next-web-context` | `ApplicationContext`、单例、`MessageSource`、属性源与占位符 |
| `next-web-singletons` | 单例注册、创建与依赖解析 |
| `next-web-macros` | 路由、依赖注入、配置属性、定时任务、重试、脱敏与安全守卫宏 |
| `next-web-util` / `next-web-utils` | 占位符解析，以及 cron、加密、日期、文件、HTML、图片与 IO 辅助 |
| `next-web-security` | 安全：认证、授权、会话，以及两棵互斥的树（`v1`、`v2`） |
| `next-web-websocket` | WebSocket 服务端支持 |
| `next-web-open-api` | 基于 utoipa 的 OpenAPI / Swagger 文档 |
| `next-web-data-redis` | Redis 集成，可选分布式锁 |
| `next-web-data-database` | MySQL / PostgreSQL 数据访问与事务 |
| `next-web-mqtt` / `next-web-mq-kafka` / `next-web-mq-rabbitmq` / `next-web-mq-rocketmq` | MQTT 与消息队列集成 |
| `next-web-mail` | 邮件发送与 MIME 消息构建 |
| `next-web-xxl-job` | XXL-JOB 执行器集成 |
| `next-web-state-machine` | 状态机建模与运行 |
| `next-web-retry` | 重试模板与 `#[retryable]` |
| `next-web-resilience` | 熔断、限流、隔离、重试与超时控制 |
| `next-web-actuator` | 健康检查、环境信息、线程与系统指标 |
| `next-web-gateway` | 基于 Pingora 的网关能力 |
| `next-web-ai` | AI / DeepSeek 等模型集成 |
| `next-web-document` | Excel、CSV、PDF 等文档解析与生成 |
| `next-web-id-generator` | 标识生成 |
| `next-web-cloud` | 云服务集成，含 Jingyue |
| `next-web-pay-alipay` / `next-web-pay-wechatpay` / `next-web-wechat` / `next-web-sms` | 支付、微信与短信集成 |

## Feature 标志

`next-web` 默认启用 `decrypt-properties`，其他能力按需开启：

| Feature | 说明 |
| --- | --- |
| `full` | 定时任务、Web 安全、WebSocket、重试、国际化、线程池、OpenAPI、trace 日志与配置解密 |
| `tls-rustls` | 基于 rustls 的 TLS |
| `enable-web-security` | 安装运行应用上下文中 `HttpFilter` 的层；安全能力本身在 `next-web-security` |
| `enable-websocket` | WebSocket 支持 |
| `enable-scheduling` | 定时任务 |
| `enable-retry` | 重试 |
| `enable-resilience` | 带自动配置的韧性集成 |
| `enable-i18n` | 国际化 |
| `enable-open-api` | OpenAPI / Swagger 文档 |
| `enable-prometheus` | Prometheus 指标 |
| `enable-state-machine` | 状态机 |
| `enable-thread-pool` | 线程池 |
| `embed-resources` | 将资源嵌入二进制 |
| `embed-resources-debug` | 调试构建也嵌入资源 |
| `digester` | 摘要算法（`md5`、`sha1`、`sha2`） |
| `decrypt-properties` | 配置解密（默认启用） |
| `trace-log` | `next-web-core` 的 trace 级日志 |

## 安全

`next-web-security` 包含两棵完整且互斥的树：

| 树 | 风格 | 默认 |
| --- | --- | --- |
| `v1` | Spring Security 风格：`HttpSecurity`、configurer、安全上下文 | 是 |
| `v2` | Apache Shiro 风格：安全管理器、realm、subject、会话、过滤器链 | `--no-default-features --features v2-web` |

过滤器链由一个配置 provider 声明：它接收框架贡献的 `HttpSecurity`，返回链本身。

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

参数必须命名为 `http_security`：`&mut` 参数按参数名的 camelCase 解析，而 HTTP security 的注册名是
`httpSecurity`。

完整指南见 [`next-web-security/README.md`](next-web-security/README.md)，Shiro 风格的树见
[`src/v2/README.md`](next-web-security/src/v2/README.md)。

## 运行示例

`examples` crate 提供一组可直接运行的应用。大多数示例不需要额外 feature，安全与 OAuth 2.0 示例需要。

| 示例 | 命令 | 说明 |
| --- | --- | --- |
| 基础应用 | `cargo run -p next-web-examples --bin application` | 路由、单例与应用结构 |
| 配置属性 | `cargo run -p next-web-examples --bin properties` | `#[configuration_properties]` 与绑定 |
| 自动配置 | `cargo run -p next-web-examples --bin auto_configuration` | `AutoConfiguration` 与条件装配 |
| 应用事件 | `cargo run -p next-web-examples --bin application_event` | 事件监听与发布 |
| 后台服务 | `cargo run -p next-web-examples --bin background_service` | 与服务器并行运行的长驻服务 |
| 定时任务 | `cargo run -p next-web-examples --bin scheduled` | `#[scheduled]` 与任务注册 |
| 参数校验 | `cargo run -p next-web-examples --bin vaild` | `Data`、`Validated` 与校验器 |
| 脱敏 | `cargo run -p next-web-examples --bin desensitize` | `#[desensitize]` |
| 国际化 | `cargo run -p next-web-examples --bin i18n` | `MessageSource` 与多语言消息 |
| 单例 | `cargo run -p next-web-examples --bin singleton` | 注册与解析 |
| 安全（`v1`） | `cargo run -p next-web-examples --bin web_security --features v1` | 预认证请求，由请求头驱动 |
| 安全（`v2`） | `cargo run -p next-web-examples --bin web_security --features v2` | realm、subject 与过滤器链 |
| OAuth 2.0 | `cargo run -p next-web-examples --bin oauth2_client --features v1,oauth2` | 客户端、资源服务器与授权服务器示例 |
| WebSocket | `cargo run -p next-web-examples --bin ws` | 注册 WebSocket 处理器 |
| Redis | `cargo run -p next-web-examples --bin redis` | Redis 模板与监听 |
| 数据库 | `cargo run -p next-web-examples --bin database` | 数据库服务与事务 |
| 重试 | `cargo run -p next-web-examples --bin retry` | 重试模板与 `#[retryable]` |
| 韧性 | `cargo run -p next-web-examples --bin resilience` | 熔断与限流 |
| 状态机 | `cargo run -p next-web-examples --bin state_machine` | 状态机配置与运行 |
| OpenAPI | `cargo run -p next-web-examples --bin open_api` | API 文档生成 |
| 邮件 | `cargo run -p next-web-examples --bin mail` | 邮件发送与 MIME 消息 |
| MQTT | `cargo run -p next-web-examples --bin mqtt` | MQTT 发布与订阅 |
| XXL-JOB | `cargo run -p next-web-examples --bin xxl_job` | 执行器注册 |
| AI | `cargo run -p next-web-examples --bin ai` | DeepSeek 对话集成 |
| 流式响应 | `cargo run -p next-web-examples --bin stream` | 流式响应 |
| 模板 | `cargo run -p next-web-examples --bin template` | 模板渲染 |

更多示例（支付、微信、短信、Redis 锁、重试指标、状态机变体等）见 `examples/` 目录。

## 网关

`next-web-gateway` 是基于 Pingora 的 Spring Cloud Gateway 对应物：路由、谓词与过滤器全部用 YAML
声明，配有会一次性报出全部问题的配置校验、静态负载均衡、熔断、限流、进程内响应缓存、结构化访问日志
与 Prometheus 指标。

```bash
cargo run -p next-web-gateway -- --check --config next-web-gateway/application.yaml
cargo run -p next-web-gateway -- --config next-web-gateway/application.yaml
```

配置项、谓词与过滤器清单、admin 端点以及与 Spring Cloud Gateway 的差异见
[`next-web-gateway/README.md`](next-web-gateway/README.md)。

## 版本与反馈

项目处于 `0.x` 阶段，API 仍在演进。欢迎通过 [Issues](https://github.com/yuenxillar/next-web/issues)
反馈问题、建议使用场景或参与贡献。

## 许可证

本项目采用 MIT OR Apache-2.0 双许可证，详见 [LICENSE-MIT](LICENSE-MIT) 与
[LICENSE-APACHE](LICENSE-APACHE)。
