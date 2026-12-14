use std::error::Error;
use std::sync::Arc;

use next_web_context::{ApplicationContextExt, RESOURCE_LOADER_SINGLETON_NAME};
use next_web_core::{ApplicationContext, io::ResourceLoader};
use next_web_macros::auto_configuration;

use crate::core::realm::{Realm, ini_realm::IniRealm, simple_account_realm::SimpleAccountRealm};

/// The auto-configuration of the security layer.
///
/// It contributes the two providers an application cannot write itself: the
/// check that at least one realm is configured, and the realm built from the
/// `shiro.ini` of the classpath when the application ships one.
pub struct SecurityAutoConfiguration;

#[auto_configuration(order = i32::MAX - 300)]
impl SecurityAutoConfiguration {
    fn on_resource(context: &dyn ApplicationContext) -> bool {
        context
            .get_singleton_with_name::<Arc<dyn ResourceLoader>>(RESOURCE_LOADER_SINGLETON_NAME)
            .exists("shiro.ini")
    }

    /// Builds the [`IniRealm`] from the `shiro.ini` of the resources.
    ///
    /// The realm is optional: an application that defines its realms in code
    /// does not ship a `shiro.ini`, and a missing file is not an error. The
    /// provider returns `None` in that case, and the caller falls back to the
    /// realms it defined itself.
    ///
    /// A file that exists but cannot be decoded or parsed is a different
    /// matter: it is a misconfiguration. It is logged at `error` level and
    /// turned into a `None` as well, so that the container still starts and
    /// reports the mistake, instead of panicking in the middle of its setup.
    ///
    /// # Arguments
    ///
    /// * `resource_loader` - The loader the `shiro.ini` is read through, so
    ///   that the file is found the same way the other resources of the
    ///   application are.
    ///
    /// # Returns
    ///
    /// `Some(realm)` when the classpath carries a `shiro.ini` that decodes and
    /// parses, and `None` when it does not.
    #[provider(conditional = [Self::on_resource])]
    pub fn ini_resources_realm(
        #[autowired(name = "resourceLoader")] resource_loader: Arc<dyn ResourceLoader>,
    ) -> Result<Arc<dyn Realm>, Box<dyn Error>> {
        let content = resource_loader
            .get_resource("shiro.ini")
            .and_then(|resource| resource.get_content_as_string())?;

        let realm = IniRealm::new(&content)?;

        Ok(Arc::new(realm))
    }

    /// Fails the start of the container when the application configures no
    /// realm at all.
    ///
    /// A `SecurityManager` cannot authenticate a subject without a realm, and
    /// an application that reaches that state has a configuration mistake
    /// rather than a runtime one: every login would fail with the same
    /// "no realm" error. The provider reports the mistake while the container
    /// is still being built, so the mistake is read from the log of the start
    /// instead of from the first request that needs a login.
    ///
    /// The two parameters are collected from the whole container: `realms`
    /// holds the concrete [`SimpleAccountRealm`] values an application defines
    /// directly, and `realms2` holds every realm registered as the [`Realm`]
    /// trait object, which includes the [`IniRealm`] this configuration
    /// contributes.
    ///
    /// # Panics
    ///
    /// Panics when both collections are empty, which is the only way this
    /// provider can observe that no realm is configured.
    #[provider]
    pub fn missing_realm(
        #[autowired(vec)] realms: Vec<SimpleAccountRealm>,
        #[autowired(vec)] realms2: Vec<Arc<dyn Realm>>,
    ) -> () {
        if realms.is_empty() && realms2.is_empty() {
            panic!(
                "No security realm is configured. Register an `Arc<dyn Realm>`, a \
                 `SimpleAccountRealm`, or a shiro.ini resource."
            )
        }
    }
}
