//! What every request passes first: only programs on this computer that know
//! the key get through.

use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use super::{Problem, Shared};

/// Runs before anything else, so a refused request does nothing.
pub async fn check(State(shared): State<Shared>, request: Request, next: Next) -> Response {
    let request = take_in(request).await;
    let headers = request.headers();
    let text = |name| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    };
    // Programs do not send Origin. Browsers do, and a page that points its own
    // name at this computer still sends that name as the host.
    if headers.contains_key(header::ORIGIN) || !shared.hosts.iter().any(|h| h == text(header::HOST))
    {
        return Problem(StatusCode::FORBIDDEN, "Web pages cannot use this".into()).into_response();
    }
    let given = text(header::AUTHORIZATION)
        .strip_prefix("Bearer ")
        .unwrap_or_default();
    let differ = given
        .bytes()
        .zip(shared.key.bytes())
        .fold(0, |d, (a, b)| d | (a ^ b));
    if given.len() != shared.key.len() || differ != 0 {
        let help = "Send \"Authorization: Bearer <key>\" with the key from %LOCALAPPDATA%\\Architect\\api.json";
        return Problem(StatusCode::UNAUTHORIZED, help.into()).into_response();
    }
    explain(next.run(request).await).await
}

/// The server's own refusals, such as of a wrong method, are plain text. Gives
/// them the same form as all others.
async fn explain(response: Response) -> Response {
    let status = response.status();
    let kind = response.headers().get(header::CONTENT_TYPE);
    let is_json = kind.is_some_and(|k| k.as_bytes().starts_with(b"application/json"));
    if is_json || !(status.is_client_error() || status.is_server_error()) {
        return response;
    }
    let (head, body) = response.into_parts();
    let text = axum::body::to_bytes(body, 4096).await.unwrap_or_default();
    let text = match text.is_empty() {
        true => status.canonical_reason().unwrap_or("Refused").to_owned(),
        false => String::from_utf8_lossy(&text).into_owned(),
    };
    let mut better = Problem(status, text).into_response();
    if let Some(methods) = head.headers.get(header::ALLOW) {
        better.headers_mut().insert(header::ALLOW, methods.clone());
    }
    better
}

/// Takes in a small body before anything can refuse the request. Closing with
/// some of it unread makes Windows reset the connection, and the sender may
/// never see why it was refused.
async fn take_in(request: Request) -> Request {
    const SMALL: usize = 1 << 16;
    let size = request.headers().get(header::CONTENT_LENGTH);
    let size = size.and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    if size.is_none_or(|n| n == 0 || n > SMALL) {
        return request;
    }
    let (head, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, SMALL).await.unwrap_or_default();
    Request::from_parts(head, bytes.into())
}
