//! Integration test of the `#[configuration]` attribute.
//!
//! The test declares a configuration with two providers and an initializer, and
//! applies it to a context, which is what a real application does while it
//! starts.

use std::collections::HashMap;

use next_web::context::DefaultApplicationContext;
use next_web::macros::autoconfigure::configuration;
use next_web_context::ApplicationContextExt;
use next_web_core::config::AutoConfigurationSorter;
use next_web_core::config::Configuration;

/// The registry the initializer of the configuration fills.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registry {
    /// The names the initializer registered.
    pub names: Vec<String>,
}

/// The type the configuration is declared for.
struct TestConfiguration;

/// A configuration with two providers and an initializer that uses them.
#[configuration]
impl TestConfiguration {
    #[provider(name = "registry")]
    fn registry() -> Registry {
        Registry::default()
    }

    #[provider(name = "greeting")]
    fn greeting() -> String {
        String::from("hello")
    }

    #[init]
    fn register(registry: &mut Registry, greeting: String) {
        registry.names.push(greeting);
    }
}

#[tokio::test]
async fn applies_a_configuration_and_runs_its_initializer() {
    let mut context = DefaultApplicationContext::default();
    context.register_auto_providers();

    let configurations = context.resolve_by_type::<Box<dyn Configuration>>();
    let mut configurations =
        AutoConfigurationSorter::sort(configurations).expect("the configurations are orderable");

    for configuration in &mut configurations {
        configuration
            .configure(&mut context)
            .await
            .expect("the configuration is applied");
    }

    let registry = context.get_singleton_with_name::<Registry>("registry");

    assert_eq!(registry.names, vec![String::from("hello")]);
}

/// A configuration whose providers and parameters do not declare any name.
///
/// The name of an instance is then the name of the method or of the parameter
/// in camel case, which is the name the rest of the framework derives from a
/// type, so a provider of `fn application_name()` has to be resolvable as
/// `applicationName`.
#[configuration]
impl NamedConfiguration {
    #[provider]
    fn application_name() -> String {
        String::from("next-web")
    }

    #[provider]
    fn greeting_message(application_name: String) -> String {
        format!("hello {application_name}")
    }
}

/// The type the configuration above is declared for.
struct NamedConfiguration;

#[tokio::test]
async fn derives_the_names_of_providers_and_parameters() {
    let mut context = DefaultApplicationContext::default();
    context.register_auto_providers();

    let configurations = context.resolve_by_type::<Box<dyn Configuration>>();
    let mut configurations =
        AutoConfigurationSorter::sort(configurations).expect("the configurations are orderable");

    for configuration in &mut configurations {
        configuration
            .configure(&mut context)
            .await
            .expect("the configuration is applied");
    }

    // The provider is registered under the name of the method in camel case.
    assert_eq!(
        context
            .get_singleton_with_name::<String>("applicationName")
            .as_str(),
        "next-web"
    );

    // The parameter is resolved under the name of the parameter in camel case,
    // which is the name the provider above registered.
    assert_eq!(
        context
            .get_singleton_with_name::<String>("greetingMessage")
            .as_str(),
        "hello next-web"
    );
}

/// A value a collection parameter of a provider collects.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Item(&'static str);

/// A value the `missing_self` condition protects.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice(&'static str);

/// A value a provider creates only when it is absent.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Standalone;

/// The value the collection provider builds.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Collected {
    optional: Option<u64>,
    items: Vec<Item>,
    named: HashMap<String, Item>,
}

/// A configuration whose provider parameters are collections and whose `self`
/// condition sees the value an earlier provider registered.
struct CollectionConfiguration;

#[configuration]
impl CollectionConfiguration {
    #[provider(name = "first")]
    fn first() -> Item {
        Item("first")
    }

    #[provider(name = "second")]
    fn second() -> Item {
        Item("second")
    }

    #[provider(name = "choice")]
    fn base_choice() -> Choice {
        Choice("base")
    }

    // The value is already registered when this provider runs, so the provider
    // is skipped and the base choice stays.
    #[provider(name = "choice", conditional = [missing_self])]
    fn conditional_choice() -> Choice {
        Choice("conditional")
    }

    // No value is registered under this name, so the provider runs.
    #[provider(name = "standalone", conditional = [missing_self])]
    fn standalone() -> Standalone {
        Standalone
    }

    #[provider(name = "collected")]
    fn collected(
        #[autowired(option)] optional: Option<u64>,
        #[autowired(vec)] items: Vec<Item>,
        #[autowired(map)] named: HashMap<String, Item>,
    ) -> Collected {
        Collected {
            optional,
            items,
            named,
        }
    }

    #[provider(name = "borrowed")]
    fn borrowed(
        #[autowired(option, name = "first")] optional: Option<&Item>,
        #[autowired(vec)] items: Vec<&Item>,
        #[autowired(map)] named: HashMap<String, &Item>,
    ) -> String {
        format!(
            "{}:{}:{}",
            optional.map(|item| item.0).unwrap_or("none"),
            items.len(),
            named.len()
        )
    }
}

#[tokio::test]
async fn resolves_optional_and_collection_parameters_and_skips_a_provided_self() {
    let mut context = DefaultApplicationContext::default();
    context.register_auto_providers();

    let configurations = context.resolve_by_type::<Box<dyn Configuration>>();
    let mut configurations =
        AutoConfigurationSorter::sort(configurations).expect("the configurations are orderable");

    for configuration in &mut configurations {
        configuration
            .configure(&mut context)
            .await
            .expect("the configuration is applied");
    }

    // `conditional = [missing_self]` skipped the second provider of `choice`.
    assert_eq!(
        context.get_singleton_with_name::<Choice>("choice"),
        &Choice("base")
    );
    // With no value under its name, the condition let the provider run.
    assert_eq!(
        context.get_singleton_with_name::<Standalone>("standalone"),
        &Standalone
    );

    let collected = context.get_singleton_with_name::<Collected>("collected");
    assert_eq!(collected.optional, None, "no `u64` provider exists");

    let mut items = collected
        .items
        .iter()
        .map(|item| item.0)
        .collect::<Vec<_>>();
    items.sort();
    assert_eq!(items, vec!["first", "second"]);

    assert_eq!(collected.named.get("first"), Some(&Item("first")));
    assert_eq!(collected.named.get("second"), Some(&Item("second")));

    // The reference forms of the same parameters are lent by the context and
    // see the same instances.
    assert_eq!(
        context.get_singleton_with_name::<String>("borrowed"),
        "first:2:2"
    );
}
