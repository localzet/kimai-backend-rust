use axum::{
    extract::{
        ws::{Message, WebSocket},
        Query, State, WebSocketUpgrade,
    },
    response::Response,
    routing::get,
    Router,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::auth::verify_token;

pub type BroadcastSender = broadcast::Sender<BroadcastMessage>;

#[derive(Debug, Clone)]
pub struct BroadcastMessage {
    pub user_id: Uuid,
    pub message_type: String,
    pub payload: serde_json::Value,
}

pub fn routes(pool: PgPool, broadcast_tx: BroadcastSender) -> Router {
    Router::new()
        .route("/api/ws", get(websocket_handler))
        .with_state((pool, broadcast_tx))
}

#[derive(Deserialize)]
struct WsQuery {
    token: String,
}

async fn websocket_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<WsQuery>,
    State((pool, broadcast_tx)): State<(PgPool, BroadcastSender)>,
) -> Response {
    let secret = std::env::var("JWT_SECRET")
        .unwrap_or_else(|_| "your-secret-key-change-in-production".to_string());

    let claims = match verify_token(&query.token, &secret) {
        Ok(c) => c,
        Err(_) => {
            return Response::builder()
                .status(401)
                .body("Invalid token".into())
                .unwrap();
        }
    };

    let user_id = match Uuid::parse_str(&claims.user_id) {
        Ok(id) => id,
        Err(_) => {
            return Response::builder()
                .status(400)
                .body("Invalid user ID".into())
                .unwrap();
        }
    };

    ws.on_upgrade(move |socket| handle_socket(socket, user_id, pool, broadcast_tx))
}

async fn handle_socket(
    socket: WebSocket,
    user_id: Uuid,
    pool: PgPool,
    broadcast_tx: BroadcastSender,
) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = broadcast_tx.subscribe();

    // Send initial connection message
    let _ = sender
        .send(Message::Text(
            json!({
                "type": "connected",
                "user_id": user_id.to_string()
            })
            .to_string(),
        ))
        .await;

    // Spawn task to forward broadcast messages to this client
    let mut send_task = tokio::spawn(async move {
        while let Ok(msg) = rx.recv().await {
            // Only send messages for this user
            if msg.user_id == user_id {
                let json_msg = json!({
                    "type": msg.message_type,
                    "payload": msg.payload
                });
                if sender.send(Message::Text(json_msg.to_string())).await.is_err() {
                    break;
                }
            }
        }
    });

    // Handle incoming messages from client (ping/pong, etc.)
    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            match msg {
                Message::Close(_) => {
                    break;
                }
                Message::Ping(ping) => {
                    // Echo pong back
                    if let Err(_) = sender.send(Message::Pong(ping)).await {
                        break;
                    }
                }
                _ => {}
            }
        }
    });

    // Wait for either task to complete
    tokio::select! {
        _ = (&mut send_task) => recv_task.abort(),
        _ = (&mut recv_task) => send_task.abort(),
    };
}

pub fn send_timesheet_update(
    broadcast_tx: &BroadcastSender,
    user_id: Uuid,
    timesheets: Vec<serde_json::Value>,
) {
    let _ = broadcast_tx.send(BroadcastMessage {
        user_id,
        message_type: "timesheets_updated".to_string(),
        payload: json!({ "timesheets": timesheets }),
    });
}

