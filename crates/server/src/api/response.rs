//! HTTP response policies shared by authenticated endpoints.

use axum::{
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};

/// Prevent private data from entering browser or shared caches.
/// Apply the policy after conversion so status and other headers survive.
pub(super) fn private(value: impl IntoResponse) -> Response {
    let mut response = value.into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}
