/// A trait for matching a pattern against a source string.
///
/// Implementors define the matching semantics (e.g., glob, regex, prefix),
/// allowing callers to swap matching strategies without changing call sites.
pub trait PatternMatcher {
    /// Returns `true` if `source` matches the given `pattern`.
    ///
    /// # Parameters
    /// - `pattern`: The pattern to match against. Its syntax depends on the
    ///   concrete implementation (e.g., glob wildcards, regex, literal text).
    /// - `source`: The input string to be tested against the pattern.
    ///
    /// # Returns
    /// `true` if `source` satisfies `pattern`, otherwise `false`.
    ///
    /// # Notes
    /// Implementations should be pure and free of side effects; the same
    /// `(pattern, source)` pair should always yield the same result.
    fn matches(&self, pattern: &str, source: &str) -> bool;
}
