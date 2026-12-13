mod app;
mod errors;
mod handlers;
mod models;
mod openapi;

use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), std::io::Error> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
    tracing::info!("RustyRouter is running on port 8080");
    axum::serve(listener, app::router()).await
}
