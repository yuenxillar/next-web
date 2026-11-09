//! The filter behind `rest[...]` in a chain definition: Apache Shiro's
//! `HttpMethodPermissionFilter`.
//!
//! The filter turns the HTTP method of the request into an action — `GET` and
//! `HEAD` read, `POST` and `MKCOL` create, `PUT` update, `DELETE` delete — and
//! appends it to every permission the path names. The subject then has to hold
//! `printer:print:read` for a `GET` under `rest[printer:print]`.

use std::{
    collections::HashMap,
    ops::{Deref, DerefMut},
};

use next_web_core::{
    Named, Required,
    any::AnyValue,
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::web::filter::{
    access_control_filter::AccessControlFilterExt,
    advice_filter::AdviceFilterExt,
    authz::permissions_authorization_filter::PermissionsAuthorizationFilter,
    once_per_request_filter::OncePerRequestFilter,
    path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
};

/// The filter that derives the action of a permission from the HTTP method.
///
/// Apache Shiro's `HttpMethodPermissionFilter`, the `rest` name of a chain
/// definition: `rest[printer:print]`. The table of methods and actions is built
/// when the filter is created and can be read — but not changed — through
/// [`Self::get_http_method_actions`]. A method the table does not name becomes its
/// own action in lower case, so `PATCH` asks for `printer:print:patch`.
///
/// The permission check itself is the one of the
/// [`PermissionsAuthorizationFilter`] underneath, including the answer to a
/// refused request.
#[derive(Clone)]
pub struct HttpMethodPermissionFilter {
    http_method_actions: HashMap<String, String>,

    permissions_authorization_filter: PermissionsAuthorizationFilter,
}

impl HttpMethodPermissionFilter {
    pub(super) const CREATE_ACTION: &'static str = "create";
    pub(super) const READ_ACTION: &'static str = "read";
    pub(super) const UPDATE_ACTION: &'static str = "update";
    pub(super) const DELETE_ACTION: &'static str = "delete";

    /// Returns the table that maps an HTTP method to a permission action.
    ///
    /// The keys are the methods in lower case, as the filter looks them up, and
    /// the values are the actions appended to a permission. The default table
    /// maps `get` and `head` and `options` and `trace` to `read`, `post` and
    /// `mkcol` to `create`, `put` to `update`, and `delete` to `delete`.
    pub fn get_http_method_actions(&self) -> &HashMap<String, String> {
        &self.http_method_actions
    }

    fn get_http_method_action(&self, req: &dyn HttpRequest) -> String {
        let method = req.method().to_string().to_lowercase();
        match self.http_method_actions.get(&method).map(|s| s.as_str()) {
            Some(action) => action.to_string(),
            None => method,
        }
    }

    fn build_permissions(&self, configured_perms: Vec<String>, action: &str) -> Vec<String> {
        if configured_perms.is_empty() || action.is_empty() {
            return configured_perms;
        }

        let mut mapped_perms = Vec::with_capacity(configured_perms.len());

        // loop and append :action
        configured_perms.into_iter().for_each(|perm| {
            mapped_perms.push(perm + ":" + action);
        });

        mapped_perms
    }
}

#[async_trait]
impl AccessControlFilterExt for HttpMethodPermissionFilter {
    async fn is_access_allowed(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mut mapped_value: Option<AnyValue>,
    ) -> bool {
        let perms = mapped_value
            .as_mut()
            .and_then(|value| value.as_mut_vec())
            .map(|values| {
                values
                    .drain(..)
                    .into_iter()
                    .filter_map(|value| value.into_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        // append the http action to the end of the permissions and then back to super
        let action = self.get_http_method_action(request);
        let resolved_perms = self.build_permissions(perms, &action);

        self.permissions_authorization_filter
            .is_access_allowed(request, response, Some(AnyValue::from(resolved_perms)))
            .await
    }

    async fn on_access_denied(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        self.permissions_authorization_filter
            .on_access_denied(request, response, mapped_value)
            .await
    }
}

#[async_trait]
impl AdviceFilterExt for HttpMethodPermissionFilter {
    async fn pre_handle(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        ext: Option<&dyn PathMatchingFilterExt>,
    ) -> bool {
        <Self as Required<PathMatchingFilter>>::get_object(self)
            .pre_handle(request, response, ext)
            .await
    }

    fn apply_unauthorized_url(&mut self, unauthorized_url: &str) -> bool {
        // The permission filter this one extends is the one that answers a
        // refused request, so the URL belongs to it.
        self.permissions_authorization_filter
            .apply_unauthorized_url(unauthorized_url)
    }
}

impl Required<OncePerRequestFilter> for HttpMethodPermissionFilter {
    fn get_object(&self) -> &OncePerRequestFilter {
        &self.access_control_filter.once_per_request_filter
    }

    fn get_mut_object(&mut self) -> &mut OncePerRequestFilter {
        &mut self.access_control_filter.once_per_request_filter
    }
}

impl Required<PathMatchingFilter> for HttpMethodPermissionFilter {
    fn get_object(&self) -> &PathMatchingFilter {
        &self.access_control_filter.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut PathMatchingFilter {
        &mut self.access_control_filter.path_matching_filter
    }
}

impl Named for HttpMethodPermissionFilter {
    fn name(&self) -> &str {
        "HttpMethodPermissionFilter"
    }
}

impl Deref for HttpMethodPermissionFilter {
    type Target = PermissionsAuthorizationFilter;

    fn deref(&self) -> &Self::Target {
        &self.permissions_authorization_filter
    }
}

impl DerefMut for HttpMethodPermissionFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.permissions_authorization_filter
    }
}

impl Default for HttpMethodPermissionFilter {
    fn default() -> Self {
        let mut http_method_actions: HashMap<String, String> = Default::default();
        HttpMethodAction::get_values()
            .into_iter()
            .for_each(|action| {
                http_method_actions
                    .insert(action.name().to_string(), action.get_action().to_string());
            });

        Self {
            http_method_actions,
            permissions_authorization_filter: Default::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HttpMethodAction {
    DELETE,
    GET,
    HEAD,
    MKCOL,
    OPTIONS,
    POST,
    PUT,
    TRACE,
}

impl HttpMethodAction {
    fn name(self) -> &'static str {
        match self {
            HttpMethodAction::DELETE => "delete",
            HttpMethodAction::GET => "get",
            HttpMethodAction::HEAD => "head",
            HttpMethodAction::MKCOL => "mkcol",
            HttpMethodAction::OPTIONS => "options",
            HttpMethodAction::POST => "post",
            HttpMethodAction::PUT => "put",
            HttpMethodAction::TRACE => "trace",
        }
    }

    fn get_values() -> Vec<Self> {
        vec![
            HttpMethodAction::DELETE,
            HttpMethodAction::GET,
            HttpMethodAction::HEAD,
            HttpMethodAction::MKCOL,
            HttpMethodAction::OPTIONS,
            HttpMethodAction::POST,
            HttpMethodAction::PUT,
            HttpMethodAction::TRACE,
        ]
    }

    fn get_action(self) -> &'static str {
        match self {
            HttpMethodAction::DELETE => HttpMethodPermissionFilter::DELETE_ACTION,
            HttpMethodAction::GET => HttpMethodPermissionFilter::READ_ACTION,
            HttpMethodAction::HEAD => HttpMethodPermissionFilter::READ_ACTION,
            HttpMethodAction::MKCOL => HttpMethodPermissionFilter::CREATE_ACTION,
            HttpMethodAction::OPTIONS => HttpMethodPermissionFilter::READ_ACTION,
            HttpMethodAction::POST => HttpMethodPermissionFilter::CREATE_ACTION,
            HttpMethodAction::PUT => HttpMethodPermissionFilter::UPDATE_ACTION,
            HttpMethodAction::TRACE => HttpMethodPermissionFilter::READ_ACTION,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::HttpMethodPermissionFilter;
    use axum::{body::Body, http::Request};

    fn request(method: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri("/orders/42")
            .body(Body::empty())
            .expect("the request is built")
    }

    #[test]
    fn every_method_the_filter_knows_maps_to_its_action() {
        let filter = HttpMethodPermissionFilter::default();

        for (method, action) in filter.get_http_method_actions().clone() {
            let request = request(&method.to_uppercase());
            assert_eq!(
                filter.get_http_method_action(&request),
                action,
                "the method {method} maps to {action}"
            );
        }
    }

    #[test]
    fn a_method_the_filter_does_not_know_is_its_own_action() {
        let filter = HttpMethodPermissionFilter::default();
        let request = request("PATCH");
        let expected = filter
            .get_http_method_actions()
            .get("patch")
            .cloned()
            .unwrap_or_else(|| "patch".to_string());

        assert_eq!(filter.get_http_method_action(&request), expected);
    }

    #[test]
    fn the_action_is_appended_to_every_configured_permission() {
        let filter = HttpMethodPermissionFilter::default();

        assert_eq!(
            filter.build_permissions(vec!["printer:print".to_string()], "read"),
            vec!["printer:print:read".to_string()]
        );
        // Without a permission to restrict, there is nothing to check.
        assert!(filter.build_permissions(vec![], "read").is_empty());
        // Without an action the permission stands for itself.
        assert_eq!(
            filter.build_permissions(vec!["printer:print".to_string()], ""),
            vec!["printer:print".to_string()]
        );
    }
}
