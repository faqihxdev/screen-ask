use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
};

pub(super) fn exchange(listener: &TcpListener, expected: &str, reply: Value) -> Value {
    let payload = if expected == "/mcp" {
        json!({"result":{"structuredContent":reply}})
    } else {
        reply
    };
    exchange_raw(listener, expected, payload)
}

pub(super) fn exchange_raw(listener: &TcpListener, expected: &str, mut reply: Value) -> Value {
    let (mut stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut input = BufReader::new(&stream);
    let mut line = String::new();
    input.read_line(&mut line).unwrap();
    assert_eq!(line.split_whitespace().nth(1), Some(expected));
    let mut len = 0;
    for header in input.by_ref().lines() {
        let header = header.unwrap();
        if header.is_empty() {
            break;
        }
        if let Some(size) = header.to_ascii_lowercase().strip_prefix("content-length: ") {
            len = size.parse().unwrap();
        }
    }
    let mut body = vec![0; len];
    input.read_exact(&mut body).unwrap();
    let (args, response) = if expected == "/mcp" {
        let request: Value = serde_json::from_slice(&body).unwrap();
        reply["id"] = request["id"].clone();
        (request["params"].clone(), reply.to_string())
    } else {
        if let Some(bytes) = reply.as_u64() {
            assert_eq!(body.len() as u64, bytes)
        } else {
            assert_eq!(body, b"test pixels")
        }
        (Value::Null, String::new())
    };
    write!(stream,"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
    args
}

pub(super) fn local_client(server: &TcpListener) -> Client {
    Client {
        origin: local(&format!("http://{}", server.local_addr().unwrap())).unwrap(),
        http: ureq::Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(Duration::from_secs(5)))
            .build()
            .into(),
        token: "test".into(),
        session: None,
        version: None,
        sequence: 0,
    }
}

#[cfg(feature = "perf")]
pub fn measure_delivery(png: &[u8]) -> f64 {
    use crate::{Destination, Submission};
    use std::time::Instant;
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = local_client(&server);
    let bytes = png.len();
    let service = std::thread::spawn(move || {
        exchange(
            &server,
            "/mcp",
            json!({"attachmentId":"image","relativeUrl":"/upload"}),
        );
        exchange(&server, "/upload", json!(bytes));
        exchange(&server, "/mcp", json!({"threadId":"t","runId":"r"}));
        exchange(
            &server,
            "/mcp",
            json!({"recentRuns":[{"runId":"r","status":"completed"}],
            "items":[{"runId":"r","itemId":"example","position":1,"type":"assistant_message","text":"90 minutes"}]}),
        );
    });
    let request = Submission {
        destination: Destination::New(None),
        model: None,
        message: "Dinner?".into(),
        png: Some(png.to_vec().into()),
        request_id: uuid::Uuid::new_v4(),
    };
    let start = Instant::now();
    let launch = client.launch(&request).unwrap();
    let result = client.read(&launch).unwrap();
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    assert_eq!(result.text.as_deref(), Some("90 minutes"));
    service.join().unwrap();
    elapsed
}
