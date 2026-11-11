# `v2` 生产加固计划（单进程、无外部中间件）

日期：2026-11-11
范围：`next-web-security` 的 `v2` / `v2-web` 树

## 1. 目标

把 `v2` 从“功能完整、测试通过”推进到“单进程生产可用”。

约束：

- 不引入 Redis、数据库、消息队列、外部缓存等中间件；
- 接受 Shiro 的默认模型：Session 默认保存在进程内，重启后 Session 失效；
- 多副本 Session 共享、分布式限流、分布式授权缓存不在本计划范围内；
- 尽量保持现有公开 API，必须变更的地方提供默认实现或兼容入口。

## 2. 当前判断

已经具备：

- 认证、授权、Realm、Session、过滤器链、CSRF、安全响应头、remember-me；
- Session fixation 防护、URL Session ID 默认关闭、SameSite / HttpOnly；
- v2 / v2-web 单元与集成测试全绿；
- 安全响应头、CSRF、TLS、端到端登录流程都有测试。

距离“默认配置可生产”还差：

1. 自动配置的 Realm 检查会误伤自定义 `WebSecurityManager`；
2. 默认链没有 CSRF；
3. remember-me key 默认是进程级，且没有配置化入口；
4. 没有登录失败限流 / 临时锁定；
5. remember-me 身份不会重新检查账号是否已禁用、锁定或删除；
6. 授权缓存无上限、无 TTL；
7. 密码验证是同步 CPU 操作，登录洪水会占用 Tokio worker；
8. 文档里的 `next.security.required` 与新自动配置行为不一致；
9. `DefaultSecurityManager::ensure_security_manager` 仍是 TODO；
10. 没有登录、锁定、权限拒绝的标准化审计事件。

## 3. 修复项

### P0-1 自动配置的 Realm / Manager 契约

**问题**

Shiro 的 `missingRealm()` 是 `@Bean @ConditionalOnMissingBean(Realm.class)` sentinel：没有 Realm bean 时才创建并抛错。所以 `SecurityAutoConfiguration::missing_realm` **应该保留**。

真正的问题是：

- `WebSecurityAutoConfiguration` 偷偷创建一个空的 `SimpleAccountRealm` fallback，这个 Realm 不是容器里的 Realm bean，语义混乱；
- `missing_realm` 使用 `Vec<SimpleAccountRealm>` + `Vec<Arc<dyn Realm>>` 收集，只覆盖这两种注册方式，自定义 Realm 必须注册成 `Arc<dyn Realm>`；
- 自动配置 manager 可能先于 `missing_realm` 执行，导致错误不是 Shiro 风格的 `NoRealmBeanConfiguredException`。

**改动**

1. **保留** `SecurityAutoConfiguration::missing_realm`，不移除。
2. 删除 `WebSecurityAutoConfiguration` 里的默认 `SimpleAccountRealm` fallback。
3. 调整 `SecurityAutoConfiguration` 的 order，使其早于 `WebSecurityAutoConfiguration`：`missing_realm` 成为启动失败的第一个明确错误，`IniRealm` 也先于 manager 准备。
4. `web_security_manager` 同时接收两种 Realm 注册方式，避免只注册 `SimpleAccountRealm` 时漏掉：
   - `#[autowired(vec)] Vec<Arc<dyn Realm>>`
   - `#[autowired(vec)] Vec<SimpleAccountRealm>`
   - 后者映射成 `Arc<dyn Realm>` 后与前者的结果合并，并按 Realm 名字去重。
5. panic 文案说明：
   - 需要至少一个 `Arc<dyn Realm>` 或 `SimpleAccountRealm`；
   - 或提供 `shiro.ini`；
   - 自定义 `WebSecurityManager` **不能替代** Realm bean，这一点和 Shiro 一致。
6. 更新 `v2_security_required`、`v2_auto_configuration` 测试：
   - 无 Realm、无自定义 manager：启动 panic；
   - 有自定义 manager、无 Realm：启动 panic（与 Shiro 一致）；
   - 有 Realm：正常启动；
   - 只注册 `SimpleAccountRealm`、不注册 `Arc<dyn Realm>`：正常启动。

**涉及文件**

- `src/v2/web/autoconfigure/security_auto_configuration.rs`
- `src/v2/web/autoconfigure/web_security_auto_configuration.rs`
- `next-web/tests/v2_security_required.rs`
- `next-web/tests/v2_auto_configuration.rs`

**验收**

```text
[ ] 自定义 WebSecurityManager + 无 Realm -> 启动失败（Shiro 语义）
[ ] 自定义 WebSecurityManager + 有 Realm -> 启动成功
[ ] 无 WebSecurityManager + 无 Realm -> 启动失败，错误信息可操作
[ ] 自动配置 manager + 一个 Realm -> 启动成功
[ ] shiro.ini 提供 Realm -> 启动成功
```

---

### P0-2 默认链加入 CSRF

**问题**

自动配置默认链是：

```text
/** = authc
```

没有 `csrf`。所有使用默认链的 POST/PUT/DELETE 接口都没有 CSRF 保护。

**改动**

1. `WebSecurityAutoConfiguration::default_filter_chain_definition` 增加环境参数，读取：
   - `next.security.csrf.enabled`，默认 `true`。
2. 默认链改为：

   ```text
   /** = csrf, authc
   ```

3. 当 `next.security.csrf.enabled=false` 时保留 `/** = authc`，供纯 API 应用显式关闭。
4. 保持 `csrf` 对无 Session 请求放行的现有语义，因此登录表单不受影响。
5. 更新自动配置测试，确认默认链包含 `csrf`，GET 请求正常。
6. README 明确：默认链包含 CSRF；纯 API 应用可以关闭，但要自行承担风险。

**涉及文件**

- `src/v2/web/autoconfigure/web_security_auto_configuration.rs`
- `src/v2/web/filter/csrf_filter.rs`（仅测试，不改变语义）
- `next-web/tests/v2_auto_configuration*.rs`
- `src/v2/README.md`

**验收**

```text
[ ] 默认自动配置的 /** 链包含 csrf
[ ] GET 请求不需要 token
[ ] 带 Session 的 POST 缺少 token 时被拒绝
[ ] next.security.csrf.enabled=false 时恢复旧行为
```

---

### P0-3 remember-me key 配置化

**问题**

`CookieRememberMeManager::default()` 使用进程级随机 key：

- 重启后旧 cookie 失效；
- 进程内多实例不能互认；
- 生产过程没有显式配置入口。

用户已确认：单进程、重启失效可以接受。因此本项不引入外部密钥服务，只做配置化和显式失败。

**改动**

1. `remember_me_manager` provider 读取：
   - `next.security.remember_me_manager.key`：64 位十六进制或 Base64 的 32 字节 key；
   - `next.security.remember_me_manager.require_stable_key`：默认 `false`。
2. key 存在时使用 `CookieRememberMeManager::new(key)`，再设置 cookie template。
3. key 不存在且 `require_stable_key=true` 时启动失败，错误信息说明如何生成 key。
4. key 不存在且允许进程级 key 时，保留现有默认行为和 warning。
5. 校验 key 长度必须为 32 字节，非法配置启动失败。
6. remember-me cookie 的 `Secure`、`SameSite` 继续由现有 cookie template 配置控制。

**配置示例**

```properties
next.security.remember_me_manager.require_stable_key = true
next.security.remember_me_manager.key = <64 hex chars or base64 32 bytes>
```

**涉及文件**

- `src/v2/web/autoconfigure/web_security_auto_configuration.rs`
- `src/v2/web/mgt/cookie_remember_me_manager.rs`（测试）
- `src/v2/core/mgt/default_remember_me_manager.rs`（测试）

**验收**

```text
[ ] 合法 hex key -> 启动成功，cookie 可跨进程配置复用
[ ] 合法 base64 key -> 启动成功
[ ] 非法长度 key -> 启动失败
[ ] require_stable_key=true 且无 key -> 启动失败
[ ] 默认配置行为不变，仍有进程级 key warning
```

---

### P0-4 登录失败限流 / 临时锁定（进程内）

**目标**

不依赖 Redis，在单进程内阻止暴力破解和登录 CPU 洪水。

**改动**

1. 新增 `core/authc/login_attempt` 模块：
   - `LoginAttemptPolicy`
     - `max_failures`，默认 5；
     - `window`，默认 15 分钟；
     - `lockout`，默认 15 分钟；
     - `max_tracked_keys`，默认 10_000，防止攻击者制造无限 key。
   - `LoginAttemptTracker`
     - key = 规范化用户名（可选拼接客户端 IP）；
     - `check(key) -> Result<(), Locked>`
     - `record_failure(key)`
     - `record_success(key)`
     - 过期条目在访问时清理，达到上限时淘汰最旧条目。
   - 全部使用进程内并发容器，不引入新中间件。
2. `FormAuthenticationFilter` 增加 `set_login_attempt_tracker`。
   - 登录提交前检查 key；
   - 锁定则设置登录失败属性并回到登录页，不再调用 Realm；
   - 登录失败记录失败；
   - 登录成功清理失败记录。
3. `FilterProxyConfigure` 增加：
   - `set_login_attempt_tracker`；
   - 在 `create_filter_chain_manager` 里把 tracker 注入 `authc` 的 `FormAuthenticationFilter`。
4. `WebFilterAutoConfiguration` 读取：
   - `next.security.login_attempt.max_failures`
   - `next.security.login_attempt.window_seconds`
   - `next.security.login_attempt.lockout_seconds`
   - `next.security.login_attempt.max_tracked`
5. 不改变 `SimpleAccount` 的账户状态语义；临时锁定由 tracker 负责，不等同于永久 `locked`。

**说明**

- 单进程有效；重启后清零；
- 多副本不共享，符合本计划约束；
- 不影响 Basic/Bearer 认证，只作用于表单登录。

**涉及文件**

- 新增：`src/v2/core/authc/login_attempt.rs`
- `src/v2/web/filter/authc/form_authentication_filter.rs`
- `src/v2/web/filter_proxy_configure.rs`
- `src/v2/web/autoconfigure/web_filter_auto_configuration.rs`
- `next-web/tests/v2_login.rs`

**验收**

```text
[ ] 连续失败达到阈值后，正确密码也被临时拒绝
[ ] 锁定时间过后恢复正常
[ ] 成功登录会清空失败计数
[ ] 大量不同用户名不会导致 tracker 无界增长
[ ] Basic / Bearer 认证不受影响
```

---

### P0-5 remember-me 身份重新校验

**问题**

remember-me cookie 解密后直接建立 subject，没有确认账号是否仍然存在、启用、未锁定。

**改动**

1. 给 `Realm` 增加对象安全方法，带默认实现：

   ```rust
   fn is_principal_active(&self, principals: &dyn PrincipalCollection) -> bool {
       true
   }
   ```

2. `SimpleAccountRealm` 实现：
   - 按 primary principal 查账号；
   - 账号不存在 -> `false`；
   - `disabled` / `locked` / `credentials_expired` -> `false`；
   - 否则 `true`。
3. `DefaultSecurityManager::resolve_principals`：
   - 从 remember-me 得到 principals 后，调用各 Realm 的 `is_principal_active`；
   - 任一匹配 Realm 明确返回 `false` 时拒绝该 remembered identity；
   - 记录 warning，不建立 subject。
4. `Arc<dyn Realm>`、`IniRealm`、`WebRealm` 转发该调用。
5. 不改变普通 Session 身份的现有行为；本项只处理 remember-me。

**说明**

- 自定义 Realm 默认返回 `true`，保持兼容；
- 需要强校验的自定义 Realm 覆盖该方法；
- 账号被删除/禁用后，不再接受旧 remember-me cookie。

**涉及文件**

- `src/v2/core/realm/mod.rs`
- `src/v2/core/realm/simple_account_realm.rs`
- `src/v2/core/realm/ini_realm.rs`
- `src/v2/core/mgt/default_security_manager.rs`
- `src/v2/web/mgt/default_web_security_manager.rs`
- `next-web/tests/v2_web_security.rs`

**验收**

```text
[ ] 正常账号的 remember-me 仍然可用
[ ] 删除账号后 remember-me 失效
[ ] 禁用账号后 remember-me 失效
[ ] 锁定账号后 remember-me 失效
[ ] 自定义 Realm 不实现新方法时行为不变
```

---

### P0-6 文档与自动配置行为对齐

**问题**

README 仍然描述：

- `next.security.required=true`；
- 无配置只 warning、不安装 filter。

新自动配置已经改成：

- 没有 Realm 启动失败；
- 默认安装过滤器和默认链。

**改动**

1. 删除 `next.security.required` 文档。
2. 写明新的启动契约：
   - 提供 Realm；
   - 或提供自定义 `webSecurityManager`；
   - 或提供 `shiro.ini`。
3. 更新默认链说明，加入 `csrf`。
4. 更新 remember-me key 配置说明。
5. 更新单进程 Session 语义：重启失效，这是默认模型。
6. 在 README 的“生产检查”中列出 P0-2/P0-3/P0-4/P0-5。

**涉及文件**

- `src/v2/README.md`
- `next-web-security/README.md`（如果引用了旧行为）

---

### P1-1 授权缓存有界化

**问题**

`AuthorizingRealm` 的授权缓存是本地 `DashMap`，没有上限和 TTL；大量不同 principal 时内存持续增长。

**改动**

1. 给 `CachingRealm` / `AuthorizingRealm` 增加缓存策略：
   - `max_entries`，默认 10_000；
   - `ttl`，默认 10 分钟；
   - 可在 `SimpleAccountRealm` / 自定义 Realm 配置。
2. 写入时淘汰最旧条目；
3. 读取时清理过期条目；
4. 保留 `set_caching_enabled(false)` 作为完全关闭缓存的入口。
5. 不引入外部缓存依赖。

**验收**

```text
[ ] 超过上限后条目数不会无限增长
[ ] TTL 到期后重新读取 Realm
[ ] 关闭缓存后不保留授权条目
```

---

### P1-2 密码验证的 CPU 隔离

**问题**

`bcrypt::verify` 和 `DefaultPasswordService` 的 500k 次 SHA-512 都是同步 CPU 操作，可能阻塞 Tokio worker。

**改动（不改变现有同步 trait 的前提下）**

1. 为 `BcryptCredentialsMatcher` 增加可配置 cost 上限，拒绝异常高 cost 的存储值，避免单次验证过慢。
2. 在表单登录路径上使用 P0-4 的限流器限制并发登录尝试。
3. 评估并实现异步 matcher 适配：
   - 新增 `AsyncCredentialsMatcher` 或
   - 在 `ModularRealmAuthenticator` 中把 matcher 调用放入 `spawn_blocking`。
4. 如果引入异步 trait，必须提供同步 matcher 的适配器，保持现有实现可用。

**验收**

```text
[ ] 高 cost 的 BCrypt 不会无限拖慢 worker
[ ] 并发登录受限流器约束
[ ] 现有 CredentialsMatcher 实现仍然可用
```

---

### P1-3 审计事件

新增结构化 tracing 事件，不依赖外部系统：

- `security.login.success`：用户名、realm；
- `security.login.failure`：用户名、错误类别（不记录密码）；
- `security.login.locked`：用户名、锁定截止时间；
- `security.authorization.denied`：principal、权限/角色；
- `security.remember_me.rejected`：原因（账号不存在/禁用/锁定）；
- `security.session.created` / `security.session.stopped`（可选 debug）。

要求：

- 不记录密码、token、cookie、完整密钥；
- 用户名可按配置脱敏；
- 事件字段使用稳定名称，便于日志系统聚合。

---

### P1-4 其他完整性修复

1. 实现或删除 `DefaultSecurityManager::ensure_security_manager` 的 TODO。
2. 为 `FilterProxyConfigure` 的 ANT 风格路径匹配补测试，确认 `/**`、`/admin/**`、精确路径的行为。
3. 为 `SimpleAccount::concurrent_login_limit` 明确语义：
   - 要么在 Session 创建时执行；
   - 要么标记为未实现并移除，避免误导。
4. 自定义 principal 类型的 remember-me 序列化：文档标明只支持字符串 principal，或提供自定义 codec 扩展点。
5. 为 `DefaultCacheManager` 增加容量/TTL 配置，或明确它只用于初始化快照。

---

## 4. 实施顺序

### Phase 1：启动契约和默认安全（P0-1、P0-2、P0-3、P0-6）

- 修自动配置 Realm 检查；
- 默认链加 CSRF；
- remember-me key 配置化；
- 文档同步。

完成后可以先得到一个“默认配置更安全”的版本。

### Phase 2：登录与 remember-me（P0-4、P0-5）

- 进程内登录限流；
- remember-me 账号状态复查；
- 补集成测试。

### Phase 3：资源边界（P1-1、P1-2）

- 授权缓存上限/TTL；
- BCrypt cost 和并发保护；
- 补压力/边界测试。

### Phase 4：可观测性和完整性（P1-3、P1-4）

- 审计事件；
- TODO 清理；
- 路径匹配测试；
- 文档收尾。

## 5. 验收命令

```bash
cargo test -p next-web-security --no-default-features --features v2
cargo test -p next-web-security --no-default-features --features v2-web
cargo test -p next-web --test v2_auto_configuration
cargo test -p next-web --test v2_auto_configuration_web
cargo test -p next-web --test v2_security_required
cargo test -p next-web --test v2_web_security
cargo test -p next-web --test v2_web_security_tls --features tls-rustls
cargo test -p next-web-examples --bin web_security
cargo test -p next-web-examples --bin web_security --no-default-features --features v1
cargo check --workspace --all-targets
```

不把 Redis 测试作为本计划的验收条件；Redis 代码保持可选，不阻塞单进程生产。

## 6. 兼容性和风险

- **默认链加 CSRF**：会改变使用自动配置的写请求行为；提供 `next.security.csrf.enabled=false` 逃生口。
- **保留 `missing_realm`**：只删除默认 fallback，并调整 `SecurityAutoConfiguration` 的 order；自定义 manager 仍然需要 Realm，和 Shiro 一致。
- **`Realm::is_principal_active`**：默认实现返回 `true`，自定义 Realm 不会被破坏。
- **remember-me key**：新增配置项，默认行为保持不变；`require_stable_key` 是显式 opt-in。
- **登录限流**：只作用于表单登录，Basic/Bearer 不受影响；进程内状态重启清零。
- **授权缓存上限**：默认值足够高，避免正常应用明显行为变化；可通过配置调整或关闭。
- **不改变 Session 默认存储**：单进程、重启失效仍然是有意行为。

## 7. 不在本计划内

- Redis / 数据库 / 消息队列；
- 多副本 Session 共享；
- 分布式登录限流；
- 分布式授权缓存失效；
- OAuth2 / SAML / WebAuthn / MFA；
- 企业 SSO、多租户；
- 外部审计系统。

如果以后需要多副本，再单独做 Redis Session 和分布式限流计划，不混入本次单进程加固。
