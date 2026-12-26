mod app;
mod config;
mod errors;
mod handlers;
mod limits;
mod middleware;
mod models;
mod observability;
mod openapi;
mod providers;

use middleware::auth::GatewayAuth;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), std::io::Error> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let config = config::Config::from_env();
    let gateway_auth = GatewayAuth::new(config.gateway_api_key.as_deref());
    let provider = providers::router::ProviderRouter::new(config).map_err(std::io::Error::other)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
    tracing::info!("RustyRouter is running on port 8080");
    axum::serve(listener, app::router(provider, gateway_auth)).await
}
