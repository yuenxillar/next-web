use std::borrow::Cow;

use next_web_core::util::indexmap::IndexMap;

/// The filter chain definition of an application.
///
/// A definition maps an Ant-style path to the chain that guards it, and the
/// order of the entries is the order the chains are matched in: the first path
/// that matches a request wins, so a more specific path has to be added before
/// a broader one.
///
/// Both the path and the definition are a [`Cow<'static, str>`]: a definition
/// written in code is borrowed from a string literal without a copy, and one
/// built at runtime owns its string.
#[derive(Debug, Clone, Default)]
pub struct DefaultFilterChainDefinition {
    filter_chain_definition_map: IndexMap<Cow<'static, str>, Cow<'static, str>>,
}

impl DefaultFilterChainDefinition {
    /// Adds a single path definition, and replaces the chain of a path that is
    /// already defined.
    ///
    /// The entry keeps the position it was first inserted at, so replacing the
    /// chain of a path does not move it behind the paths added after it.
    ///
    /// # Arguments
    ///
    /// * `ant_path` - The Ant-style path the chain is matched against, such as
    ///   `/admin/**` or `/api/*.json`.
    /// * `definition` - The chain that guards the path, written as the chain
    ///   names of the definition, such as `anon` or `authc, roles[admin]`.
    ///
    /// # Returns
    ///
    /// The definition itself, so that the calls can be chained.
    pub fn add_path_definition(
        mut self,
        ant_path: impl Into<Cow<'static, str>>,
        definition: impl Into<Cow<'static, str>>,
    ) -> Self {
        self.filter_chain_definition_map
            .insert(ant_path.into(), definition.into());
        self
    }

    /// Adds every path definition of an iterator, and replaces the chain of a
    /// path that is already defined.
    ///
    /// The entries are inserted in the order the iterator yields them, which is
    /// the order the chains are matched in afterwards.
    ///
    /// # Arguments
    ///
    /// * `path_definitions` - The definitions to add, each a pair of a path and
    ///   the chain that guards it.
    ///
    /// # Returns
    ///
    /// The definition itself, so that the calls can be chained.
    pub fn add_path_definitions<I, K, V>(mut self, path_definitions: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<Cow<'static, str>>,
        V: Into<Cow<'static, str>>,
    {
        self.filter_chain_definition_map.extend(
            path_definitions
                .into_iter()
                .map(|(k, v)| (k.into(), v.into())),
        );
        self
    }

    /// Returns an iterator over the path definitions, in the order the chains
    /// are matched in.
    ///
    /// # Returns
    ///
    /// The paths and their chains, as shared references: the definition cannot
    /// be changed while the iterator is alive.
    pub fn get_filter_chain_map(
        &self,
    ) -> impl Iterator<Item = (&Cow<'static, str>, &Cow<'static, str>)> {
        self.filter_chain_definition_map.iter()
    }

    /// Returns a mutable iterator over the path definitions, in the order the
    /// chains are matched in.
    ///
    /// The chains can be changed through the iterator, but the paths cannot:
    /// the position of an entry is part of what the definition means, and
    /// renaming a path has to be done by removing the entry and adding the new
    /// one, which also moves it to the end.
    ///
    /// # Returns
    ///
    /// The paths and their chains, as a shared reference to the path and a
    /// mutable reference to the chain.
    pub fn get_filter_chain_map_mut(
        &mut self,
    ) -> impl Iterator<Item = (&Cow<'static, str>, &mut Cow<'static, str>)> {
        self.filter_chain_definition_map.iter_mut()
    }
}
