use axum::response::IntoResponse;

/// A trait for transforming error strings into HTTP responses.
///
/// This trait converts a raw error message into a type that implements
/// [`IntoResponse`], so it can be returned directly from an HTTP handler.
/// Implementations can customize error formatting and header management.
///
/// # Examples
///
/// ```
/// use next_web::ErrorHandler;
///
/// let error = "Something went wrong";
/// let response = <() as ErrorHandler>::handle_error(error);
/// # let _ = response;
/// ```
pub trait ErrorHandler {
    /// Transforms an error string into an HTTP response.
    ///
    /// Takes a raw error message and converts it into a value implementing
    /// [`IntoResponse`], ready to be returned from a handler.
    ///
    /// # Parameters
    ///
    /// * `error` - The error message to transform
    fn handle_error<'a>(error: &'a str) -> impl IntoResponse;
}

/// Default implementation of `ErrorSolver` for the unit type `()`
///
/// This implementation provides basic error handling that returns plain text responses
/// with appropriate content type headers.
impl ErrorHandler for () {
    /// Transforms an error string into a plain text response
    ///
    /// This implementation:
    /// - Returns the original error string as the response body
    ///
    /// # Parameters
    ///
    /// * `error` - The error message to be returned as plain text
    ///
    /// # Returns
    ///
    /// Returns the original error string unchanged
    ///
    /// # Examples
    ///
    /// ```
    /// use next_web::ErrorHandler;
    ///
    /// let response = <() as ErrorHandler>::handle_error("Database connection failed");
    /// # let _ = response;
    /// ```
    fn handle_error<'a>(error: &'a str) -> impl IntoResponse {
        error.to_owned()
    }
}
