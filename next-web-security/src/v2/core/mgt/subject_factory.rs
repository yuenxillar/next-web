use next_web_core::async_trait;
use crate::core::session::SessionError;

#[cfg(not(feature = "web"))]
use crate::core::subject::Subject;

#[cfg(not(feature = "web"))]
use crate::core::subject::subject_context::SubjectContext;
#[cfg(feature = "web")]
use crate::web::subject::{web_subject::WebSubject, web_subject_context::WebSubjectContext};

#[async_trait]
pub trait SubjectFactory
where
    Self: Send,
{
    #[cfg(not(feature = "web"))]
    async fn create_subject(&self, context: &dyn SubjectContext) -> Result<Box<dyn Subject>, SessionError>;

    #[cfg(feature = "web")]
    async fn create_subject(&self, context: &dyn WebSubjectContext) -> Result<Box<dyn WebSubject>, SessionError>;
}
