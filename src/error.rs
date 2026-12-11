//! Errors of a request and how they are answered: the kinds, their HTTP status, and which
//! kind a database error is. Nothing here talks to the database.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not signed in")]
    Unauthorized,
    #[error("you don't have permission to do that")]
    Forbidden,
    #[error("not found")]
    NotFound,
    /// A rule was violated; the message is presentable to the user.
    #[error("{0}")]
    Rule(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    BadRequest(String),
    #[error("too many attempts, try again later")]
    TooManyRequests,
    /// An upload is larger than the limit; the message names the limit.
    #[error("{0}")]
    TooLarge(String),
    /// The pool is exhausted or a lock was not available in time; trying again helps.
    #[error("the server is busy, try again in a moment")]
    Busy,
    #[error("internal error")]
    Internal(#[source] anyhow::Error),
}

impl AppError {
    pub fn internal(msg: &str) -> Self {
        AppError::Internal(anyhow::anyhow!(msg.to_string()))
    }

    pub fn status(&self) -> StatusCode {
        match self {
            AppError::Unauthorized => StatusCode::UNAUTHORIZED,
            AppError::Forbidden => StatusCode::FORBIDDEN,
            AppError::NotFound => StatusCode::NOT_FOUND,
            AppError::Rule(_) => StatusCode::UNPROCESSABLE_ENTITY,
            AppError::Conflict(_) => StatusCode::CONFLICT,
            AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
            AppError::TooManyRequests => StatusCode::TOO_MANY_REQUESTS,
            AppError::TooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
            AppError::Busy => StatusCode::SERVICE_UNAVAILABLE,
            AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// What the person reads. The cause of an internal error is logged, never shown.
    pub fn message(&self) -> String {
        match self {
            AppError::Internal(_) => "Something went wrong".to_string(),
            other => presentable(&other.to_string()),
        }
    }
}

/// The error a database error with this SQLSTATE stands for; None when it is nothing the
/// caller could have caused or can mend (an internal error).
///
/// 42501 is what `deny()` and row level security raise, P0001 a rule stated by a function
/// (`raise exception`), P0002 "no such object", 23505 a unique constraint, 55P03 a
/// `lock_timeout` that ran out (trying again helps), and class 22 invalid input: a bad
/// uuid, a number out of range, a bad date.
pub fn from_sqlstate(
    code: Option<&str>,
    message: &str,
    constraint: Option<&str>,
) -> Option<AppError> {
    Some(match code? {
        "42501" => AppError::Forbidden,
        "P0001" => AppError::Rule(presentable(message)),
        "P0002" => AppError::NotFound,
        "23505" => AppError::Conflict(conflict_message(constraint)),
        "55P03" => AppError::Busy,
        c if c.len() == 5 && c.starts_with("22") => AppError::BadRequest(message.to_string()),
        _ => return None,
    })
}

impl From<anyhow::Error> for AppError {
    fn from(e: anyhow::Error) -> Self {
        AppError::Internal(e)
    }
}

/// Capitalises a database rule message for display.
pub fn presentable(msg: &str) -> String {
    let mut c = msg.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => "That is not allowed".into(),
    }
}

pub fn conflict_message(constraint: Option<&str>) -> String {
    match constraint {
        Some("column_def_name") => "A column with this name already exists".into(),
        Some("principal_name_key") => "This name is already taken".into(),
        Some("tag_name") => "A tag with this name already exists in this space".into(),
        _ => "This already exists".into(),
    }
}

/// Marker put on error responses so the error-page layer can render a full page for
/// navigations, while fragments and the API keep the short body.
#[derive(Clone, Debug)]
pub struct ErrorMarker {
    pub status: StatusCode,
    pub message: String,
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status();
        if let AppError::Internal(e) = &self {
            tracing::error!(error = ?e, "internal error");
        }
        let message = self.message();
        let mut res = (status, message.clone()).into_response();
        res.extensions_mut().insert(ErrorMarker { status, message });
        res
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[cfg(test)]
#[path = "error_tests.rs"]
mod tests;
