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

    let config = config::Config::from_env()?;
    config.validate()?;
    let gateway_auth_configured = config.gateway_api_key.is_some();
    let openai_configured = config.openai_api_key.is_some();
    let gemini_configured = config.gemini_api_key.is_some() && config.gemini_model.is_some();
    let anthropic_configured =
        config.anthropic_api_key.is_some() && config.anthropic_model.is_some();
    let max_completion_tokens = config.max_completion_tokens;
    let runtime = config.runtime.clone();
    let gateway_auth = GatewayAuth::new(config.gateway_api_key.as_deref());
    let provider = providers::router::ProviderRouter::new(config).map_err(std::io::Error::other)?;
    let listener = tokio::net::TcpListener::bind((runtime.host.as_str(), runtime.port)).await?;
    let address = listener.local_addr()?;
    tracing::info!(
        %address,
        gateway_auth_configured,
        openai_configured,
        gemini_configured,
        anthropic_configured,
        max_completion_tokens,
        upstream_connect_timeout_seconds = runtime.upstream_connect_timeout.as_secs(),
        upstream_request_timeout_seconds = runtime.upstream_request_timeout.as_secs(),
        request_body_limit_bytes = runtime.max_request_body_bytes,
        upstream_response_limit_bytes = runtime.max_upstream_response_bytes,
        sse_frame_limit_bytes = runtime.max_sse_frame_bytes,
        "RustyRouter startup configuration"
    );
    axum::serve(
        listener,
        app::router(provider, gateway_auth, runtime.max_request_body_bytes),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    {
        let terminate = async {
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("failed to install SIGTERM handler")
                .recv()
                .await;
        };
        tokio::select! {
            _ = ctrl_c => {},
            _ = terminate => {},
        }
    }

    #[cfg(not(unix))]
    ctrl_c.await;

    tracing::info!("Shutdown signal received; stopping the server gracefully");
}
