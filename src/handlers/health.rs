/// Readiness endpoint used by local checks and deployment probes.
#[utoipa::path(
    get,
    path = "/health",
    responses((status = 200, description = "Service health status", body = String))
)]
pub async fn health() -> &'static str {
    "RustyRouter is healthy!"
}
