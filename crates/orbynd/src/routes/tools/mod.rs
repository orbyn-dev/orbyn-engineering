//! Tool HTTP routes (local artifact inspection and private security reviews).

mod inspect;
mod security_review;

use axum::Router;

use crate::http::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .merge(inspect::routes())
        .merge(security_review::routes())
}
