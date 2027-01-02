use super::*;
use crate::look::Look;
use crate::picture;
use crate::registry::Key;
use crate::session::lock;
use std::io::{Read, Write};
use std::net::TcpStream;

#[test]
fn finds_a_port_when_another_program_has_it() {
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = other.local_addr().unwrap().port();
    let found = listen(taken, || false).unwrap().unwrap();
    assert_ne!(found.local_addr().unwrap().port(), taken);
    assert!(listen(taken, || true).unwrap().is_none());

    let (port, _) = server();
    let access = |port: u16, key: &str| Access {
        url: format!("http://127.0.0.1:{port}"),
        key: key.into(),
    };
    assert!(access(port, "secret").is_served());
    assert!(!access(port, "wrong!").is_served() && !access(taken, "secret").is_served());
}

/// A server of its own, which leaves the user's `api.json` alone.
fn server() -> (u16, Arc<Mutex<Board>>) {
    server_with_calls(false)
}
fn server_with_calls(calls: bool) -> (u16, Arc<Mutex<Board>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let board = Arc::new(Mutex::new(Board::default()));
    let control = Control::new(
        std::sync::mpsc::channel().0,
        Arc::new(|| {}),
        Arc::default(),
        Arc::default(),
    );
    control
        .calls
        .store(calls, std::sync::atomic::Ordering::SeqCst);
    let app = router(Shared {
        board: board.clone(),
        registry: Arc::default(),
        repaint: Arc::new(|| {}),
        key: "secret".into(),
        hosts: Arc::new([format!("127.0.0.1:{port}"), format!("localhost:{port}")]),
        control: Arc::new(control),
        usage: Arc::default(),
    });
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, app).await.unwrap();
        });
    });
    (port, board)
}
fn ask(port: u16, line: &str, headers: &str, body: &[u8]) -> (u16, Value) {
    let bytes = raw(port, line, headers, body);
    let text = String::from_utf8_lossy(&bytes); // it can be a picture
    let body = text.split_once("\r\n\r\n").unwrap().1;
    (
        text[9..12].parse().unwrap(),
        serde_json::from_str(body).unwrap_or_default(),
    )
}
fn raw(port: u16, line: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let head = format!(
        "{line} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    bytes
}

#[test]
fn refuses_strangers() {
    let (port, board) = server();
    let new = br#"{"type": "text", "data": {"text": "hi"}}"#;
    let host = format!("Host: 127.0.0.1:{port}\r\n");
    let key = "Authorization: Bearer secret\r\n";
    let post = |headers: String| ask(port, "POST /v1/items", &headers, new).0;
    assert_eq!(post(host.clone()), 401);
    assert_eq!(post(format!("{host}Authorization: Bearer secreT\r\n")), 401);
    assert_eq!(post(format!("Host: evil.example:{port}\r\n{key}")), 403);
    assert_eq!(
        post(format!("{host}{key}Origin: https://evil.example\r\n")),
        403
    );
    assert_eq!(lock(&board).items().count(), 0);
    assert_eq!(post(format!("{host}{key}")), 200);
}

#[test]
fn only_the_user_lets_programs_carry_calls() {
    const SOCKET: &str = "Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
                          Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
    let (off, _) = server();
    let (on, _) = server_with_calls(true);
    let known = |port: u16| format!("Host: localhost:{port}\r\nAuthorization: Bearer secret\r\n");
    for (method, extra) in [("GET", SOCKET), ("POST", ""), ("DELETE", "")] {
        let line = format!("{method} /v1/sessions/none/call");
        let (code, why) = ask(off, &line, &(known(off) + extra), b"");
        assert_eq!(code, 403, "{method}: {why}");
        assert!(why["error"].as_str().unwrap().contains("Settings"), "{why}");
        // A page in a browser can open WebSockets to this computer.
        let page = known(on) + extra + "Origin: http://example.com\r\n";
        assert_eq!(ask(on, &line, &page, b"").0, 403, "{method}");
        let stranger = format!("Host: localhost:{on}\r\n{extra}");
        assert_eq!(ask(on, &line, &stranger, b"").0, 401, "{method}");
        if extra.is_empty() {
            assert_eq!(ask(on, &line, &known(on), b"").0, 404, "{method}");
        }
    }
    // Not a WebSocket.
    assert_eq!(
        ask(on, "GET /v1/sessions/none/call", &known(on), b"").0,
        400
    );
}

#[test]
fn shows_changes_and_reports_back() {
    let (port, board) = server();
    let headers = format!("Host: localhost:{port}\r\nAuthorization: Bearer secret\r\nContent-Type: application/json\r\n");
    let json = |line: &str, body: Value| ask(port, line, &headers, body.to_string().as_bytes());
    let (_, made) = json(
        "POST /v1/items",
        json!({"type": "progress", "data": {"value": 0.1, "status": "go"}}),
    );
    let path = format!("/v1/items/{}", made["id"]);
    assert_eq!(
        json(&format!("PATCH {path}"), json!({"data": {"value": 0.5}})).0,
        200
    );
    let (_, item) = json(&format!("GET {path}"), Value::Null);
    assert_eq!(item["data"], json!({"value": 0.5, "status": "go"}));
    assert_eq!(
        json(&format!("PATCH {path}"), json!({"data": {"value": "x"}})).0,
        400
    );

    // Refusals by the server itself look like the others.
    for (line, code) in [
        ("GET /v1/items/abc", 400),
        ("PUT /v1/items", 405),
        ("GET /v1/events?wait=soon", 400),
        ("GET /v1/items?sesion=x", 400),
    ] {
        let (given, answer) = json(line, Value::Null);
        assert!(
            given == code && answer["error"].is_string(),
            "{line}: {answer}"
        );
    }

    // A picture as the body, like Blender or Unity would send.
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(3, 2)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let picture = headers.replace("application/json", "image/png");
    let (code, made) = ask(
        port,
        "POST /v1/items?title=Render%201&key=live",
        &picture,
        png.get_ref(),
    );
    assert_eq!(code, 200, "{made}");
    let shown = lock(&board)
        .get(made["id"].as_u64().unwrap())
        .unwrap()
        .clone();
    assert_eq!(
        (&*shown.title, &shown.data["width"]),
        ("Render 1", &json!(3))
    );
    let picture = format!("PATCH /v1/items/{}", made["id"]);
    assert_eq!(json(&picture, json!({"data": 5})).0, 400);
    assert_eq!(json(&picture, json!({"data": {"width": 900}})).0, 200);
    let kept = lock(&board)
        .get(made["id"].as_u64().unwrap())
        .unwrap()
        .clone();
    assert_eq!(kept.data["width"], 3);

    // Pixels are painted on, and can be seen.
    let black = json!({"type": "pixels", "data": {"width": 4, "height": 2, "background": "black"}});
    let (_, made) = json("POST /v1/items", black);
    let pixels = format!("/v1/items/{}", made["id"]);
    for set in [json!([[0, 0, "red"]]), json!([[3, 1, "#00ff00"]])] {
        let (code, answer) = json(&format!("PATCH {pixels}"), json!({"data": {"set": set}}));
        assert_eq!(code, 200, "{answer}");
    }
    let drawn = lock(&board)
        .get(made["id"].as_u64().unwrap())
        .unwrap()
        .clone();
    let seen = picture::seen(&drawn, Look::Window, 256).unwrap();
    let seen = image::load_from_memory(&seen).unwrap().into_rgb8();
    assert_eq!(seen.dimensions(), (256, 128));
    let at = |x, y| seen.get_pixel(x, y).0;
    assert_eq!(
        (at(5, 5), at(100, 5), at(250, 120)),
        ([255, 0, 0], [0, 0, 0], [0, 255, 0])
    );
    let see = |path: &str| json(&format!("GET {path}/picture?size=64"), Value::Null).0;
    assert_eq!((see(&pixels), see(&path)), (200, 400));
    // In the look the user chose, unless the request names one.
    let picture = |query: &str| {
        let line = format!("GET {pixels}/picture?size=64{query}");
        let answer = raw(port, &line, &headers, b"");
        let start = answer.windows(4).position(|w| w == b"\x89PNG").unwrap();
        answer[start..].to_vec()
    };
    let (plain, paper) = (picture(""), picture("&look=paper"));
    lock(&board).look = Look::Paper;
    assert!(plain != paper && picture("") == paper);
    assert_eq!(picture("&look=window"), plain);

    // Waiting ends as soon as the user does something.
    let waiting = {
        let headers = headers.clone();
        std::thread::spawn(move || ask(port, "GET /v1/events?wait=20", &headers, b""))
    };
    std::thread::sleep(Duration::from_millis(200));
    let started = std::time::Instant::now();
    lock(&board).tell(&shown, json!({"x": 1}), "brighter".into(), None, false);
    let (_, told) = waiting.join().unwrap();
    assert_eq!(told["events"][0]["note"], "brighter");
    assert!(started.elapsed() < Duration::from_secs(5));

    // What happens to sessions comes only when asked for.
    let info = crate::registry::Info {
        session_id: Some("abc".into()),
        ..Default::default()
    };
    lock(&board).report("finished", Key::Claude(1), &info);
    let after = told["last"].as_u64().unwrap();
    let events = |types: &str| {
        let path = format!("GET /v1/events?after={after}&session=abc&types={types}");
        json(&path, Value::Null).1["events"].clone()
    };
    assert_eq!(events(""), json!([]));
    assert_eq!(events("needs_you,finished")[0]["target"]["agent"], "Claude");

    // The user has not allowed this.
    let start = json!({"agent": "claude", "folder": "C:/"});
    assert_eq!(json("POST /v1/sessions", start).0, 403);
    assert_eq!(
        json("POST /v1/sessions/abc/messages", json!({"text": "hi"})).0,
        403
    );
    assert_eq!(json("GET /v1/sessions/abc/answer", Value::Null).0, 403);
    assert_eq!(json("GET /v1/usage", Value::Null).1["codex"], json!([]));
    assert_eq!(json(&format!("DELETE {path}"), Value::Null).0, 200);
    assert_eq!(json(&format!("GET {path}"), Value::Null).0, 404);
}
