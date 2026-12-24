use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("sign in first")]
    Unauthorized,
    #[error("only the Keeper can do that")]
    Forbidden,
    #[error("that isn't here any more")]
    NotFound,
    #[error("{0}")]
    BadRequest(String),
    /// The password was right; two-step sign-in wants a code as well.
    #[error("{0}")]
    NeedCode(String),
    /// This sign-in waits for its person's PIN (a shared device).
    #[error("enter your PIN first")]
    Locked,
    /// A Keeper looking as someone else (look.rs): nothing is changed.
    #[error("this is only a preview, nothing is changed or saved")]
    OnlyLooking,
    #[error("too many tries, wait {0} and try again")]
    TooMany(String),
    #[error("the server had trouble with its database. Try again in a moment")]
    Db(#[from] sqlx::Error),
    #[error("something went wrong on the server. Try again in a moment")]
    Other(#[from] anyhow::Error),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self {
            ApiError::Unauthorized => StatusCode::UNAUTHORIZED,
            ApiError::Forbidden => StatusCode::FORBIDDEN,
            ApiError::OnlyLooking => StatusCode::FORBIDDEN,
            ApiError::NotFound => StatusCode::NOT_FOUND,
            ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ApiError::NeedCode(_) => StatusCode::BAD_REQUEST,
            ApiError::Locked => StatusCode::LOCKED,
            ApiError::TooMany(_) => StatusCode::TOO_MANY_REQUESTS,
            ApiError::Db(e) => {
                tracing::error!("database: {e}");
                StatusCode::INTERNAL_SERVER_ERROR
            }
            ApiError::Other(e) => {
                tracing::error!("{e:#}");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        let mut body = serde_json::json!({ "error": self.to_string() });
        if matches!(self, ApiError::NeedCode(_)) {
            body["two_step"] = true.into();
        }
        (status, Json(body))
            .into_response()
    }
}
