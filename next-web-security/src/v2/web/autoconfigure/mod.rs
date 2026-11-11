//! The integration that registers the web security components with a Next Web
//! application context.

pub mod security_auto_configuration;
pub mod web_filter_auto_configuration;
pub mod web_security_auto_configuration;

pub use security_auto_configuration::SecurityAutoConfiguration;
pub use web_filter_auto_configuration::WebFilterAutoConfiguration;
pub use web_security_auto_configuration::WebSecurityAutoConfiguration;
