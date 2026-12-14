# `v2` 三项关键修复实施计划

日期：2026-11-11

范围：

1. 默认链加入 CSRF；
2. remember-me 身份重新校验；
3. 自动配置 Realm / Manager 契约修复。

约束：

- 不引入 Redis、数据库、消息队列、外部缓存；
- 接受单进程 Session，重启失效是可接受行为；
- 不改变多副本语义；
- 尽量保持现有 API 兼容。

建议实施顺序：

```text
A. 自动配置 Realm / Manager
B. 默认链 CSRF
C. remember-me 账号状态复查
```

A 先做，因为它会影响启动测试和后续自动配置测试；B 独立；C 改动面最大。

---

# A. 自动配置 Realm / Manager 契约修复

## A1. 目标行为

Shiro 的 `missingRealm()` 语义是：

```java
@Bean
@ConditionalOnMissingBean(Realm.class)
protected Realm missingRealm() {
    throw new NoRealmBeanConfiguredException();
}
```

也就是说：

- 没有 **Realm bean** 时，创建这个 sentinel bean，并在创建时失败；
- 有 Realm bean 时，这个 sentinel bean 不创建；
- 它检查的是 **Realm**，不是 `SecurityManager`。自定义 manager 如果不注册 Realm，Shiro 仍然会失败。

Rust 自动配置应该保持同样的契约：

| 场景 | 期望 |
|---|---|
| 自定义 `Arc<dyn WebSecurityManager>` + 至少一个 Realm | 启动成功，`missing_self` 跳过 autoconfig manager |
| 自定义 `Arc<dyn WebSecurityManager>` + 没有 Realm | 启动失败，和 Shiro 一致 |
| 没有自定义 manager，注册了一个 `Arc<dyn Realm>` | 启动成功，自动创建 manager |
| 没有自定义 manager，只注册了 `SimpleAccountRealm` | 启动成功 |
| 没有自定义 manager，没有任何 Realm | 启动失败，错误信息可操作 |
| 有 `shiro.ini` 提供的 `IniRealm` | 启动成功 |

## A2. 保留 `SecurityAutoConfiguration::missing_realm`

文件：`src/v2/web/autoconfigure/security_auto_configuration.rs`

**不移除** `missing_realm`。它对应 Shiro 的 `@Bean @ConditionalOnMissingBean(Realm.class)` sentinel。

需要修的是它周围的两个问题：

1. `WebSecurityAutoConfiguration` 偷偷创建一个空的 `SimpleAccountRealm`，这个 Realm 不是容器里的 Realm bean，会让 sentinel 的语义混乱；
2. `WebSecurityAutoConfiguration` 的 manager provider 可能先于 `missing_realm` 执行，导致错误来自 `RealmSecurityManager`，而不是 Shiro 风格的 `NoRealmBeanConfiguredException`。

修改：

1. 保留：

   ```rust
   #[provider]
   pub fn missing_realm(
       #[autowired(vec)] realms: Vec<SimpleAccountRealm>,
       #[autowired(vec)] realms2: Vec<Arc<dyn Realm>>,
   ) -> () {
       if realms.is_empty() && realms2.is_empty() {
           panic!("No security realm is configured...");
       }
   }
   ```

2. 调整 `SecurityAutoConfiguration` 的 order，让它在 `WebSecurityAutoConfiguration` 之前执行：
   - 目前是 `i32::MAX - 100`；
   - 改为早于 `WebSecurityAutoConfiguration` 的 `i32::MAX - 200`，例如 `i32::MAX - 300`。
   - 这样 `missing_realm` 成为启动失败的第一个明确错误，`IniRealm` 也会先于 manager 准备。
3. 不添加脆弱的“按实例类型判断”条件；Rust DI 的 provider 定义枚举能力有限，保留 sentinel 的“无 Realm 则 panic、有 Realm 则 no-op”行为即可。
4. 文档写明：自定义 Realm 如果不是 `SimpleAccountRealm`，应注册成 `Arc<dyn Realm>`；否则 sentinel 看不到它。Shiro 的 `@ConditionalOnMissingBean(Realm.class)` 能识别任意 Realm bean，Rust DI 目前只识别这两种注册形式。

## A3. 删除 `WebSecurityAutoConfiguration` 的默认 Realm fallback

文件：`src/v2/web/autoconfigure/web_security_auto_configuration.rs`

删除：

```rust
if realms.is_empty() {
    vec![Arc::new(SimpleAccountRealm::default()) as Arc<dyn Realm>]
}
```

原因：

- 这个 fallback 不是容器里的 Realm bean；
- 它会让 `web_security_manager` 看起来可以在没有 Realm 的情况下启动；
- 但 `missing_realm` 仍然会 panic，行为不一致；
- Shiro 没有这种隐式 fallback。

删除后，没有 Realm 的应用会在 `missing_realm` 处失败，和 Shiro 一致。

## A4. 让 manager 同时收集两种 Realm 注册形式

`web_security_manager` 当前只接收：

```rust
#[autowired(vec)] realms: Vec<Arc<dyn Realm>>,
```

只注册 `SimpleAccountRealm` 的应用会在这里漏掉 Realm。改为：

```rust
#[provider(conditional = [missing_self], order = 200)]
fn web_security_manager(
    #[autowired(vec)] realms: Vec<Arc<dyn Realm>>,
    #[autowired(vec)] simple_realms: Vec<SimpleAccountRealm>,
    authenticator: ModularRealmAuthenticator,
    authorizer: ModularRealmAuthorizer,
    session_manager: DefaultWebSessionManager,
    event_bus: DefaultEventBus,
    #[autowired(option)] cache_manager: Option<DefaultCacheManager>,
    subject_dao: DefaultSubjectDAO,
    subject_factory: DefaultWebSubjectFactory,
    remember_me_manager: CookieRememberMeManager,
) -> Arc<dyn WebSecurityManager>
```

新增合并 helper：

```rust
fn merge_realms(
    realms: Vec<Arc<dyn Realm>>,
    simple_realms: Vec<SimpleAccountRealm>,
) -> Vec<Arc<dyn Realm>> {
    let mut names = realms
        .iter()
        .map(|realm| realm.name().to_string())
        .collect::<HashSet<_>>();

    let mut merged = realms;
    for realm in simple_realms {
        if names.insert(realm.name().to_string()) {
            merged.push(Arc::new(realm));
        }
    }

    merged
}
```

然后：

```rust
let realms = merge_realms(realms, simple_realms);
```

不再有 fallback。`missing_realm` 已经保证至少有一个 Realm；这里保留一个防御性 `assert!(!realms.is_empty())` 也可以，但错误信息应和 sentinel 保持一致。

## A5. 测试

调整 `next-web/tests/v2_security_required.rs`：

1. 无 Realm、无 manager：

   ```rust
   #[tokio::test]
   #[should_panic(expected = "No security realm is configured")]
   async fn no_realm_and_no_custom_manager_stops_startup() { ... }
   ```

2. 自定义 manager、**没有 Realm**：

   ```rust
   #[singleton(name = "webSecurityManager")]
   fn custom_manager() -> Arc<dyn WebSecurityManager> { ... }
   ```

   预期：**启动失败**，与 Shiro 的 `missingRealm` 语义一致。

3. 自定义 manager + 一个 Realm：

   预期：启动成功，`missing_realm` no-op，autoconfig manager 被 `missing_self` 跳过。

4. 只注册 `SimpleAccountRealm`：

   ```rust
   #[singleton]
   fn concrete_realm() -> SimpleAccountRealm { ... }
   ```

   预期：启动成功，自动 manager 收集到该 Realm。

5. 同时注册 `Arc<dyn Realm>` 和同名 `SimpleAccountRealm`：

   预期：按名字去重，不重复认证。

## A6. 验收

```bash
cargo test -p next-web --test v2_auto_configuration
cargo test -p next-web --test v2_auto_configuration_web
cargo test -p next-web --test v2_security_required
```

---

# B. 默认链加入 CSRF

## B1. 目标行为

自动配置的默认链从：

```text
/** = authc
```

改为：

```text
/** = csrf, authc
```

同时保留关闭开关：

```properties
next.security.csrf.enabled = false
```

关闭后恢复：

```text
/** = authc
```

## B2. 修改默认链 provider

文件：`src/v2/web/autoconfigure/web_security_auto_configuration.rs`

当前：

```rust
#[provider(conditional = [missing_self])]
fn default_filter_chain_definition() -> DefaultFilterChainDefinition {
    DefaultFilterChainDefinition::default().add_path_definition("/**", "authc")
}
```

改为：

```rust
#[provider(conditional = [missing_self])]
fn default_filter_chain_definition(
    #[autowired(name = "applicationEnvironment")]
    environment: Arc<dyn ConfigurableEnvironment>,
) -> DefaultFilterChainDefinition {
    let csrf_enabled = environment
        .get_property("next.security.csrf.enabled")
        .and_then(|value| value.parse::<bool>().ok())
        .unwrap_or(true);

    let chain = if csrf_enabled {
        "csrf, authc"
    } else {
        "authc"
    };

    DefaultFilterChainDefinition::default().add_path_definition("/**", chain)
}
```

注意：

- 如果应用自己注册 `DefaultFilterChainDefinition`，`missing_self` 会跳过这个 provider，应用自己的链不受影响；
- `csrf` 对无 Session 请求放行，登录表单不受影响；
- 默认链有 `authc`，所以写请求仍需登录，只是额外要求 CSRF token。

## B3. 测试

### 单元测试

在 `web_security_auto_configuration.rs` 的 `#[cfg(test)]` 中：

- 默认环境：解析出的 `/**` 链等于 `"csrf, authc"`；
- `next.security.csrf.enabled=false`：等于 `"authc"`。

### 集成测试

在 `next-web/tests/v2_auto_configuration.rs`：

1. 启动上下文；
2. 从 context 取 `DefaultFilterChainDefinition`；
3. 断言 `/**` 的链包含 `"csrf"`；
4. 设置 `next.security.csrf.enabled=false` 再启动，断言只包含 `"authc"`。

### 行为测试

在 `next-web/tests/v2_csrf.rs` 已有 CSRF 测试基础上补：

- 默认自动配置下：
  - 登录后带 Session 的 POST，缺少 token -> 403；
  - 带正确 token -> 200；
  - GET -> 不要求 token。

如果测试应用没有 POST 路由，可以加一个最小 `/write` 路由，只用于验证默认链行为。

## B4. 文档

文件：`src/v2/README.md`

更新：

- 默认链说明加入 `csrf`；
- 说明 `next.security.csrf.enabled=false` 的适用场景；
- 说明纯 API 应用、Basic/Bearer 应用的注意事项。

## B5. 风险

- 使用默认链的应用，如果客户端没有获取 CSRF token，写请求会从 200 变成 403；
- 这是预期的安全修复，但必须有 `next.security.csrf.enabled=false` 逃生口；
- 自定义链不受影响，因为 `missing_self` 会跳过默认 provider。

## B6. 验收

```bash
cargo test -p next-web --test v2_auto_configuration
cargo test -p next-web --test v2_csrf
cargo test -p next-web-security --no-default-features --features v2-web
```

---

# C. remember-me 账号状态复查

## C1. 目标行为

remember-me cookie 解密后，不立即接受身份，而是先问 Realm：

- 账号还存在吗？
- 账号被禁用吗？
- 账号被锁定吗？
- 凭据过期了吗？

任一回答“不可用”，就丢弃 remembered identity，按匿名请求继续。

普通 Session 身份不受影响；只处理 remember-me。

## C2. 给 `Realm` 增加默认方法

文件：`src/v2/core/realm/mod.rs`

在 `Realm` trait 中增加：

```rust
/// Returns whether the principals still name an account that may be used.
///
/// The default is `true`, so custom realms keep their current behavior.
/// A realm that can answer the question overrides it.
async fn is_principal_active(
    &self,
    principals: &dyn PrincipalCollection,
) -> bool {
    let _ = principals;
    true
}
```

需要：

- 引入 `PrincipalCollection`；
- `Arc<dyn Realm>` 转发该方法；
- `CoreRealm`、`WebRealm` 转发；
- `IniRealm` 转发到内部的 `SimpleAccountRealm`。

## C3. `SimpleAccountRealm` 实现

文件：`src/v2/core/realm/simple_account_realm.rs`

实现：

```rust
async fn is_principal_active(
    &self,
    principals: &dyn PrincipalCollection,
) -> bool {
    let Some(username) = principals
        .get_primary_principal()
        .and_then(AnyValue::as_str)
    else {
        return false;
    };

    let Some(account) = self.get_account(username) else {
        return false;
    };

    !account.is_disabled()
        && !account.is_locked()
        && !account.are_credentials_expired()
}
```

使用现有公开方法：

- `get_account`
- `is_disabled`
- `is_locked`
- `are_credentials_expired`

## C4. `DefaultSecurityManager` 使用该方法

文件：`src/v2/core/mgt/default_security_manager.rs`

### C4.1 增加 realm 访问 helper

`DefaultSecurityManager` 内部可以通过：

```rust
self.sessions_security_manager
    .get_object()      // Sessions -> Authorizing
    .get_object()      // Authorizing -> Authenticating
    .get_object()      // Authenticating -> RealmSecurityManager
    .get_realms()
```

封装为私有方法：

```rust
fn realms(&self) -> &Vec<R> { ... }
```

如果不想加 helper，也可以在 `resolve_principals` 中直接展开。

### C4.2 增加 remembered identity 检查

```rust
async fn remembered_identity_is_active(
    &self,
    principals: &Arc<dyn PrincipalCollection>,
) -> bool {
    let Some(realm_names) = principals.get_realm_names() else {
        // 没有 realm 名字信息时不强行判断，保持兼容。
        return true;
    };

    for realm in self.realms() {
        if !realm_names.contains(realm.name()) {
            continue;
        }

        if !realm.is_principal_active(principals.as_ref()).await {
            return false;
        }
    }

    true
}
```

### C4.3 修改 `resolve_principals`

当前：

```rust
if let Some(principals) = principals {
    if !principals.is_empty() {
        context.set_principals(principals);
    }
}
```

改为：

```rust
if let Some(principals) = principals {
    if !principals.is_empty() {
        if self
            .remembered_identity_is_active(&principals)
            .await
        {
            context.set_principals(principals);
        } else {
            warn!(
                "Remembered identity was rejected because its account is \
                 no longer active."
            );
        }
    }
}
```

可选增强：

- 在 `resp` 可写时删除 remember-me cookie；
- 第一版先拒绝身份并记录日志，不改 cookie，避免影响现有行为。

## C5. 测试

### 单元测试

`SimpleAccountRealm`：

- 正常账号 -> `true`；
- 删除账号 -> `false`；
- `with_disabled` -> `false`；
- `with_locked` -> `false`；
- `with_credentials_expired` -> `false`；
- 自定义 principal 类型 -> `false` 或明确文档说明。

### `DefaultSecurityManager` 测试

使用一个测试 `Realm` 实现：

```rust
async fn is_principal_active(&self, _: &dyn PrincipalCollection) -> bool {
    self.active.load(Ordering::Relaxed)
}
```

测试：

1. remember-me 返回 principals，`active=true` -> subject 建立，`is_remembered()` / `is_authenticated()` 符合预期；
2. `active=false` -> subject 不被赋予 remembered identity；
3. 普通 Session 身份不调用该检查，行为不变。

### 集成测试

在 `next-web/tests/v2_web_security.rs`：

1. 正常登录并勾选 rememberMe；
2. 只带 rememberMe cookie 请求 `/user` 或角色页面 -> 通过；
3. 把测试 Realm 的账号状态改为禁用/锁定；
4. 再带同一 cookie 请求 -> 不再被当作 remembered 用户；
5. 预期：`user` 链重定向登录，`roles` 链拒绝。

如果测试使用的是不可变的 `SimpleAccountRealm`，可以：

- 用自定义测试 Realm，内部持有 `AtomicBool`；
- 或重建 realm 并替换 manager，但这样不能模拟“cookie 不变、账号状态变化”，推荐自定义 Realm。

## C6. 风险

- `Realm::is_principal_active` 默认 `true`，自定义 Realm 不受影响；
- 只有覆盖该方法的 Realm 才会拒绝 remembered identity；
- `SimpleAccountRealm` 会改变行为：禁用/锁定账号的旧 remember-me 将失效，这是修复目标；
- 该方法在 remember-me 路径调用，不在每个普通请求调用，性能影响有限；
- 如果 Realm 是数据库实现，建议在 `is_principal_active` 中只做轻量状态查询或缓存，避免每个 remember-me 请求都打库。

## C7. 验收

```bash
cargo test -p next-web-security --no-default-features --features v2
cargo test -p next-web-security --no-default-features --features v2-web
cargo test -p next-web --test v2_web_security
```

---

# 实施顺序和提交拆分

建议拆成三个独立提交/变更集：

## 提交 1：自动配置契约

- 删除 `missing_realm`；
- manager provider 合并 Realm；
- 去重；
- 更新测试和文档。

## 提交 2：默认 CSRF

- 默认链加 `csrf`；
- 配置开关；
- 测试和 README。

## 提交 3：remember-me 状态复查

- `Realm::is_principal_active`；
- `SimpleAccountRealm` 实现；
- manager 使用；
- 测试。

这样可以单独回滚任何一项，不会把启动修复、安全默认值和 remember-me 行为混在一个提交里。

---

# 总验收清单

```text
[ ] 自定义 manager + 无 Realm 启动失败（与 Shiro 一致）
[ ] 自定义 manager + 有 Realm 启动成功
[ ] 无 manager + 无 Realm 启动失败且错误信息清晰
[ ] SimpleAccountRealm 直接注册也能被自动 manager 收集
[ ] 默认链包含 csrf
[ ] next.security.csrf.enabled=false 可恢复旧链
[ ] 登录后缺少 CSRF token 的写请求被拒绝
[ ] 正常 remember-me 可用
[ ] 删除账号后 remember-me 失效
[ ] 禁用账号后 remember-me 失效
[ ] 锁定账号后 remember-me 失效
[ ] 普通 Session 身份行为不变
[ ] v2 / v2-web / next-web 测试全绿
```
