//! Shiro's `WebSecurityContext`: the subjects a web application has built,
//! keyed by identifier.
//!
//! The module is not part of the compiled tree yet, so nothing reaches it.

use std::{collections::HashMap, sync::Arc};

use tokio::sync::RwLock;

use crate::core::{
    mgt::security_manager::SecurityManager,
    subject::{Subject, support::default_subject_context::DefaultSubjectContext},
};

/// A store of the subjects of a web application.
///
/// A subject is looked up by identifier and created on demand, so two calls
/// that name the same subject work through the same one.
#[derive(Clone)]
pub struct WebSecurityContext {
    pub(crate) resources: Arc<RwLock<HashMap<String, Arc<dyn Subject>>>>,
    pub(crate) security_manager: Arc<dyn SecurityManager>,
}

impl WebSecurityContext {
    /// Returns the subject stored under `id`, creating one when the store has
    /// none.
    ///
    /// The subject that is created is not stored, so a second call for the same
    /// identifier creates a second subject.
    ///
    /// # Arguments
    ///
    /// * `id` - The identifier the subject is stored under.
    pub async fn get_subject(&self, id: &str) -> Arc<dyn Subject> {
        if let Some(subject) = self.resources.read().await.get(id)
        {
            return subject.to_owned();
        }
        
        self.security_manager
            .create_subject(Arc::new(DefaultSubjectContext::default()))
    }
}
