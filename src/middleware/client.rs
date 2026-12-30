//! Who is calling, seen from the network: address, HTTPS and the global rate limit.

use crate::errors::ApiError;
use crate::security::limiter;
use crate::state::AppState;
use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::Response;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

#[derive(Debug, Clone, Copy)]
pub struct ClientIp(pub IpAddr);

impl std::fmt::Display for ClientIp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            // One subscriber usually holds a whole /64; limiting single addresses would be useless.
            IpAddr::V6(v6) => {
                let s = v6.segments();
                write!(f, "{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
            }
            IpAddr::V4(v4) => v4.fmt(f),
        }
    }
}

impl<S: Sync> FromRequestParts<S> for ClientIp {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, ApiError> {
        parts
            .extensions
            .get::<ClientIp>()
            .copied()
            .ok_or_else(|| ApiError::internal("client middleware missing"))
    }
}

/// The proxy appends the real peer, so only the last entry can be trusted.
fn forwarded_ip(headers: &HeaderMap) -> Option<IpAddr> {
    headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()?
        .to_str()
        .ok()?
        .rsplit(',')
        .next()?
        .trim()
        .parse()
        .ok()
}

pub async fn identify(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |c| c.0.ip());
    let mut ip = peer;
    if state.config.trust_proxy {
        let headers = request.headers();
        ip = forwarded_ip(headers).unwrap_or(peer);
        let https = headers
            .get("x-forwarded-proto")
            .is_some_and(|v| v.as_bytes() == b"https");
        if !https && !request.uri().path().starts_with("/health") {
            return Err(ApiError::forbidden("https_required", "use HTTPS"));
        }
    }
    let client = ClientIp(ip);
    state.limit(limiter::GLOBAL, client)?;
    request.extensions_mut().insert(client);
    Ok(next.run(request).await)
}
