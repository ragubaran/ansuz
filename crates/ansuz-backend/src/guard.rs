//! Salvo integration: [`AccessGuard`] enforces a [`VerifiedService`] on every request.
//!
//! Mount an authentication hoop that injects [`Granted`] into the depot, then the guard:
//!
//! ```ignore
//! Router::new().hoop(login).hoop(AccessGuard::new(service)).push(routes)
//! ```
//!
//! A request whose route was not registered with Ansuz, whose caller lacks the required
//! permission, or whose path is not in canonical form, gets `403 Forbidden`. Salvo itself still
//! answers `404` for paths with no route.
//!
//! [`AccessGuard`] re-reads the URL, so it is a deny-by-default net. For exact enforcement, also put
//! a [`RouteGuard`] on each route: it carries the endpoint's own access and runs on whichever route
//! Salvo actually matched, so the two cannot disagree about the path.

use std::sync::Arc;

use salvo::{Depot, FlowCtrl, Handler, Request, Response, async_trait, http::StatusCode};

use crate::{Access, EndpointDescriptor, VerifiedService, check};

/// Permissions the caller holds. An authentication hoop injects this before [`AccessGuard`] runs;
/// without it the caller holds nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Granted(pub Vec<String>);

/// Salvo hoop that applies [`VerifiedService::authorize_request`] to every request.
#[derive(Debug, Clone)]
pub struct AccessGuard {
    service: Arc<VerifiedService>,
}

impl AccessGuard {
    /// Wraps a boot-verified service.
    #[must_use]
    pub fn new(service: VerifiedService) -> Self {
        Self {
            service: Arc::new(service),
        }
    }
}

#[async_trait]
impl Handler for AccessGuard {
    async fn handle(
        &self,
        req: &mut Request,
        depot: &mut Depot,
        res: &mut Response,
        ctrl: &mut FlowCtrl,
    ) {
        let granted: Vec<&str> = depot
            .get_typed::<Granted>()
            .map_or_default(|g| g.0.iter().map(String::as_str).collect());
        if self
            .service
            .authorize_request(req.method().as_str(), req.uri().path(), &granted)
            .is_err()
        {
            res.status_code(StatusCode::FORBIDDEN);
            res.render("forbidden");
            ctrl.skip_rest();
        }
    }
}

/// Salvo hoop that enforces one endpoint's [`Access`] on the route it is attached to.
///
/// ```ignore
/// Router::with_path("v1/orders/{id}")
///     .hoop(RouteGuard::from(&get_order_endpoint()))
///     .get(get_order)
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteGuard {
    access: Access,
}

impl RouteGuard {
    /// Guards a route with `access`.
    #[must_use]
    pub const fn new(access: Access) -> Self {
        Self { access }
    }
}

impl From<&EndpointDescriptor> for RouteGuard {
    fn from(endpoint: &EndpointDescriptor) -> Self {
        Self::new(endpoint.access)
    }
}

#[async_trait]
impl Handler for RouteGuard {
    async fn handle(
        &self,
        _req: &mut Request,
        depot: &mut Depot,
        res: &mut Response,
        ctrl: &mut FlowCtrl,
    ) {
        let granted: Vec<&str> = depot
            .get_typed::<Granted>()
            .map_or_default(|g| g.0.iter().map(String::as_str).collect());
        if check(self.access, &granted).is_err() {
            res.status_code(StatusCode::FORBIDDEN);
            res.render("forbidden");
            ctrl.skip_rest();
        }
    }
}

#[cfg(test)]
mod tests {
    use salvo::{Router, Service, handler, test::TestClient};

    use super::*;
    use crate::{Access, EndpointDescriptor, SentinelBootError, ServiceBuilder};

    #[handler]
    fn ok() -> &'static str {
        "ok"
    }

    #[handler]
    fn login(req: &mut Request, depot: &mut Depot) {
        let granted = req
            .header::<String>("x-permissions")
            .map_or_default(|v| v.split(',').map(str::to_owned).collect());
        depot.insert_typed(Granted(granted));
    }

    fn app() -> Result<Service, SentinelBootError> {
        let route = |path, access| EndpointDescriptor {
            method: "GET",
            path,
            access,
            required_capabilities: vec![],
        };
        let verified = ServiceBuilder::new()
            .register_endpoint(route("/v1/health", Access::Public))
            .register_endpoint(route("/v1/orders/{id}", Access::Requires("orders:read")))
            .build()?;
        let router = Router::new()
            .hoop(login)
            .hoop(AccessGuard::new(verified))
            .push(Router::with_path("v1/health").get(ok))
            .push(Router::with_path("v1/orders/{id}").get(ok))
            .push(Router::with_path("v1/unregistered").get(ok));
        Ok(Service::new(router))
    }

    async fn status(
        service: &Service,
        path: &str,
        permissions: Option<&str>,
    ) -> Option<StatusCode> {
        let mut request = TestClient::get(format!("http://127.0.0.1:5801{path}"));
        if let Some(p) = permissions {
            request = request.add_header("x-permissions", p, true);
        }
        request.send(service).await.status_code
    }

    #[tokio::test]
    async fn guard_allows_public_and_granted_and_denies_everything_else()
    -> Result<(), SentinelBootError> {
        let service = app()?;

        assert_eq!(
            status(&service, "/v1/health", None).await,
            Some(StatusCode::OK)
        );
        assert_eq!(
            status(&service, "/v1/orders/42", Some("orders:read,x:y")).await,
            Some(StatusCode::OK)
        );
        assert_eq!(
            status(&service, "/v1/orders/42", None).await,
            Some(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            status(&service, "/v1/orders/42", Some("orders:write")).await,
            Some(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            status(&service, "/v1/unregistered", Some("orders:read")).await,
            Some(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            status(&service, "/nowhere", None).await,
            Some(StatusCode::NOT_FOUND)
        );
        Ok(())
    }

    #[tokio::test]
    async fn guard_denies_paths_the_router_might_read_differently() -> Result<(), SentinelBootError>
    {
        let service = app()?;
        // Dot segments are covered in the matcher tests: the test client resolves them first.
        for path in ["/v1/orders/42/", "/v1/orders/%34%32", "//v1/health"] {
            assert_eq!(
                status(&service, path, Some("orders:read")).await,
                Some(StatusCode::FORBIDDEN),
                "{path}"
            );
        }
        Ok(())
    }

    #[handler]
    fn admin_page() -> &'static str {
        "admin"
    }

    #[handler]
    fn item_page() -> &'static str {
        "item"
    }

    #[tokio::test]
    async fn route_guard_protects_the_route_salvo_matched_however_the_path_is_spelled() {
        use salvo::test::ResponseExt;

        let router = Router::new()
            .hoop(login)
            .push(
                Router::with_path("v1/orders/admin")
                    .hoop(RouteGuard::new(Access::Requires("admin:all")))
                    .get(admin_page),
            )
            .push(Router::with_path("v1/orders/{id}").get(item_page));
        let service = Service::new(router);

        for path in [
            "/v1/orders/admin",
            "/v1/orders/%61dmin",
            "/v1/orders/admin/",
        ] {
            let mut res = TestClient::get(format!("http://127.0.0.1:5801{path}"))
                .send(&service)
                .await;
            let body = res.take_string().await.unwrap_or_default();
            assert_ne!(
                body, "admin",
                "{path} reached the admin page without permission"
            );
        }

        let mut res = TestClient::get("http://127.0.0.1:5801/v1/orders/admin")
            .add_header("x-permissions", "admin:all", true)
            .send(&service)
            .await;
        assert_eq!(res.take_string().await.unwrap_or_default(), "admin");
    }

    #[test]
    fn route_guard_takes_its_access_from_the_endpoint_descriptor() {
        let descriptor = EndpointDescriptor {
            method: "GET",
            path: "/x",
            access: Access::Public,
            required_capabilities: vec![],
        };
        assert_eq!(
            RouteGuard::from(&descriptor),
            RouteGuard::new(Access::Public)
        );
    }
}
