use axum::{
    Json,
    extract::{Path, State},
};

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

/// Get one configured gateway model by its advertised ID.
#[utoipa::path(
    get,
    path = "/v1/models/{model_id}",
    params(("model_id" = String, Path, description = "Model ID from GET /v1/models; URL-encode provider prefixes containing a slash")),
    security(("gateway_bearer" = [])),
    responses(
        (status = 200, description = "Configured model", body = Model),
        (status = 401, description = "Missing or invalid bearer token", body = crate::errors::ErrorEnvelope),
        (status = 404, description = "Model is not configured on this gateway", body = crate::errors::ErrorEnvelope),
        (status = 503, description = "Gateway authentication is not configured", body = crate::errors::ErrorEnvelope)
    )
)]
pub async fn get_model(
    Path(model_id): Path<String>,
    State(provider): State<ProviderRouter>,
) -> Result<Json<Model>, crate::errors::ApiError> {
    let model = provider
        .available_models()
        .into_iter()
        .find(|(id, _)| id == &model_id)
        .map(|(id, owned_by)| Model {
            id,
            object: "model",
            created: 0,
            owned_by,
        })
        .ok_or_else(crate::errors::ApiError::model_not_found)?;

    Ok(Json(model))
}
