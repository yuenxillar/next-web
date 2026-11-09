//! The integration that registers the web security components with a Next Web
//! application context.

mod web_security_auto_configuration;

pub use web_security_auto_configuration::{
    V2_WEB_SECURITY_MANAGER_SINGLETON_NAME, V2WebSecurityAutoConfiguration,
    V2WebSecurityAutoConfigurationProvider,
};
