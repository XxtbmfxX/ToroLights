use serde::Serialize;
use torolights_common::ApiError;

/// What the interface receives when a command fails. Codes are listed in `docs/api.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppError {
    pub code: String,
    pub message: String,
}

impl AppError {
    pub fn new(code: &str, message: &str) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<ApiError> for AppError {
    fn from(error: ApiError) -> Self {
        let code = match serde_json::to_value(error.code) {
            Ok(serde_json::Value::String(code)) => code,
            _ => "internal".into(),
        };
        Self {
            code,
            message: error.message,
        }
    }
}

impl From<reqwest::Error> for AppError {
    fn from(error: reqwest::Error) -> Self {
        // `without_url` keeps addresses out of messages that may end up in a screenshot or a log.
        let code = if error.is_timeout() && !error.is_connect() {
            "timeout"
        } else if error.is_decode() {
            "internal"
        } else {
            "server_unreachable"
        };
        Self::new(code, &error.without_url().to_string())
    }
}
