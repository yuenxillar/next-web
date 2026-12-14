use from_attr::FromAttr;
use syn::{Expr, ExprPath, LitStr};

/// The attributes of `#[auto_configuration]`.
///
/// # Attributes
///
/// * `name` - The name the configuration is registered under in the
///   application context. It defaults to the name of the generated type, which
///   is derived from the annotated type and therefore unique.
/// * `order` - The order the configuration is applied in, as an integer. It
///   defaults to `100`, the default of [`Ordered`](next_web_core::Ordered), so
///   a configuration runs after the ones of a lower order and before the ones
///   of a higher order.
/// * `conditional` - The conditions the configuration is applied under. Each
///   names a function that takes `&dyn ApplicationContext` and returns a
///   `bool`, and the configuration is skipped when one of them returns
///   `false`, which is the counterpart of the `#[provider(conditional = ...)]`
///   attribute of the methods.
/// * `before` - The names of the configurations this one is applied before. A
///   configuration is named after its type, so `before = ["RedisAutoConfiguration"]`
///   applies the configuration before the auto-configuration of the Redis
///   starter even when the order it declares is the higher one. A name no
///   configuration of the application provides is ignored, so a configuration
///   may name one an application does not use.
/// * `after` - The names of the configurations this one is applied after, which
///   is the counterpart of `before`.
#[derive(FromAttr)]
#[attribute(idents = [_none])]
pub(crate) struct AutoConfigurationAttr {
    pub name: Option<LitStr>,
    pub order: Option<Expr>,
    pub conditional: Vec<ExprPath>,
    pub before: Vec<LitStr>,
    pub after: Vec<LitStr>,
}

/// The attributes of a provider of an auto-configuration.
///
/// # Attributes
///
/// * `name` - The name the instance is registered under. It defaults to the
///   name of the method in camel case, so that `fn application_event_publisher()`
///   provides `applicationEventPublisher`.
/// * `conditional` - The conditions the provider is created under. Each names a
///   function that takes `&dyn ApplicationContext` and returns a `bool`, and
///   the instance is not created when one of them returns `false`. The special
///   condition `missing_self` instead asks whether the instance the method returns
///   is already registered under its name: the provider runs only while it is
/// * `order` - The order the provider is created in, as an integer. It defaults
///   to `100`, so a provider runs after the ones of a lower order and before
///   the ones of a higher order.
#[derive(FromAttr)]
#[attribute(idents = [provider])]
pub(crate) struct ProviderAttr {
    pub name: Option<LitStr>,
    pub conditional: Vec<ExprPath>,
    pub order: Option<Expr>,
}

/// The attributes of an `#[init]` method of a `#[configuration]`.
///
/// An initializer is a method of the configuration that runs without
/// registering the value it computes; it resolves its parameters from the
/// context and does not return a value.
///
/// # Attributes
///
/// * `conditional` - The conditions the initializer runs under. Each names a
///   function that takes `&dyn ApplicationContext` and returns a `bool`, and
///   the initializer is skipped when one of them returns `false`.
/// * `order` - The order the initializer runs in, as an integer. It defaults to
///   `100`, so an initializer runs next to the providers and the initializers of
///   the same order, in the order they are declared in.
#[derive(FromAttr)]
#[attribute(idents = [init])]
pub(crate) struct InitAttr {
    pub conditional: Vec<ExprPath>,
    pub order: Option<Expr>,
}

/// The attributes of `#[conditional_on_property]`.
///
/// # Attributes
///
/// * `name` - The name of the property the provider is conditioned on.
/// * `having_value` - The value the property has to hold for the provider to be
///   created. The value of the property is compared as the text the environment
///   resolves for it.
#[derive(FromAttr)]
#[attribute(idents = [conditional_on_property])]
pub(crate) struct ConditionalOnPropertyAttr {
    pub name: LitStr,
    pub having_value: LitStr,
}

/// The attributes of `#[autowired]` of a parameter.
///
/// # Attributes
///
/// * `name` - The name the parameter is resolved under. It defaults to the name
///   of the parameter in camel case, so that `security_properties` resolves
///   `securityProperties`.
/// * `option` - Whether the parameter is an `Option<T>` that is `None` when no
///   instance is registered under its name.
/// * `default` - Whether the parameter falls back to `Default::default()` when
///   no instance is registered under its name.
/// * `vec` - Whether the parameter is a `Vec<T>` that collects every instance
///   of `T`.
/// * `map` - Whether the parameter is a `HashMap<String, T>` or a
///   `BTreeMap<String, T>` that names every instance of `T`.
#[derive(Default, FromAttr)]
#[attribute(idents = [autowired])]
pub(crate) struct AutowiredAttr {
    #[attribute(conflicts = [vec, map])]
    pub name: Option<LitStr>,
    #[attribute(conflicts = [default, vec, map])]
    pub option: bool,
    #[attribute(conflicts = [option, vec, map])]
    pub default: Option<bool>,
    #[attribute(conflicts = [name, option, default, map])]
    pub vec: bool,
    #[attribute(conflicts = [name, option, default, vec])]
    pub map: bool,
}

impl std::fmt::Debug for ProviderAttr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderAttr")
            .field("name", &self.name)
            .field("conditional", &self.conditional)
            .field("order", &self.order)
            .finish()
    }
}
