//! Shiro's `DefaultSessionContext`: a session context backed by a string-keyed
//! map.
//!
//! It is the context a manager fills in before it asks a factory for a session.
//! The host and the identifier are kept under fixed keys beside the values of the
//! request, so a caller can hand over whatever it knows and the factory can read
//! back the parts it needs.

use std::collections::HashMap;

use next_web_core::{Required, any::AnyValue};

use crate::core::{session::SessionId, util::map_context::MapContext};

use super::session_context::SessionContext;

/// A session context whose values live in a map.
///
/// The map is a [`MapContext`], so the host and the identifier sit beside the
/// application values and a caller can read any of them back. Cloning the context
/// copies the map, and the two copies are then independent.
#[derive(Clone)]
pub struct DefaultSessionContext
where
    Self: Required<MapContext>,
{
    map_context: MapContext,
}

impl DefaultSessionContext {
    const HOST: &str = stringify!(format!("{}.HOST", std::any::type_name::<Self>()));

    const SESSION_ID: &str = stringify!(format!("{}.SESSION_ID", std::any::type_name::<Self>()));

    /// Creates a context that starts from the given values.
    ///
    /// # Arguments
    ///
    /// * `map` - The initial values, keyed by name.
    pub fn new(map: HashMap<String, AnyValue>) -> Self {
        Self {
            map_context: MapContext::new(map),
        }
    }
}

impl Default for DefaultSessionContext {
    fn default() -> Self {
        Self {
            map_context: Default::default(),
        }
    }
}
impl Required<MapContext> for DefaultSessionContext {
    fn get_object(&self) -> &MapContext {
        &self.map_context
    }

    fn get_mut_object(&mut self) -> &mut MapContext {
        &mut self.map_context
    }
}

impl SessionContext for DefaultSessionContext {
    fn set_host(&mut self, host: &str) {
        let host = host.trim();
        if !host.is_empty() {
            self.map_context
                .insert(Self::HOST.to_string(), AnyValue::String(host.to_string()));
        }
    }

    fn get_host(&self) -> Option<&str> {
        self.map_context
            .get(Self::HOST)
            .and_then(AnyValue::as_str)
    }

    fn set_session_id(&mut self, session_id: SessionId) {
        self.map_context.insert(
            Self::SESSION_ID.to_string(),
            AnyValue::BoxedValue(Box::new(session_id)),
        );
    }

    fn get_session_id(&self) -> Option<&SessionId> {
        // The identifier is stored as a boxed value, so it is borrowed back as
        // the type it was stored as rather than read as a value of the type the
        // caller names: cloning it out on every read would copy the identifier
        // of every request.
        self.map_context
            .get(Self::SESSION_ID)
            .and_then(AnyValue::as_value::<SessionId>)
    }

    fn put_all(&mut self, values: Vec<(String, AnyValue)>) {
        self.map_context.extend(values);
    }
}

#[cfg(test)]
mod tests {
    use next_web_core::{Required, any::AnyValue};

    use super::DefaultSessionContext;
    use crate::core::session::{SessionId, mgt::session_context::SessionContext};

    #[test]
    fn the_host_and_the_session_id_are_readable() {
        let mut context = DefaultSessionContext::default();
        context.set_host("  example.org  ");
        context.set_session_id(SessionId::String("the-session".to_string()));

        assert_eq!(context.get_host(), Some("example.org"));
        assert_eq!(
            context.get_session_id().map(ToString::to_string),
            Some("the-session".to_string())
        );
    }

    #[test]
    fn an_empty_host_is_not_recorded() {
        let mut context = DefaultSessionContext::default();
        context.set_host("   ");

        assert_eq!(context.get_host(), None);
    }

    #[test]
    fn the_values_of_a_context_are_merged_into_it() {
        let mut context = DefaultSessionContext::default();
        context.put_all(vec![
            ("first".to_string(), AnyValue::String("a".to_string())),
            (
                "second".to_string(),
                AnyValue::Number(next_web_core::any::Number::Int(2)),
            ),
        ]);

        assert_eq!(
            context.get_object().get("first").and_then(AnyValue::as_str),
            Some("a")
        );
        assert_eq!(
            context
                .get_object()
                .get("second")
                .and_then(AnyValue::as_u64),
            Some(2)
        );
    }
}
