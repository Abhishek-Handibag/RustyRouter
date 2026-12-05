
use axum::{
    routing::get,
    Router,
};

use tracing_subscriber::EnvFilter;

// Tokio starts the asynchronous runtime for our application.
#[tokio::main]
async fn main() -> Result<(), std::io::Error> {

    // Initialize structured logging.
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info"));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .init();

    // Register our HTTP endpoints.
    let app = Router::new()
        .route("/health", get(health));

    // Create a TCP listener.
    let listener =
        tokio::net::TcpListener::bind("127.0.0.1:8080").await?;

    tracing::info!("RustyRouter is running on port 8080");

    // Start the Axum HTTP server.
    axum::serve(listener, app).await
}

// Health-check endpoint.
async fn health() -> &'static str {
    "RustyRouter is healthy!"
}
