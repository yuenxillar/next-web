use std::sync::Arc;

use crate::core::session::{Session, mgt::session_context::SessionContext};

pub trait SessionFactory
where
    Self: Send + Sync,
{
    fn create_session(&self, ctx: &dyn SessionContext) -> Arc<dyn Session>;
}
