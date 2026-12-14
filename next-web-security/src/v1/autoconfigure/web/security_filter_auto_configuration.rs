use next_web_macros::auto_configuration;

/// Auto-configuration for Security's Filter. Configured separately from WebSecurityAutoConfiguration to ensure
/// that the filter's order is still configured when a user-provided WebSecurityConfiguration exists.
#[derive(Debug, Clone)]
pub struct SecurityFilterAutoConfiguration;

#[auto_configuration(after = ["WebSecurityAutoConfiguration"])]
impl SecurityFilterAutoConfiguration {}
