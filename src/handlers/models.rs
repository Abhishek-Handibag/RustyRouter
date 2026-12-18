use axum::{Json, extract::State};

use crate::{
    models::{Model, ModelList},
    providers::openai::OpenAiProvider,
};

/// List the model configured for this gateway.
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
pub async fn list_models(State(provider): State<OpenAiProvider>) -> Json<ModelList> {
    Json(ModelList {
        object: "list",
        data: vec![Model {
            id: provider.model_name().to_owned(),
            object: "model",
            created: 0,
            owned_by: "openai",
        }],
    })
}
