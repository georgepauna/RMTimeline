//! Backend binary for the RMTimeline rm-appload app.
//!
//! Listens for messages from the QML frontend over the appload Unix-socket
//! protocol and dispatches them to chapter-editor operations. The first
//! milestone is just "echo what you got" so we can verify the IPC round-trip
//! on-device end-to-end. Real chapter-edit messages land later.

use appload_client::{
    AppLoad, AppLoadBackend, BackendReplier, Message, MSG_SYSTEM_NEW_COORDINATOR,
};
use async_trait::async_trait;

/// Custom message types exchanged with the QML frontend.
mod msg {
    /// Frontend → backend: a generic "say hello" request.
    pub const PING: u32 = 1;
    /// Backend → frontend: response containing whatever was sent.
    pub const PONG: u32 = 101;
    /// Backend → frontend: a status string (used during startup).
    pub const STATUS: u32 = 110;
}

struct RmTimelineBackend;

#[async_trait]
impl AppLoadBackend for RmTimelineBackend {
    async fn handle_message(
        &mut self,
        replier: &BackendReplier<RmTimelineBackend>,
        message: Message,
    ) {
        match message.msg_type {
            MSG_SYSTEM_NEW_COORDINATOR => {
                eprintln!("[rmtimeline-backend] frontend connected");
                let _ = replier.send_message(msg::STATUS, "rmtimeline-backend ready");
            }
            msg::PING => {
                eprintln!(
                    "[rmtimeline-backend] PING received: {:?}",
                    message.contents,
                );
                let response = format!(
                    "pong: {} (rm-blocks header bytes = {})",
                    message.contents,
                    rm_blocks::HEADER_V6.len(),
                );
                let _ = replier.send_message(msg::PONG, &response);
            }
            other => {
                eprintln!("[rmtimeline-backend] unknown msg_type {other}");
            }
        }
    }
}

#[tokio::main]
async fn main() {
    AppLoad::new(RmTimelineBackend)
        .expect("create AppLoad client")
        .run()
        .await
        .expect("run AppLoad client");
}
