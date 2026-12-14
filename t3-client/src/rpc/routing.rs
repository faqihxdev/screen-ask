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

fn local_client(server: &TcpListener) -> Client {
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

#[test]
fn reads_every_part_of_the_completed_reply_only() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = local_client(&server);
    let service = thread::spawn(move || {
        let item = json!({"runId":"r","itemId":"target","position":4,"type":"assistant_message","textTruncated":true,"text":"preview"});
        let first = exchange(
            &server,
            "/mcp",
            json!({"recentRuns":[{"runId":"r","status":"completed"}],"items":[item]}),
        );
        assert_eq!(first["name"], "t3_thread_read");
        for (offset, body, more) in [(0, "Long ", true), (5, "reply", false)] {
            let mut part = item.clone();
            part["text"] = body.into();
            part["textTruncated"] = more.into();
            part["nextTextOffset"] = 5.into();
            let page = exchange(&server, "/mcp", json!({"items":[part]}));
            assert_eq!(page["arguments"]["itemId"], "target");
            assert_eq!(page["arguments"]["textOffset"], offset);
        }
    });
    let result = client
        .read(&crate::Launch {
            thread_id: "t".into(),
            run_id: "r".into(),
            link: None,
        })
        .unwrap();
    assert_eq!(result.answer.as_deref(), Some("Long reply"));
    service.join().unwrap();
}

#[test]
fn uploads_then_replies_once_even_if_confirmation_is_missing() {
    for confirmed in [true, false] {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = local_client(&server);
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

#[test]
fn quick_answer_uses_its_own_model_and_reopens_only_its_scratch_thread() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = local_client(&server);
    let service = thread::spawn(move || {
        let model = json!({"id":"claude-opus-5-5","favorite":true,"options":[
            {"id":"fastMode","values":[false,true]}, {"id":"effort","values":["low","high"]}
        ]});
        let catalog = exchange(
            &server,
            "/mcp",
            json!({"providers":[
                {"providerInstanceId":"claudeAgent","models":[model]},
                {"providerInstanceId":"antigravity","models":[{"id":"claude-opus-5-5"}]}
            ]}),
        );
        assert_eq!(catalog["name"], "orchestrator_capabilities");
        exchange(
            &server,
            "/mcp",
            json!({"attachmentId":"image","relativeUrl":"/upload"}),
        );
        exchange(&server, "/upload", Value::Null);
        let request = exchange(&server, "/mcp", json!({"threadId":"quick","runId":"r"}));
        assert_eq!(request["name"], "t3_thread_launch");
        let args = &request["arguments"];
        assert_eq!(args["scratch"], true);
        assert_eq!(args["title"], "What time?");
        assert_eq!(
            args["modelSelection"],
            json!({"instanceId":"claudeAgent","model":"claude-opus-5-5","options":{"effort":"high","fastMode":true}})
        );
        assert!(args["message"].as_str().unwrap().ends_with("What time?"));
        for field in ["projectId", "threadId", "runtimeMode", "interactionMode"] {
            assert!(args.get(field).is_none())
        }
        let idle = json!({"threadId":"quick","latestRunId":"r","pendingRequestCount":0,"status":"completed"});
        let check = exchange(&server, "/mcp", json!({"thread":idle}));
        assert_eq!(check["name"], "t3_thread_read");
        for action in ["settle", "unsettle"] {
            let call = exchange(&server, "/mcp", json!({}));
            assert_eq!(call["name"], "t3_thread_organize");
            assert_eq!(
                call["arguments"],
                json!({"threadId":"quick","action":action})
            );
        }
    });
    let models = client.models("").unwrap();
    let mut selection:crate::QuickModel=serde_json::from_value(json!({
        "instanceId":"claudeAgent","model":"claude-opus-5-5","options":{"effort":"high","fastMode":true}
    })).unwrap();
    assert!(models[0].accepts(&selection));
    selection.instance_id = "antigravity".into();
    assert!(!models.iter().any(|m| m.accepts(&selection)));
    selection.instance_id = "claudeAgent".into();
    let launch = client
        .launch(&Submission {
            destination: Destination::Quick(selection),
            message: "What time?".into(),
            png: b"test pixels".to_vec(),
            request_id: uuid::Uuid::new_v4(),
        })
        .unwrap();
    assert!(client.settle_answer(&launch).unwrap());
    client.reopen_answer(&launch).unwrap();
    service.join().unwrap();
}
