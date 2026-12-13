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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::plane::ControlService;
    use integra_control::Control;
    use integra_toy::Toy;

    async fn request(state: &SessionState, auth: Auth) -> (StatusCode, serde_json::Value) {
        let response = authenticate(State(state.clone()), ClientAddr("127.0.0.1".parse().unwrap()), Json(auth)).await;
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    /// A standalone server's control plane, in memory, and the way to it.
    fn standalone() -> (Control<Toy>, SessionState) {
        let control = Control::<Toy>::open(crate::standalone_config::<Toy>(&crate::Args::for_tests(), None))
            .expect("the control plane opens");
        let (caller, _pushes) = integra_cluster::control_link::pair(ControlService::new(control.clone()));
        (control, SessionState { control: ControlLink::fixed(caller), guard: Guard::new(0, 1) })
    }

    #[tokio::test]
    async fn shell_token_resumes_the_same_account_without_a_game_connection() {
        let (control, state) = standalone();
        let auth = Auth::Enter { name: "newcomer".into(), password: "a good password".into() };
        let (status, signed_in) = request(&state, auth).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(signed_in["characters"], 0);
        let (status, resumed) = request(&state, Auth::Token(signed_in["token"].as_str().unwrap().into())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(resumed["account"], signed_in["account"]);
        assert_eq!(control.count(), 1);
        let (status, _) =
            request(&state, Auth::Enter { name: "newcomer".into(), password: "wrong password".into() }).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn invalid_credentials_and_address_limits_are_uncacheable() {
        let (control, state) = standalone();
        let (status, _) = request(&state, Auth::Token("expired".into())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _) = request(&state, Auth::Enter { name: "!".into(), password: "a good password".into() }).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let slot = state.guard.connect("127.0.0.1".parse().unwrap()).unwrap();
        let (status, _) = request(&state, Auth::Token("expired".into())).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        drop(slot);
        assert_eq!(control.count(), 0);
    }
}
