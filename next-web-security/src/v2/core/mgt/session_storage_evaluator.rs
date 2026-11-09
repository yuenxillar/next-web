//! Shiro's `SessionStorageEvaluator`: the policy that decides whether the state
//! of a subject is written into a session.

use std::any::Any;

use next_web_core::{DynClone, async_trait, clone_trait_object};

use crate::core::subject::Subject;

/// The policy that decides whether the state of a subject is written into its
/// session.
///
/// A stateless application turns the storage off and keeps an identity in a
/// token instead, which is what makes a request of it cost no session lookup.
/// The evaluator is asked once per save, so an implementation that answers from
/// the subject is asked about the state of that subject and not about a
/// configuration.
#[async_trait]
pub trait SessionStorageEvaluator
where
    Self: Send + Sync,
    Self: Any + DynClone,
{
    /// Returns whether the state of the subject is written into its session.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject that is about to be saved.
    async fn is_session_storage_enabled(&self, subject: &dyn Subject) -> bool;
}

clone_trait_object!(SessionStorageEvaluator);
