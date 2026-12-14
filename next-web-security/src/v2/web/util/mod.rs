//! What a reverse proxy says about the request it forwards.
//!
//! A deployment usually terminates TLS at a load balancer or a reverse proxy, and
//! the application then sees a plain HTTP request whose `X-Forwarded-Proto`,
//! `X-Forwarded-Port` and `X-Forwarded-Host` headers describe what the client
//! actually used. Those headers are only worth reading when the peer that sent
//! them is the proxy: a client that reaches the application directly can send the
//! same headers, so trusting them unconditionally turns the `ssl` filter and the
//! `Secure` attribute of the session cookie into decoration.
//!
//! [`ForwardedHeaders`] is that policy. It holds the peers that may speak for a
//! client — by address or by network — and answers what the request used, or
//! `None` when the caller has to fall back to what the request itself says.

/// What a reverse proxy says about the request it forwards.
pub mod forwarded_headers;
