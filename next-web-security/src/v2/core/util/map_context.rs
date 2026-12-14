//! A map that holds the attributes of a context.

use std::{
    collections::HashMap,
    ops::{Deref, DerefMut},
};

use next_web_core::any::AnyValue;

use crate::core::subject::subject_context::SubjectContext;

/// The attributes of a context, held in a map.
///
/// Apache Shiro's `MapContext`, the base of `SubjectContext` and
/// `SessionContext`: a bag of named values that a caller fills in and the
/// components that build a subject or a session read back. The map is reached
/// through [`Deref`], so the entries are read and written with the ordinary
/// [`HashMap`](std::collections::HashMap) API.
///
/// A value is stored as an [`AnyValue`], so a read does not carry the type the
/// value was written with: the reader must know the type of the key it asks
/// for. A wrong guess yields [`None`] rather than an error, so a context that
/// was filled in with another type reads as an absent value.
#[derive(Default, Clone)]
pub struct MapContext {
    backing_map: HashMap<String, AnyValue>,
}

impl MapContext {
    /// Creates a context over the given map, taking ownership of it.
    ///
    /// # Arguments
    ///
    /// * `backing_map` - The entries of the context. A map that is empty gives
    ///   a context that is empty.
    pub fn new(backing_map: HashMap<String, AnyValue>) -> Self {
        Self { backing_map }
    }

    /// Copies the values of another context into a new one.
    ///
    /// The values are shared, not deep-copied: changing the value of a key in
    /// the new context leaves the context it was copied from untouched, but a
    /// value that itself holds shared state is shared by both.
    ///
    /// # Arguments
    ///
    /// * `context` - The context to copy.
    pub fn from_context(context: &dyn SubjectContext) -> Self {
        let mut backing_map = HashMap::new();
        for (key, value) in context.values() {
            backing_map.insert(key, value);
        }
        Self { backing_map }
    }
}

impl Deref for MapContext {
    type Target = HashMap<String, AnyValue>;

    fn deref(&self) -> &Self::Target {
        &self.backing_map
    }
}

impl DerefMut for MapContext {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.backing_map
    }
}
