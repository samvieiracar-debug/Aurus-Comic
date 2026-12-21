use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

#[derive(Debug)]
pub struct Erro(Response);

impl Erro {
    pub fn novo(status: StatusCode, mensagem: &str) -> Self {
        Self((status, Json(json!({ "error": mensagem }))).into_response())
    }

    pub fn invalido(mensagem: &str) -> Self {
        Self::novo(StatusCode::BAD_REQUEST, mensagem)
    }

    pub fn login() -> Self {
        Self::novo(
            StatusCode::UNAUTHORIZED,
            "Entre na sua conta para continuar.",
        )
    }

    pub fn negado() -> Self {
        Self::novo(
            StatusCode::FORBIDDEN,
            "Sua conta não tem permissão para esta ação.",
        )
    }

    pub fn ausente(mensagem: &str) -> Self {
        Self::novo(StatusCode::NOT_FOUND, mensagem)
    }

    pub fn interno() -> Self {
        Self::novo(
            StatusCode::INTERNAL_SERVER_ERROR,
            "A estante não conseguiu concluir a operação.",
        )
    }
}

impl IntoResponse for Erro {
    fn into_response(self) -> Response {
        self.0
    }
}

impl From<Response> for Erro {
    fn from(response: Response) -> Self {
        Self(response)
    }
}

impl From<rusqlite::Error> for Erro {
    fn from(error: rusqlite::Error) -> Self {
        eprintln!("Falha do SQLite: {error}");
        Self::interno()
    }
}

pub type Resultado<T> = Result<T, Erro>;
