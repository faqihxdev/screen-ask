use super::*;
use crate::{Destination, Submission, Thread, Unconfirmed};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
};

fn exchange(listener: &TcpListener, expected: &str, reply: Value) -> Value {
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
        (
            request["params"].clone(),
            json!({"id":request["id"],"result":{"structuredContent":reply}}).to_string(),
        )
    } else {
        assert_eq!(body, b"test pixels");
        (Value::Null, String::new())
    };
    write!(stream,"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
    args
}

#[test]
fn uploads_then_replies_once_even_if_confirmation_is_missing() {
    for confirmed in [true, false] {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = Client {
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
        };
        let service = thread::spawn(move || {
            let prepare = exchange(
                &server,
                "/mcp",
                json!({"attachmentId":"image","relativeUrl":"/upload"}),
            );
            assert_eq!(prepare["name"], "t3_attachment_prepare_upload");
            exchange(&server, "/upload", Value::Null);
            let response = if confirmed {
                json!({"threadId":"chosen","runId":"run"})
            } else {
                json!({})
            };
            let sent = exchange(&server, "/mcp", response);
            assert_eq!(sent["name"], "t3_thread_send_attachments");
            assert_eq!(sent["arguments"]["threadId"], "chosen");
            assert_eq!(sent["arguments"]["attachments"][0]["id"], "image");
            if !confirmed {
                assert_eq!(
                    exchange(&server, "/mcp", json!({}))["name"],
                    "t3_attachment_discard"
                );
            }
        });
        let result = client.launch(&Submission {
            destination: Destination::Reply(Thread {
                id: "chosen".into(),
                title: "Test".into(),
                project: None,
                updated: String::new(),
                status: String::new(),
                quiet: false,
                link: None,
            }),
            message: "Question".into(),
            png: b"test pixels".to_vec(),
            request_id: uuid::Uuid::new_v4(),
        });
        if confirmed {
            assert_eq!(result.unwrap().run_id, "run")
        } else {
            assert!(result.err().unwrap().is::<Unconfirmed>())
        }
        service.join().unwrap();
    }
}
