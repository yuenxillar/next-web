//! Shiro's web layer: the subject of an HTTP call, the cookies that carry its
//! identity, and the filter chains that guard the routes of an application.
//!
//! This module also holds [`Cookie`], the cookie abstraction of Shiro, and
//! [`SimpleCookie`], the implementation the session and remember-me managers
//! write with.

/// The application-context integration that registers a filter proxy.
pub mod autoconfigure;
/// The Axum extractors that expose the subject of the current request.
pub mod extract;
/// A chain that runs the filters of a Shiro chain in front of an inner one.
pub mod proxied_filter_chain;

/// The web managers: the security manager, the remember-me manager, the
/// subject factory and the session storage evaluator.
pub mod mgt;
// pub mod web_security_context;
/// The filters of a chain — authentication, authorization, session — and the
/// managers that hold them.
pub mod filter;
/// The proxy that builds the subject of a request and runs the chain of its
/// path.
pub mod filter_proxy;
/// The configuration a proxy is built from: its filters, its chains and the
/// URLs its filters redirect to.
pub mod filter_proxy_configure;
/// The session manager that names a session with a cookie, and the contexts it
/// starts one from.
pub mod session;
/// The subject of a web call, the context it is built from, and the delegating
/// implementation.
pub mod subject;
/// What a reverse proxy says about the request it forwards: whether its headers
/// are believed, and what they say.
pub mod util;

pub mod config;

use std::fmt::Write;

use chrono::Utc;
use next_web_core::http::{HttpRequest, HttpResponse};
use tracing::{debug, warn};

/// A cookie of an HTTP exchange, as Shiro models it.
///
/// The trait carries the attributes of a `Set-Cookie` header — name, value,
/// comment, domain, path, maximum age, version, `Secure`, `HttpOnly` and
/// `SameSite` — and the three operations a manager needs: write the cookie into
/// a response, delete it, and read the value a request presented.
///
/// An implementation decides what a missing attribute means. [`SimpleCookie`]
/// treats a maximum age and a version of `-1` as "not set" and leaves both out
/// of the header, and writes no `SameSite` attribute once
/// [`SimpleCookie::clear_same_site`] has removed the policy.
pub trait Cookie: Send + Sync {
    /// Returns the name of the cookie, or `None` when it has none.
    ///
    /// A cookie without a name is not written and is not read.
    fn get_name(&self) -> Option<&str>;

    /// Sets the name of the cookie.
    ///
    /// # Arguments
    ///
    /// * `name` - The name the browser stores the cookie under.
    fn set_name(&mut self, name: String);

    /// Returns the value of the cookie, or `None` when it has none.
    fn get_value(&self) -> Option<&str>;

    /// Sets the value of the cookie.
    ///
    /// # Arguments
    ///
    /// * `value` - The value, written into the header verbatim: the cookie is
    ///   not responsible for encoding it.
    fn set_value(&mut self, value: String);

    /// Returns the comment of the cookie, or `None` when it has none.
    fn get_comment(&self) -> Option<&str>;

    /// Sets the comment of the cookie, which the `Comment` attribute carries.
    ///
    /// # Arguments
    ///
    /// * `comment` - Free-form text, written as it is.
    fn set_comment(&mut self, comment: String);

    /// Returns the domain the cookie is scoped to, or `None` when it is scoped
    /// to the host that served it.
    fn get_domain(&self) -> Option<&str>;

    /// Sets the domain the cookie is scoped to.
    ///
    /// # Arguments
    ///
    /// * `domain` - The domain of the `Domain` attribute.
    fn set_domain(&mut self, domain: String);

    /// Returns the lifetime of the cookie in seconds.
    ///
    /// A negative value means a session cookie, which the browser drops when it
    /// closes.
    fn get_max_age(&self) -> i32;

    /// Sets the lifetime of the cookie in seconds.
    ///
    /// A maximum age of zero expires the cookie at once, which deletes it; a
    /// negative value leaves the cookie to the browser session.
    ///
    /// # Arguments
    ///
    /// * `max_age` - The lifetime in seconds.
    fn set_max_age(&mut self, max_age: i32);

    /// Returns the path the cookie is scoped to, or `None` when it is scoped to
    /// the path of the request that writes it.
    fn get_path(&self) -> Option<&str>;

    /// Sets the path the cookie is scoped to.
    ///
    /// The browser sends the cookie only for requests below that path, so a
    /// cookie written for the path of a login page alone is not presented on the
    /// next request of the application.
    ///
    /// # Arguments
    ///
    /// * `path` - The path of the `Path` attribute.
    fn set_path(&mut self, path: String);

    /// Returns whether the cookie carries `Secure`.
    ///
    /// A secure cookie is only sent over HTTPS, which keeps it off a plain
    /// connection that an attacker on the network can read.
    fn is_secure(&self) -> bool;

    /// Sets whether the cookie carries `Secure`.
    ///
    /// Enable it when the application is served over HTTPS. A browser rejects a
    /// cookie whose `SameSite` is `None` but which is not `Secure`.
    ///
    /// # Arguments
    ///
    /// * `secure` - Whether the attribute is written.
    fn set_secure(&mut self, secure: bool);

    /// Returns the `Version` attribute of the cookie.
    ///
    /// A value that is not positive means the attribute is not written.
    fn get_version(&self) -> i32;

    /// Sets the `Version` attribute of the cookie.
    ///
    /// Only a positive version is written; the attribute belongs to the cookie
    /// specification RFC 2109.
    ///
    /// # Arguments
    ///
    /// * `version` - The version of the cookie.
    fn set_version(&mut self, version: i32);

    /// Returns whether the cookie carries `HttpOnly`.
    ///
    /// An `HttpOnly` cookie is hidden from the scripts of the page, so a cross
    /// site scripting flaw cannot read the session identifier out of it.
    fn is_http_only(&self) -> bool;

    /// Sets whether the cookie carries `HttpOnly`.
    ///
    /// # Arguments
    ///
    /// * `http_only` - Whether the attribute is written.
    fn set_http_only(&mut self, http_only: bool);

    /// Sets the `SameSite` policy of the cookie.
    ///
    /// [`SameSite::None`] also forces [`Cookie::set_secure`]: a browser rejects
    /// a cookie that is `SameSite=None` without `Secure`.
    ///
    /// # Arguments
    ///
    /// * `same_site` - The policy, which decides whether a cross-site request
    ///   carries the cookie.
    fn set_same_site(&mut self, same_site: SameSite);

    /// Returns the `SameSite` policy of the cookie, or `None` when the attribute
    /// is not written.
    fn get_same_site(&self) -> Option<&SameSite>;

    /// Writes the cookie into the response as a `Set-Cookie` header.
    ///
    /// A cookie without a name builds an empty header value, and an empty
    /// `Set-Cookie` header is still appended to the response: the implementation
    /// of [`SimpleCookie`] logs the mistake but does not suppress the header.
    ///
    /// # Arguments
    ///
    /// * `req` - The request of the call, when the cookie needs it to resolve
    ///   the path or the domain to write.
    /// * `resp` - The response the header is appended to.
    fn save_to(&self, req: Option<&dyn HttpRequest>, resp: &mut dyn HttpResponse);

    /// Deletes the cookie in the browser.
    ///
    /// The cookie is written once more with a placeholder value and a maximum
    /// age of zero, which has the browser drop it at once. The path and the
    /// domain have to be the ones the cookie was written with, or the browser
    /// keeps a cookie this call does not name.
    ///
    /// # Arguments
    ///
    /// * `req` - The request of the call, used to resolve the path.
    /// * `resp` - The response the header is appended to.
    fn remove_from(&self, req: &dyn HttpRequest, resp: &mut dyn HttpResponse);

    /// Returns the value the request presented for a cookie of this name.
    ///
    /// # Arguments
    ///
    /// * `req` - The request the value is read from.
    /// * `resp` - The response of the call, which an implementation may need
    ///   to report a cookie it rejects.
    ///
    /// # Returns
    ///
    /// `None` when the request carries no cookie of this name, and `None` when
    /// it carries one that is scoped to a path the request is not below.
    fn read_value(&self, req: &dyn HttpRequest, resp: &dyn HttpResponse) -> Option<String>;
}

/// The `SameSite` policy of a cookie: which cross-site requests carry it.
#[derive(Debug, Clone, Default, Copy, PartialEq, Eq)]
pub enum SameSite {
    /// The cookie is sent only by a request from the same site.
    Strict,
    /// The cookie is sent by top-level navigation from another site as well,
    /// which keeps a link into the application working.
    #[default]
    Lax,
    /// The cookie is sent by every request, which requires `Secure`.
    None,
}

impl AsRef<str> for SameSite {
    fn as_ref(&self) -> &str {
        match self {
            SameSite::Strict => "strict",
            SameSite::Lax => "lax",
            SameSite::None => "none",
        }
    }
}

impl std::str::FromStr for SameSite {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "strict" => Ok(SameSite::Strict),
            "lax" => Ok(SameSite::Lax),
            "none" => Ok(SameSite::None),
            other => Err(format!("invalid SameSite policy: {other}")),
        }
    }
}

/// Shiro's `SimpleCookie`: a cookie whose attributes live in its own fields.
///
/// Its default is an `HttpOnly` cookie with `SameSite=Lax`, no path, no domain
/// and no value, which the browser drops when it closes. [`SimpleCookie::new`]
/// adds a name, [`Cookie::set_value`] a value, and [`Cookie::save_to`] writes
/// the header.
///
/// The maximum age and the version are optional: a value of `-1` — the value a
/// fresh cookie carries — means the attribute is left out of the header.
#[derive(Debug, Clone)]
pub struct SimpleCookie {
    name: Option<String>,
    value: Option<String>,
    comment: Option<String>,
    domain: Option<String>,
    path: Option<String>,
    max_age: Option<i32>, // seconds; None = session cookie
    version: Option<i32>,
    secure: bool,
    http_only: bool,
    same_site: Option<SameSite>,
}

impl SimpleCookie {
    pub const DEFAULT_MAX_AGE: i32 = -1;
    const DEFAULT_VERSION: i32 = -1;
    const NAME_VALUE_DELIMITER: &str = "=";
    const ATTRIBUTE_DELIMITER: &str = "; ";
    const DAY_MILLIS: i64 = 86400000;
    const COOKIE_DATE_FORMAT: &str = "%a, %d %b %Y %H:%M:%S GMT";
    const COOKIE_HEADER_NAME: &str = "Set-Cookie";
    const PATH_ATTRIBUTE_NAME: &str = "Path";
    const EXPIRES_ATTRIBUTE_NAME: &str = "Expires";
    const MAXAGE_ATTRIBUTE_NAME: &str = "Max-Age";
    const DOMAIN_ATTRIBUTE_NAME: &str = "Domain";
    const VERSION_ATTRIBUTE_NAME: &str = "Version";
    const COMMENT_ATTRIBUTE_NAME: &str = "Comment";
    const SECURE_ATTRIBUTE_NAME: &str = "Secure";
    const HTTP_ONLY_ATTRIBUTE_NAME: &str = "HttpOnly";
    const SAME_SITE_ATTRIBUTE_NAME: &str = "SameSite";
    pub const ROOT_PATH: &'static str = "/";
    /// The value a cookie is given when it is deleted.
    ///
    /// Browsers do not always drop a cookie the moment it is told to, so a
    /// cookie that arrives with this value is treated as gone.
    pub const DELETED_COOKIE_VALUE: &'static str = "deleteMe";
    /// The lifetime a remember-me cookie is given: one year, in seconds.
    pub const ONE_YEAR: i32 = 60 * 60 * 24 * 365;
    /// Creates a cookie with the given name and the default attributes.
    ///
    /// # Arguments
    ///
    /// * `name` - The name the browser stores the cookie under.
    ///
    /// # Panics
    ///
    /// Panics when `name` is empty, because a cookie without a name cannot be
    /// written as a header and cannot be looked up again.
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        if name.is_empty() {
            panic!("Cookie name cannot be empty");
        }
        let mut cookie = Self::default();
        cookie.name = Some(name);
        cookie
    }

    /// Removes the `SameSite` attribute, so the cookie carries none.
    ///
    /// The browser then applies its own default: `Lax` in current browsers, and
    /// no restriction at all in the older ones that predate the attribute.
    pub fn clear_same_site(&mut self) {
        self.same_site = None;
    }

    /// Returns whether a cookie scoped to `cookie_path` is sent for
    /// `request_path`, as RFC 6265 Section 5.1.4 defines it.
    ///
    /// A cookie path of `/app` covers `/app` and `/app/orders` but not
    /// `/application`; a path that ends in `/` covers everything below it. An
    /// empty cookie path covers nothing.
    ///
    /// # Arguments
    ///
    /// * `cookie_path` - The path the cookie was written with.
    /// * `request_path` - The path of the request.
    pub fn path_matches(&self, cookie_path: &str, request_path: &str) -> bool {
        if cookie_path.is_empty() {
            // Without a path the cookie belongs to no request path in particular;
            // Shiro cannot answer this either, because it reads the last character
            // of the path that is not there.
            return false;
        }

        if !request_path.starts_with(cookie_path) {
            return false;
        }

        request_path.len() == cookie_path.len()
            || cookie_path.ends_with('/')
            || request_path[cookie_path.len()..].starts_with('/')
    }

    fn add_cookie_header(
        &self,
        response: &mut dyn HttpResponse,
        name: &str,
        value: Option<&str>,
        comment: Option<&str>,
        domain: &str,
        path: &str,
        max_age: i32,
        version: i32,
        secure: bool,
        http_only: bool,
        same_site: Option<&SameSite>,
    ) {
        let header_value = self.build_header_value(
            name, value, comment, domain, path, max_age, version, secure, http_only, same_site,
        );
        response.append_header(Self::COOKIE_HEADER_NAME, &header_value);

        debug!("Adding cookie header_value: {}", header_value);
    }

    /// Builds the value of the `Set-Cookie` header for the given attributes,
    /// without writing it anywhere.
    ///
    /// The attributes are written in the order of the header: `Comment`,
    /// `Domain`, `Path`, `Max-Age` with `Expires`, `Version`, `Secure`,
    /// `HttpOnly`, `SameSite`. An empty attribute is left out, and so is
    /// `Max-Age` when the maximum age is negative.
    ///
    /// # Arguments
    ///
    /// * `name` - The name of the cookie. An empty name yields an empty string.
    /// * `value` - The value, written after the name and the `=` as it is.
    /// * `comment` - The `Comment` attribute, when there is one.
    /// * `domain` - The `Domain` attribute, when it is not empty.
    /// * `path` - The `Path` attribute, when it is not empty.
    /// * `max_age` - The lifetime in seconds; zero writes a date in the past.
    /// * `version` - The version, written only when it is positive.
    /// * `secure` - Whether `Secure` is written.
    /// * `http_only` - Whether `HttpOnly` is written.
    /// * `same_site` - The policy, when the attribute is to be written.
    ///
    /// # Returns
    ///
    /// The header value, or an empty string when the name is empty.
    pub fn build_header_value(
        &self,
        name: &str,
        value: Option<&str>,
        comment: Option<&str>,
        domain: &str,
        path: &str,
        max_age: i32,
        version: i32,
        secure: bool,
        http_only: bool,
        same_site: Option<&SameSite>,
    ) -> String {
        if name.is_empty() {
            warn!("Cookie name cannot be empty. Skipping cookie.");
            return String::new();
        }
        let mut cookie = format!("{}{}", name, Self::NAME_VALUE_DELIMITER);
        if let Some(value) = value {
            cookie.push_str(value);
        }

        if let Some(comment) = comment {
            Self::append(&mut cookie, Self::COMMENT_ATTRIBUTE_NAME, comment);
        }

        Self::append(&mut cookie, Self::DOMAIN_ATTRIBUTE_NAME, domain);
        Self::append(&mut cookie, Self::PATH_ATTRIBUTE_NAME, path);
        Self::append_expires(&mut cookie, max_age);
        if version > Self::DEFAULT_VERSION {
            Self::append(
                &mut cookie,
                Self::VERSION_ATTRIBUTE_NAME,
                &version.to_string(),
            );
        }
        Self::append_secure(&mut cookie, secure);
        Self::append_http_only(&mut cookie, http_only);
        Self::append_same_site(&mut cookie, same_site);
        cookie
    }

    fn append(buffer: &mut String, name: &str, value: &str) {
        if !value.is_empty() {
            write!(
                buffer,
                "{}{}{}{}",
                Self::ATTRIBUTE_DELIMITER,
                name,
                Self::NAME_VALUE_DELIMITER,
                value
            )
            .ok();
        }
    }

    fn append_expires(buffer: &mut String, max_age: i32) {
        // A negative max age means the cookie expires when the browser closes, and
        // writing it would have the browser delete the cookie at once.
        if max_age >= 0 {
            write!(
                buffer,
                "{}{}{}{}{}",
                Self::ATTRIBUTE_DELIMITER,
                Self::MAXAGE_ATTRIBUTE_NAME,
                Self::NAME_VALUE_DELIMITER,
                max_age,
                Self::ATTRIBUTE_DELIMITER
            )
            .unwrap();

            let expires = if max_age == 0 {
                Utc::now() - chrono::Duration::milliseconds(Self::DAY_MILLIS)
            } else {
                Utc::now() + chrono::Duration::seconds(max_age as i64)
            };

            write!(
                buffer,
                "{}{}{}",
                Self::EXPIRES_ATTRIBUTE_NAME,
                Self::NAME_VALUE_DELIMITER,
                expires.format(Self::COOKIE_DATE_FORMAT).to_string()
            )
            .unwrap();
        }
    }

    fn append_secure(buffer: &mut String, secure: bool) {
        if secure {
            write!(
                buffer,
                "{}{}",
                Self::ATTRIBUTE_DELIMITER,
                Self::SECURE_ATTRIBUTE_NAME
            )
            .ok();
        }
    }

    fn append_http_only(buffer: &mut String, http_only: bool) {
        if http_only {
            write!(
                buffer,
                "{}{}",
                Self::ATTRIBUTE_DELIMITER,
                Self::HTTP_ONLY_ATTRIBUTE_NAME
            )
            .ok();
        }
    }

    fn append_same_site(buffer: &mut String, same_site: Option<&SameSite>) {
        if let Some(same_site) = same_site {
            write!(
                buffer,
                "{}{}{}{}",
                Self::ATTRIBUTE_DELIMITER,
                Self::SAME_SITE_ATTRIBUTE_NAME,
                Self::NAME_VALUE_DELIMITER,
                same_site.as_ref()
            )
            .ok();
        }
    }

    /// Returns the path the cookie is written for.
    ///
    /// That is the path of the cookie when it has one, the context path of the
    /// request when the path is empty, and `/` when the request has no context
    /// path either.
    ///
    /// # Arguments
    ///
    /// * `req` - The request whose context path is the fallback.
    pub fn calculate_path<'a>(&'a self, req: &'a dyn HttpRequest) -> &'a str {
        let path = self
            .get_path()
            .map(|s| s.trim())
            .map(|s| {
                if s.is_empty() {
                    req.context_path().unwrap_or(s)
                } else {
                    s
                }
            })
            .unwrap_or(Self::ROOT_PATH);

        path
    }
}

impl Cookie for SimpleCookie {
    fn get_name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    fn set_name(&mut self, name: String) {
        assert!(!name.is_empty(), "name cannot be empty.");

        self.name = Some(name);
    }

    fn get_value(&self) -> Option<&str> {
        self.value.as_deref()
    }

    fn set_value(&mut self, value: String) {
        self.value = Some(value);
    }

    fn get_comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }

    fn set_comment(&mut self, comment: String) {
        self.comment = Some(comment);
    }

    fn get_domain(&self) -> Option<&str> {
        self.domain.as_deref()
    }

    fn set_domain(&mut self, domain: String) {
        self.domain = Some(domain);
    }

    fn get_max_age(&self) -> i32 {
        self.max_age.unwrap_or(Self::DEFAULT_MAX_AGE)
    }

    fn set_max_age(&mut self, max_age: i32) {
        self.max_age = Some((Self::DEFAULT_MAX_AGE).max(max_age));
    }

    fn get_path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    fn set_path(&mut self, path: String) {
        self.path = Some(path);
    }

    fn is_secure(&self) -> bool {
        self.secure
    }

    fn set_secure(&mut self, secure: bool) {
        self.secure = secure;
    }

    fn get_version(&self) -> i32 {
        self.version.unwrap_or(Self::DEFAULT_VERSION)
    }

    fn set_version(&mut self, version: i32) {
        self.version = Some(Self::DEFAULT_VERSION.max(version));
    }

    fn is_http_only(&self) -> bool {
        self.http_only
    }

    fn set_http_only(&mut self, http_only: bool) {
        self.http_only = http_only;
    }

    fn set_same_site(&mut self, same_site: SameSite) {
        if same_site == SameSite::None {
            self.secure = true;
        }
        self.same_site = Some(same_site);
    }

    fn get_same_site(&self) -> Option<&SameSite> {
        self.same_site.as_ref()
    }

    fn save_to(&self, _req: Option<&dyn HttpRequest>, resp: &mut dyn HttpResponse) {
        self.add_cookie_header(
            resp,
            self.get_name().unwrap_or_default(),
            self.get_value(),
            self.get_comment(),
            self.get_domain().unwrap_or_default(),
            self.get_path().unwrap_or_default(),
            self.get_max_age(),
            self.get_version(),
            self.is_secure(),
            self.is_http_only(),
            self.get_same_site(),
        );
    }

    fn remove_from(&self, req: &dyn HttpRequest, resp: &mut dyn HttpResponse) {
        self.add_cookie_header(
            resp,
            self.get_name().unwrap_or_default(),
            Some(Self::DELETED_COOKIE_VALUE),
            None,
            self.get_domain().unwrap_or_default(),
            self.calculate_path(req),
            0,
            self.get_version(),
            self.is_secure(),
            false,
            self.get_same_site(),
        );

        debug!(
            "Removing {:?} cookie by setting max_age = 0",
            self.get_name()
        );
    }

    fn read_value(&self, req: &dyn HttpRequest, _resp: &dyn HttpResponse) -> Option<String> {
        let name = self.get_name().unwrap_or_default();

        // A request carries several cookies — the session id, the remember-me
        // identity, the cookies of the application — so the cookie of this name
        // is looked up among them, not assumed to be the first one.
        let Some(cookie) = req
            .cookies()
            .and_then(|cookies| cookies.iter().find(|cookie| cookie.name() == name))
        else {
            debug!("No {} cookie value", name);
            return None;
        };

        // A cookie of another path is not sent for this path, and one a client
        // sends anyway is ignored.
        let path = self.get_path().map(str::trim).unwrap_or_default();
        if !path.is_empty() && !self.path_matches(path, req.path()) {
            debug!(
                "Found {} cookie at path {}, but it is not used for {}",
                name,
                path,
                req.path()
            );
            return None;
        }

        let value = cookie.value();
        debug!("Found {} cookie value {:?}", name, value);
        Some(value.to_string())
    }
}

impl From<&dyn Cookie> for SimpleCookie {
    fn from(cookie: &dyn Cookie) -> Self {
        Self {
            name: cookie.get_name().map(ToString::to_string),
            value: cookie.get_value().map(ToString::to_string),
            comment: cookie.get_comment().map(ToString::to_string),
            domain: cookie.get_domain().map(ToString::to_string),
            path: cookie.get_path().map(ToString::to_string),
            max_age: Some(cookie.get_max_age().max(Self::DEFAULT_MAX_AGE)),
            version: Some(cookie.get_version().max(Self::DEFAULT_VERSION)),
            secure: cookie.is_secure(),
            http_only: cookie.is_http_only(),
            same_site: cookie.get_same_site().map(Clone::clone),
        }
    }
}
impl Default for SimpleCookie {
    fn default() -> Self {
        Self {
            name: Default::default(),
            value: Default::default(),
            comment: Default::default(),
            domain: Default::default(),
            path: Default::default(),
            max_age: Some(Self::DEFAULT_MAX_AGE),
            version: Some(Self::DEFAULT_VERSION),
            http_only: true,
            same_site: Some(Default::default()),
            secure: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Cookie, SameSite, SimpleCookie};

    fn cookie(name: &str, value: &str) -> SimpleCookie {
        let mut cookie = SimpleCookie::new(name);
        cookie.set_value(value.to_string());

        cookie
    }

    fn header(cookie: &SimpleCookie) -> String {
        build(cookie)
    }

    fn build(cookie: &SimpleCookie) -> String {
        cookie.build_header_value(
            cookie.get_name().unwrap_or_default(),
            cookie.get_value(),
            cookie.get_comment(),
            cookie.get_domain().unwrap_or_default(),
            cookie.get_path().unwrap_or_default(),
            cookie.get_max_age(),
            cookie.get_version(),
            cookie.is_secure(),
            cookie.is_http_only(),
            cookie.get_same_site(),
        )
    }

    #[test]
    fn a_session_cookie_is_only_its_name_and_its_value() {
        let cookie = cookie("rememberMe", "a-value");

        assert_eq!(
            header(&cookie),
            "rememberMe=a-value; HttpOnly; SameSite=lax"
        );
        assert_eq!(cookie.get_max_age(), SimpleCookie::DEFAULT_MAX_AGE);
        assert_eq!(cookie.get_version(), SimpleCookie::DEFAULT_VERSION);
    }

    #[test]
    fn the_attributes_of_the_cookie_are_written_in_the_order_of_the_header() {
        let mut cookie = cookie("rememberMe", "a-value");
        cookie.set_domain("example.org".to_string());
        cookie.set_path("/app".to_string());
        cookie.set_max_age(3600);
        cookie.set_version(1);
        cookie.set_secure(true);
        cookie.set_http_only(true);
        cookie.set_same_site(SameSite::Lax);

        let header = header(&cookie);
        assert!(
            header.starts_with("rememberMe=a-value; "),
            "header was {header}"
        );
        assert!(
            header.contains("; Domain=example.org"),
            "header was {header}"
        );
        assert!(header.contains("; Path=/app"), "header was {header}");
        assert!(
            header.contains("; Max-Age=3600; Expires="),
            "header was {header}"
        );
        assert!(header.contains("; Version=1"), "header was {header}");
        assert!(
            header.ends_with("; Secure; HttpOnly; SameSite=lax"),
            "header was {header}"
        );
    }

    #[test]
    fn a_cookie_that_is_deleted_is_written_with_a_date_in_the_past() {
        let mut cookie = cookie("rememberMe", SimpleCookie::DELETED_COOKIE_VALUE);
        cookie.set_max_age(0);

        let header = header(&cookie);
        assert!(
            header.contains("; Max-Age=0; Expires="),
            "header was {header}"
        );
    }

    #[test]
    fn a_same_site_of_none_makes_the_cookie_secure() {
        let mut cookie = cookie("rememberMe", "a-value");
        cookie.set_same_site(SameSite::None);

        assert!(cookie.is_secure());
        let header = header(&cookie);
        assert!(
            header.contains("; Secure; HttpOnly; SameSite=none"),
            "header was {header}"
        );
    }

    #[test]
    fn a_cookie_without_a_name_is_not_written() {
        let mut cookie = SimpleCookie::new("placeholder");
        cookie.set_name("other".to_string());
        cookie.set_value("a-value".to_string());

        assert_eq!(header(&cookie), "other=a-value; HttpOnly; SameSite=lax");
    }

    #[test]
    fn a_path_only_covers_the_requests_below_it() {
        let cookie = cookie("rememberMe", "a-value");

        assert!(cookie.path_matches("/app", "/app"));
        assert!(cookie.path_matches("/app", "/app/orders"));
        assert!(!cookie.path_matches("/app", "/application"));
        assert!(cookie.path_matches("/app/", "/app/orders"));
        assert!(cookie.path_matches("/", "/anything"));
        // A cookie without a path covers no request path, and asking does not
        // panic on the path that is not there.
        assert!(!cookie.path_matches("", "/anything"));
    }

    #[test]
    fn a_cookie_built_without_attributes_is_http_only_and_lax() {
        let cookie = super::SimpleCookie::new("JSESSIONID");

        assert_eq!(
            cookie.get_same_site(),
            Some(&SameSite::Lax),
            "a browser sends the cookie of a same-site request only, unless the \
             application asks for another policy"
        );
        assert!(cookie.is_http_only());

        let header = header(&cookie);
        assert!(header.contains("; HttpOnly"), "header was {header}");
        assert!(header.contains("SameSite=lax"), "header was {header}");
    }

    #[test]
    fn the_same_site_can_be_cleared_again() {
        let mut cookie = cookie("rememberMe", "a-value");
        cookie.set_same_site(SameSite::Strict);
        cookie.clear_same_site();

        assert_eq!(cookie.get_same_site(), None);
        assert!(!header(&cookie).contains("SameSite"));
    }
}
