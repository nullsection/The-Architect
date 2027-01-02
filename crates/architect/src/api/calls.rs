//! Voice calls: to start and end them, and their sound as a WebSocket.

use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::NamedPipeClient;

use super::{aside, Problem, Reply, Shared};
use crate::call;
use crate::control::Refusal;

/// 200 ms. More than that at once is not live sound.
const MAX_PIECE: usize = 19_200;

pub fn routes() -> Router<Shared> {
    Router::new().route(
        "/v1/sessions/{id}/call",
        get(connect).post(start).delete(hang_up),
    )
}

async fn start(State(s): State<Shared>, Path(id): Path<String>) -> Reply {
    let started = aside(move || Ok::<_, Refusal>(s.control.caller(&id)?.start()?)).await?;
    Ok(Json(json!({ "started": started })))
}

async fn hang_up(State(s): State<Shared>, Path(id): Path<String>) -> Reply {
    aside(move || Ok::<_, Refusal>(s.control.caller(&id)?.hang_up()?)).await?;
    Ok(Json(json!({ "ended": true })))
}

/// Starts a call if there is none, and becomes its microphone and speaker.
async fn connect(
    State(s): State<Shared>,
    Path(id): Path<String>,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, Problem> {
    s.control.check_calls()?;
    let upgrade = upgrade.map_err(super::bad)?;
    let control = s.control.clone();
    let caller = aside(move || control.caller(&id)).await?;
    let line = call::join(&caller).await.map_err(Refusal::from)?;
    let on_call = s.control.carry(caller.claude);
    let sound = move |socket| async move {
        let allowed = || s.control.calls.load(Ordering::SeqCst);
        carry(socket, line, allowed).await;
        drop(on_call);
        if !allowed() {
            let _ = aside(move || caller.hang_up().map_err(Refusal::from)).await;
        }
    };
    Ok(upgrade.max_message_size(MAX_PIECE).on_upgrade(sound))
}

/// Carries the sound until either side ends, or the user no longer allows it.
async fn carry(mut socket: WebSocket, line: NamedPipeClient, allowed: impl Fn() -> bool) {
    let (mut reply, mut voice) = tokio::io::split(line);
    let mut piece = [0; 3840];
    let mut check = tokio::time::interval(Duration::from_millis(200));
    loop {
        tokio::select! {
            _ = check.tick() => if !allowed() {
                break;
            },
            said = socket.recv() => match said {
                Some(Ok(Message::Binary(pcm))) => {
                    if voice.write_all(&pcm).await.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            heard = reply.read(&mut piece) => match heard {
                Ok(n @ 1..) => {
                    let pcm = Message::Binary(piece[..n].to_vec().into());
                    if socket.send(pcm).await.is_err() {
                        return;
                    }
                }
                _ => break,
            },
        }
    }
    let _ = socket.send(Message::Close(None)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
    use tungstenite::Message as Sent;

    /// Bytes in, bytes out: a program on the WebSocket and something in the
    /// hook's place on the pipe.
    #[test]
    fn carries_bytes_both_ways_and_ends_with_either_side() {
        const SOON: Duration = Duration::from_secs(5);
        let own = std::process::id();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let _here = runtime.enter();
        let hook = || {
            let name = format!(r"\\.\pipe\architect-call-{own}");
            ServerOptions::new().create(name).unwrap()
        };
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let allowed = Arc::new(AtomicBool::new(true));
        let setting = allowed.clone();
        let app = Router::new().route(
            "/",
            get(move |upgrade: WebSocketUpgrade| async move {
                let line = call::open(own).await.unwrap();
                upgrade.on_upgrade(move |socket| async move {
                    carry(socket, line, || setting.load(Ordering::SeqCst)).await
                })
            }),
        );
        runtime.spawn(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, app).await.unwrap();
        });
        let connect = |far: &mut NamedPipeServer| {
            let stream = std::net::TcpStream::connect(address).unwrap();
            stream.set_read_timeout(Some(SOON)).unwrap();
            let program = tungstenite::client(format!("ws://{address}/"), stream);
            let connected = async { tokio::time::timeout(SOON, far.connect()).await };
            runtime.block_on(connected).unwrap().unwrap();
            program.unwrap().0
        };
        // What the hook notices when its program has gone.
        let sees_the_end = |mut far: NamedPipeServer| {
            let mut rest = [0; 99];
            let end = async { tokio::time::timeout(SOON, far.read(&mut rest)).await };
            let end = runtime.block_on(end);
            assert!(matches!(end, Ok(Ok(0) | Err(_))), "{end:?}");
        };
        let said: Vec<u8> = (0..1920).map(|i| (i * 7) as u8).collect();

        let mut far = hook();
        let mut program = connect(&mut far);
        program.send(Sent::Binary(said.clone().into())).unwrap();
        program.send(Sent::text("not sound")).unwrap();
        program.send(Sent::Binary(vec![9; 3].into())).unwrap();
        let mut heard = vec![0; 1923];
        let both = async {
            far.read_exact(&mut heard).await.unwrap();
            far.write_all(&said).await.unwrap();
        };
        let both = async { tokio::time::timeout(SOON, both).await };
        runtime.block_on(both).unwrap();
        assert!(heard[..1920] == said && heard[1920..] == [9; 3]);
        let mut answer = Vec::new();
        while answer.len() < said.len() {
            if let Sent::Binary(pcm) = program.read().unwrap() {
                answer.extend_from_slice(&pcm);
            }
        }
        assert_eq!(answer, said);

        // The program leaves.
        drop(program);
        sees_the_end(far);

        // The call ends.
        let mut far = hook();
        let mut program = connect(&mut far);
        drop(far);
        assert!(matches!(program.read(), Ok(Sent::Close(_))));

        // The user turns the setting off.
        let mut far = hook();
        let mut program = connect(&mut far);
        allowed.store(false, Ordering::SeqCst);
        assert!(matches!(program.read(), Ok(Sent::Close(_))));
        sees_the_end(far);

        // A pipe of that name that the helper does not serve.
        let stranger = ServerOptions::new()
            .create(r"\\.\pipe\architect-call-4")
            .unwrap();
        let refused = runtime.block_on(call::open(4)).unwrap_err();
        assert!(refused.contains("poses"), "{refused}");
        drop(stranger);
    }
}
