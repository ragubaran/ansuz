//! Headless backend service primitives (`ansuz-backend`).
//!
//! Implements Rocket's boot-time **Sentinel** capability check on top of a Salvo-style handler
//! table: every registered route declares the state/capability tokens it requires, and the server
//! refuses to boot if any required capability was not registered.
//!
//! By architectural rule (enforced in `deny.toml` and CI via `cargo tree`), neither `ansuz-ui`
//! nor `ansuz-tui` may depend on `ansuz-backend`.

use std::any::TypeId;

// Lets `#[endpoint]` expansions name `::ansuz_backend` inside this crate's own tests.
extern crate self as ansuz_backend;

pub use ansuz_macros::endpoint;

pub mod guard;

/// Named runtime capability token required by one or more backend endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ServiceCapability {
    type_id: TypeId,
    type_name: &'static str,
}

impl ServiceCapability {
    /// Constructs a capability token for type `T`.
    #[must_use]
    pub fn of<T: 'static>() -> Self {
        Self {
            type_id: TypeId::of::<T>(),
            type_name: std::any::type_name::<T>(),
        }
    }

    /// Returns the human-readable Rust type name of the required capability.
    #[must_use]
    pub const fn type_name(self) -> &'static str {
        self.type_name
    }
}

/// Authorization every endpoint must declare. There is no default: an [`EndpointDescriptor`]
/// without an `access` does not compile, so "forgot to protect it" cannot ship.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Reachable without any permission. Chosen on purpose, never inherited.
    Public,
    /// Caller must hold this permission, written `"resource:action"` (e.g. `"orders:write"`).
    Requires(&'static str),
}

/// Why [`VerifiedService::authorize`] refused a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessError {
    /// No registered endpoint matches; unknown routes are denied, not passed through.
    UnknownEndpoint,
    /// The endpoint requires a permission the caller does not hold.
    MissingPermission(&'static str),
    /// The path uses a spelling the router could read differently from this matcher: a trailing
    /// or doubled slash, a dot segment, or an escape that decodes to a letter, digit, `-._~` or
    /// `/`. It is denied, not guessed at.
    NonCanonicalPath,
}

/// Endpoint descriptor carrying its route path, authorization and compile-time Sentinel requirements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointDescriptor {
    /// HTTP method (e.g., `"GET"`, `"POST"`).
    pub method: &'static str,
    /// Route template (e.g., `"/v1/items"`).
    pub path: &'static str,
    /// Who may call this endpoint. Required: pick [`Access::Public`] or [`Access::Requires`].
    pub access: Access,
    /// Capabilities that must be present in [`ServiceBuilder`] before boot succeeds.
    pub required_capabilities: Vec<ServiceCapability>,
}

/// Boot-time error returned when one or more endpoints require a capability that was never provided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentinelBootError {
    /// Route method that failed validation.
    pub method: &'static str,
    /// Route path that failed validation.
    pub path: &'static str,
    /// Name of the unregistered capability type.
    pub missing_capability: &'static str,
}

/// Verified, boot-checked service router guaranteed to have all endpoint capabilities satisfied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedService {
    endpoints: Vec<EndpointDescriptor>,
}

impl VerifiedService {
    /// Returns the verified endpoint table.
    #[must_use]
    pub fn endpoints(&self) -> &[EndpointDescriptor] {
        &self.endpoints
    }

    /// Checks `granted` permissions against the endpoint registered as `method` + route `path`
    /// (the template as registered, not the concrete URL).
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::UnknownEndpoint`] if no endpoint matches (deny by default), or
    /// [`AccessError::MissingPermission`] naming the permission the endpoint requires.
    pub fn authorize(&self, method: &str, path: &str, granted: &[&str]) -> Result<(), AccessError> {
        let endpoint = self
            .endpoints
            .iter()
            .find(|e| e.method == method && e.path == path)
            .ok_or(AccessError::UnknownEndpoint)?;
        check(endpoint.access, granted)
    }

    /// Like [`Self::authorize`], but takes the concrete request path (`/v1/orders/42`) and matches
    /// it against the registered templates (`/v1/orders/{id}`).
    ///
    /// The most specific match wins regardless of registration order, segment by segment: a
    /// literal beats `{param}`, which beats `{*rest}`. If several endpoints tie, every one of them
    /// must pass. A path that is not in canonical form (see [`AccessError::NonCanonicalPath`]) is
    /// denied before matching, so this matcher and the router cannot read it differently.
    ///
    /// # Errors
    ///
    /// Same as [`Self::authorize`], plus [`AccessError::NonCanonicalPath`].
    pub fn authorize_request(
        &self,
        method: &str,
        path: &str,
        granted: &[&str],
    ) -> Result<(), AccessError> {
        if !is_canonical(path) {
            return Err(AccessError::NonCanonicalPath);
        }
        let matches: Vec<_> = self
            .endpoints
            .iter()
            .filter(|e| e.method == method)
            .filter_map(|e| specificity(e.path, path).map(|score| (score, e)))
            .collect();
        let best = matches
            .iter()
            .map(|(score, _)| score)
            .max()
            .ok_or(AccessError::UnknownEndpoint)?;
        matches
            .iter()
            .filter(|(score, _)| score == best)
            .try_for_each(|(_, e)| check(e.access, granted))
    }
}

pub(crate) fn check(access: Access, granted: &[&str]) -> Result<(), AccessError> {
    match access {
        Access::Public => Ok(()),
        Access::Requires(permission) if granted.contains(&permission) => Ok(()),
        Access::Requires(permission) => Err(AccessError::MissingPermission(permission)),
    }
}

/// True when `path` has exactly one spelling: it starts with `/`, has no trailing slash (except
/// the root), no empty or dot segments, and no `%XX` escape that decodes to a letter, digit,
/// `-._~` or `/`. Other escapes (`%20`) are data and stay.
fn is_canonical(path: &str) -> bool {
    if path == "/" {
        return true;
    }
    if !path.starts_with('/') || path.ends_with('/') {
        return false;
    }
    let mut bytes = path.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let decoded = bytes
                .next()
                .and_then(hex_digit)
                .zip(bytes.next().and_then(hex_digit))
                .map(|(high, low)| high * 16 + low);
            match decoded {
                Some(d) if !(d == b'/' || d.is_ascii_alphanumeric() || b"-._~".contains(&d)) => {}
                _ => return false,
            }
        }
    }
    path.split('/')
        .skip(1)
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn hex_digit(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

/// Per-segment score of how closely `template` matches `concrete` (literal 2, `{param}` 1,
/// `{*rest}` 0), or `None` if it does not match. Scores compare segment by segment, so a more
/// specific template always sorts higher. `{name}` matches one non-empty segment; a trailing
/// `{*name}` matches the rest of the path.
fn specificity(template: &str, concrete: &str) -> Option<Vec<u8>> {
    let mut want = template.trim_matches('/').split('/');
    let mut have = concrete.trim_matches('/').split('/');
    let mut score = Vec::new();
    loop {
        match (want.next(), have.next()) {
            (None, None) => return Some(score),
            (Some(w), _) if w.starts_with("{*") => {
                score.push(0);
                return Some(score);
            }
            (Some(w), Some(h)) => {
                if w.starts_with('{') && w.ends_with('}') {
                    if h.is_empty() {
                        return None;
                    }
                    score.push(1);
                } else if w == h {
                    score.push(2);
                } else {
                    return None;
                }
            }
            _ => return None,
        }
    }
}

/// Builder that collects provided capabilities and endpoints, running the Sentinel check on [`Self::build`].
#[derive(Debug, Default)]
pub struct ServiceBuilder {
    provided_capabilities: Vec<ServiceCapability>,
    endpoints: Vec<EndpointDescriptor>,
}

impl ServiceBuilder {
    /// Creates an empty service builder.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            provided_capabilities: Vec::new(),
            endpoints: Vec::new(),
        }
    }

    /// Registers a capability type `T` as available at runtime.
    #[must_use]
    pub fn provide<T: 'static>(mut self) -> Self {
        let cap = ServiceCapability::of::<T>();
        if !self.provided_capabilities.contains(&cap) {
            self.provided_capabilities.push(cap);
        }
        self
    }

    /// Registers an endpoint and its required capabilities.
    #[must_use]
    pub fn register_endpoint(mut self, endpoint: EndpointDescriptor) -> Self {
        self.endpoints.push(endpoint);
        self
    }

    /// Executes the Sentinel boot-time verification across every registered endpoint.
    ///
    /// # Errors
    ///
    /// Returns [`SentinelBootError`] naming the exact route and missing type if any endpoint
    /// requires a capability that was not registered with [`Self::provide`].
    pub fn build(self) -> Result<VerifiedService, SentinelBootError> {
        for endpoint in &self.endpoints {
            for required in &endpoint.required_capabilities {
                if !self.provided_capabilities.contains(required) {
                    return Err(SentinelBootError {
                        method: endpoint.method,
                        path: endpoint.path,
                        missing_capability: required.type_name(),
                    });
                }
            }
        }

        Ok(VerifiedService {
            endpoints: self.endpoints,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DatabasePool;
    struct TelemetrySink;

    #[test]
    fn sentinel_aborts_boot_when_required_capability_is_missing() {
        let endpoint = EndpointDescriptor {
            method: "POST",
            path: "/v1/sync",
            access: Access::Requires("sync:write"),
            required_capabilities: vec![
                ServiceCapability::of::<DatabasePool>(),
                ServiceCapability::of::<TelemetrySink>(),
            ],
        };

        let result = ServiceBuilder::new()
            .provide::<DatabasePool>()
            .register_endpoint(endpoint)
            .build();

        assert_eq!(
            result,
            Err(SentinelBootError {
                method: "POST",
                path: "/v1/sync",
                missing_capability: std::any::type_name::<TelemetrySink>(),
            })
        );
    }

    #[test]
    fn sentinel_succeeds_when_all_capabilities_are_provided() {
        let endpoint = EndpointDescriptor {
            method: "GET",
            path: "/v1/health",
            access: Access::Public,
            required_capabilities: vec![ServiceCapability::of::<DatabasePool>()],
        };

        let service = ServiceBuilder::new()
            .provide::<DatabasePool>()
            .register_endpoint(endpoint)
            .build();

        assert!(service.is_ok());
    }

    fn secured_service() -> Result<VerifiedService, SentinelBootError> {
        ServiceBuilder::new()
            .register_endpoint(EndpointDescriptor {
                method: "GET",
                path: "/v1/health",
                access: Access::Public,
                required_capabilities: vec![],
            })
            .register_endpoint(EndpointDescriptor {
                method: "POST",
                path: "/v1/orders",
                access: Access::Requires("orders:write"),
                required_capabilities: vec![],
            })
            .build()
    }

    #[endpoint(
        method = "POST",
        path = "/v1/orders",
        requires = "orders:write",
        capabilities(DatabasePool)
    )]
    #[allow(dead_code, reason = "only the generated descriptor is exercised")]
    fn create_order() {}

    #[test]
    fn endpoint_macro_generates_a_descriptor() {
        let descriptor = create_order_endpoint();
        assert_eq!(descriptor.method, "POST");
        assert_eq!(descriptor.path, "/v1/orders");
        assert_eq!(descriptor.access, Access::Requires("orders:write"));
        assert_eq!(
            descriptor.required_capabilities,
            vec![ServiceCapability::of::<DatabasePool>()]
        );
    }

    #[test]
    fn authorize_request_matches_templates_and_prefers_literals() -> Result<(), SentinelBootError> {
        let route = |method, path, access| EndpointDescriptor {
            method,
            path,
            access,
            required_capabilities: vec![],
        };
        let service = ServiceBuilder::new()
            .register_endpoint(route(
                "GET",
                "/v1/orders/{id}",
                Access::Requires("orders:read"),
            ))
            .register_endpoint(route("GET", "/v1/orders/new", Access::Public))
            .register_endpoint(route(
                "GET",
                "/files/{*rest}",
                Access::Requires("files:read"),
            ))
            .register_endpoint(route("GET", "/", Access::Public))
            .build()?;

        assert_eq!(
            service.authorize_request("GET", "/v1/orders/42", &["orders:read"]),
            Ok(())
        );
        assert_eq!(
            service.authorize_request("GET", "/v1/orders/42", &[]),
            Err(AccessError::MissingPermission("orders:read"))
        );
        assert_eq!(
            service.authorize_request("GET", "/v1/orders/new", &[]),
            Ok(())
        );
        assert_eq!(
            service.authorize_request("GET", "/files/a/b/c", &["files:read"]),
            Ok(())
        );
        assert_eq!(service.authorize_request("GET", "/", &[]), Ok(()));
        for unknown in ["/v1/orders", "/v1/orders/42/items", "/nope"] {
            assert_eq!(
                service.authorize_request("GET", unknown, &["orders:read"]),
                Err(AccessError::UnknownEndpoint),
                "{unknown}"
            );
        }
        assert_eq!(
            service.authorize_request("POST", "/v1/orders/42", &["orders:read"]),
            Err(AccessError::UnknownEndpoint)
        );
        Ok(())
    }

    fn route(method: &'static str, path: &'static str, access: Access) -> EndpointDescriptor {
        EndpointDescriptor {
            method,
            path,
            access,
            required_capabilities: vec![],
        }
    }

    #[test]
    fn non_canonical_paths_are_denied_before_matching() -> Result<(), SentinelBootError> {
        let service = ServiceBuilder::new()
            .register_endpoint(route("GET", "/v1/orders/{id}", Access::Public))
            .register_endpoint(route(
                "GET",
                "/v1/orders/admin",
                Access::Requires("admin:all"),
            ))
            .build()?;
        for bad in [
            "/v1/orders/admin/",
            "/v1/orders/%61dmin",
            "/v1/orders/%2Fadmin",
            "/v1/orders//admin",
            "//v1/orders/admin",
            "/v1/orders/../admin",
            "/v1/orders/./admin",
            "/v1/orders/%zz",
            "/v1/orders/%4",
            "v1/orders/admin",
            "",
        ] {
            assert_eq!(
                service.authorize_request("GET", bad, &[]),
                Err(AccessError::NonCanonicalPath),
                "{bad:?}"
            );
        }
        // An escape that is plain data stays valid.
        assert_eq!(
            service.authorize_request("GET", "/v1/orders/a%20b", &[]),
            Ok(())
        );
        Ok(())
    }

    #[test]
    fn most_specific_route_wins_whatever_the_registration_order() -> Result<(), SentinelBootError> {
        let permissive = route("GET", "/v1/{kind}/{id}", Access::Public);
        let restricted = route("GET", "/v1/orders/{id}", Access::Requires("orders:read"));
        for endpoints in [
            [permissive.clone(), restricted.clone()],
            [restricted, permissive],
        ] {
            let mut builder = ServiceBuilder::new();
            for endpoint in endpoints {
                builder = builder.register_endpoint(endpoint);
            }
            let service = builder.build()?;
            assert_eq!(
                service.authorize_request("GET", "/v1/orders/5", &[]),
                Err(AccessError::MissingPermission("orders:read"))
            );
            assert_eq!(service.authorize_request("GET", "/v1/users/5", &[]), Ok(()));
        }
        Ok(())
    }

    #[test]
    fn equally_specific_routes_must_all_pass_and_params_need_a_value()
    -> Result<(), SentinelBootError> {
        let service = ServiceBuilder::new()
            .register_endpoint(route("GET", "/a/{x}", Access::Public))
            .register_endpoint(route("GET", "/a/{y}", Access::Requires("a:read")))
            .register_endpoint(route("GET", "/{id}", Access::Public))
            .build()?;
        assert_eq!(
            service.authorize_request("GET", "/a/1", &[]),
            Err(AccessError::MissingPermission("a:read"))
        );
        assert_eq!(
            service.authorize_request("GET", "/a/1", &["a:read"]),
            Ok(())
        );
        assert_eq!(
            service.authorize_request("GET", "/", &[]),
            Err(AccessError::UnknownEndpoint)
        );
        Ok(())
    }

    #[test]
    fn verified_service_lists_registered_endpoints() -> Result<(), SentinelBootError> {
        let service = secured_service()?;
        let routes: Vec<_> = service
            .endpoints()
            .iter()
            .map(|e| (e.method, e.path))
            .collect();
        assert_eq!(routes, [("GET", "/v1/health"), ("POST", "/v1/orders")]);
        Ok(())
    }

    #[test]
    fn authorize_allows_public_and_granted_and_denies_the_rest() -> Result<(), SentinelBootError> {
        let service = secured_service()?;

        assert_eq!(service.authorize("GET", "/v1/health", &[]), Ok(()));
        assert_eq!(
            service.authorize("POST", "/v1/orders", &["orders:write"]),
            Ok(())
        );
        assert_eq!(
            service.authorize("POST", "/v1/orders", &["orders:read"]),
            Err(AccessError::MissingPermission("orders:write"))
        );
        assert_eq!(
            service.authorize("DELETE", "/v1/orders", &["orders:write"]),
            Err(AccessError::UnknownEndpoint)
        );
        Ok(())
    }
}
