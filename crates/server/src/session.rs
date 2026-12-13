//! Authentication without starting a game connection. The browser shell can sign in while
//! the renderer downloads; the resulting token goes through the normal checked WebSocket
//! handshake when the game is ready. This never seats a player or changes a world. Accounts are
//! the control plane's: a node asks it over its control link, a control server itself.

use std::sync::Arc;

use axum::Json;
use axum::extract::{FromRef, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use integra_cluster::{ControlReply, ControlRequest};
use integra_protocol::{Auth, Refusal};
use serde_json::json;

use crate::fleet::ControlLink;
use crate::proxies::ClientAddr;
use crate::{AppState, ControlState, net::Guard};

#[derive(Clone)]
pub(crate) struct SessionState {
    control: ControlLink,
    guard: Arc<Guard>,
}

impl<C> FromRef<AppState<C>> for SessionState {
    fn from_ref(state: &AppState<C>) -> Self {
        Self { control: state.fleet.control.clone(), guard: state.guard.clone() }
    }
}

impl FromRef<ControlState> for SessionState {
    fn from_ref(state: &ControlState) -> Self {
        Self { control: state.control.clone(), guard: state.guard.clone() }
    }
}

pub async fn authenticate(
    State(state): State<SessionState>,
    ClientAddr(client): ClientAddr,
    Json(auth): Json<Auth>,
) -> Response {
    let slot = state.guard.connect(client);
    let response = if slot.is_none() {
        (StatusCode::TOO_MANY_REQUESTS, Json(json!({ "error": "too many connections from your address" })))
            .into_response()
    } else {
        match state.control.call(&ControlRequest::Authenticate { auth, address: client }).await {
            Ok(ControlReply::SignedIn(account)) => Json(json!({
                "account": account.name,
                "token": account.token,
                "characters": account.characters.len(),
            }))
            .into_response(),
            Ok(ControlReply::Refused { kind, reason }) => {
                let status = match kind {
                    Refusal::BadName => StatusCode::BAD_REQUEST,
                    _ => StatusCode::UNAUTHORIZED,
                };
                (status, Json(json!({ "error": reason }))).into_response()
            }
            Ok(other) => {
                (StatusCode::BAD_GATEWAY, Json(json!({ "error": format!("the control plane answered {other:?}") })))
                    .into_response()
            }
            Err(error) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "error": error }))).into_response(),
        }
    };
    let mut response = response;
    response.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}
