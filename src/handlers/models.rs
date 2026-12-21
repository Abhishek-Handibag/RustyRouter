use axum::{Json, extract::State};

use crate::{
    models::{Model, ModelList},
    providers::router::ProviderRouter,
};

/// List models configured for this gateway.
#[utoipa::path(
    get,
    path = "/v1/models",
    security(("gateway_bearer" = [])),
    responses(
        (status = 200, description = "Configured models available through this gateway", body = ModelList),
        (status = 401, description = "Missing or invalid bearer token", body = crate::errors::ErrorEnvelope),
        (status = 503, description = "Gateway authentication is not configured", body = crate::errors::ErrorEnvelope)
    )
)]
pub async fn list_models(State(provider): State<ProviderRouter>) -> Json<ModelList> {
    Json(ModelList {
        object: "list",
        data: provider
            .available_models()
            .into_iter()
            .map(|(id, owned_by)| Model {
                id,
                object: "model",
                created: 0,
                owned_by,
            })
            .collect(),
    })
}
