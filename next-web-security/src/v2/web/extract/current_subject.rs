//! Shiro's `CurrentSubject`: the subject a route handler works as.

use std::{any::Any, sync::Arc};

use next_web_core::{
    any::AnyValue,
    http::{FromRequestParts, HttpRequestAttributes, Parts, StatusCode},
};

use crate::{
    core::subject::Subject, core::util::web::WebUtils, web::subject::web_subject::WebSubject,
};

/// The authenticated v2 subject bound to the current request by `FilterProxy`.
///
/// Use it as an Axum route extractor and destructure it to bind the `subject`
/// identifier expected by `#[requires_roles]` and `#[requires_permissions]`:
///
/// ```ignore
/// #[requires_roles("admin")]
/// async fn admin(CurrentSubject(subject): CurrentSubject) -> Result<String, ApiError> {
///     Ok("admin".to_owned())
/// }
/// ```
pub struct CurrentSubject(pub Arc<dyn Subject>);

impl CurrentSubject {
    /// Returns the subject of this request.
    pub fn as_subject(&self) -> &dyn Subject {
        self.0.as_ref()
    }

    /// Returns the shared subject handle.
    pub fn into_inner(self) -> Arc<dyn Subject> {
        self.0
    }
}

impl<S> FromRequestParts<S> for CurrentSubject
where
    S: Send + Sync,
{
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let attributes = parts
            .extensions
            .get::<HttpRequestAttributes>()
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let subject = attributes
            .get(WebUtils::SHARED_SUBJECT_KEY)
            .and_then(|value| match value {
                AnyValue::BoxedValue(object) => (object.as_ref() as &dyn Any)
                    .downcast_ref::<Arc<dyn WebSubject>>()
                    .cloned(),
                _ => None,
            })
            .ok_or(StatusCode::UNAUTHORIZED)?;

        let subject: Arc<dyn Subject> = subject;
        Ok(Self(subject))
    }
}
