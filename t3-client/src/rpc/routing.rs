use super::fixture::{exchange, local_client};
use super::*;
use crate::{Destination, Submission, Thread, Unconfirmed};
use std::{net::TcpListener, thread};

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
    assert_eq!(result.text.as_deref(), Some("Long reply"));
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
            model: None,
            message: "Question".into(),
            png: Some(b"test pixels".to_vec().into()),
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
fn typed_reply_continues_the_same_thread_once_and_waits_for_its_own_run() {
    let launch = crate::Launch {
        thread_id: "t".into(),
        run_id: "first".into(),
        link: Some("link".into()),
    };
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = local_client(&server);
    let service = thread::spawn(move || {
        let sent = exchange(
            &server,
            "/mcp",
            json!({"threadId":"t","messageId":"m","runId":"second","status":"running","delivery":"started"}),
        );
        assert_eq!(sent["name"], "t3_thread_send");
        assert_eq!(
            sent["arguments"],
            json!({"threadId":"t","message":"And by train?"})
        );
        let wait = exchange(
            &server,
            "/mcp",
            json!({"threadId":"t","runId":"second","status":"completed","timedOut":false}),
        );
        assert_eq!(wait["arguments"]["runId"], "second");
        exchange(
            &server,
            "/mcp",
            json!({"recentRuns":[{"runId":"second","status":"completed"},{"runId":"first","status":"completed"}],
            "items":[{"type":"assistant_message","runId":"first","text":"90 minutes","position":2},
            {"type":"assistant_message","runId":"second","text":"40 minutes","position":4}]}),
        );
    });
    let next = client
        .send(&launch.thread_id, launch.link.as_deref(), "And by train?")
        .unwrap();
    assert_eq!(next.link.as_deref(), Some("link"));
    let update = client.wait_for_reply(&next, &mut |_| ()).unwrap();
    assert_eq!(update.text.as_deref(), Some("40 minutes"));
    service.join().unwrap();

    for response in [
        json!({}),
        json!({"threadId":"other","runId":"second"}),
        json!({"code":"thread_not_sendable","message":"Blocked"}),
    ] {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = local_client(&server);
        let service = thread::spawn(move || {
            exchange(&server, "/mcp", response);
            server
        });
        let error = client
            .send(&launch.thread_id, None, "And by train?")
            .err()
            .unwrap();
        assert!(error.is::<Unconfirmed>());
        let server = service.join().unwrap();
        server.set_nonblocking(true).unwrap();
        assert!(server.accept().is_err(), "sent again");
    }
}

#[test]
fn a_scratch_thread_starts_with_the_chosen_model_and_can_settle() {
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
                {"providerInstanceId":"antigravity","models":[{"id":"claude-opus-5-5"}]},
                {"providerInstanceId":"off","canRunChildTask":false,"models":[{"id":"auto"}]}
            ]}),
        );
        assert_eq!(catalog["name"], "orchestrator_capabilities");
        exchange(
            &server,
            "/mcp",
            json!({"attachmentId":"image","relativeUrl":"/upload"}),
        );
        exchange(&server, "/upload", Value::Null);
        let request = exchange(&server, "/mcp", json!({"threadId":"new","runId":"r"}));
        assert_eq!(request["name"], "t3_thread_launch");
        let args = &request["arguments"];
        assert_eq!(args["scratch"], true);
        assert_eq!(args["title"], "What time?");
        assert_eq!(
            args["modelSelection"],
            json!({"instanceId":"claudeAgent","model":"claude-opus-5-5","options":{"effort":"high"}})
        );
        assert_eq!(args["message"], "What time?");
        for field in ["projectId", "threadId", "runtimeMode", "interactionMode"] {
            assert!(args.get(field).is_none())
        }
        let idle = json!({"threadId":"new","latestRunId":"r","pendingRequestCount":0,"status":"completed"});
        let check = exchange(&server, "/mcp", json!({"thread":idle}));
        assert_eq!(check["name"], "t3_thread_read");
        for action in ["settle", "unsettle"] {
            let call = exchange(&server, "/mcp", json!({}));
            assert_eq!(call["name"], "t3_thread_organize");
            assert_eq!(call["arguments"], json!({"threadId":"new","action":action}));
        }
    });
    let models = client.models("").unwrap();
    let mut selection: crate::ModelChoice = serde_json::from_value(json!({
        "instanceId":"claudeAgent","model":"claude-opus-5-5","options":{"effort":"high"}
    }))
    .unwrap();
    assert_eq!(models.len(), 2);
    assert!(models[0].accepts(&selection));
    selection.options.insert("fastMode".into(), true.into());
    assert!(!models[0].accepts(&selection), "Fast mode is never offered");
    selection.options.remove("fastMode");
    selection.instance_id = "antigravity".into();
    assert!(!models.iter().any(|m| m.accepts(&selection)));
    selection.instance_id = "claudeAgent".into();
    let launch = client
        .launch(&Submission {
            destination: Destination::New(None),
            model: Some(selection),
            message: "What time?".into(),
            png: Some(b"test pixels".to_vec().into()),
            request_id: uuid::Uuid::new_v4(),
        })
        .unwrap();
    assert!(client.settle(&launch).unwrap());
    client.reopen(&launch).unwrap();
    service.join().unwrap();
}

#[test]
fn text_only_launch_skips_upload_and_omits_attachments() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = local_client(&server);
    let service = thread::spawn(move || {
        let request = exchange(&server, "/mcp", json!({"threadId":"quick","runId":"r1"}));
        assert_eq!(request["name"], "t3_thread_launch");
        assert_eq!(request["arguments"]["scratch"], true);
        assert_eq!(request["arguments"]["message"], "Quick question");
        assert!(request["arguments"].get("attachments").is_none());
    });
    let launch = client
        .launch(&Submission {
            destination: Destination::New(None),
            model: None,
            message: "Quick question".into(),
            png: None,
            request_id: uuid::Uuid::new_v4(),
        })
        .unwrap();
    assert_eq!(
        (launch.thread_id.as_str(), launch.run_id.as_str()),
        ("quick", "r1")
    );
    service.join().unwrap();
}

#[test]
fn a_thread_tells_its_model_and_takes_another() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = local_client(&server);
    let service = thread::spawn(move || {
        let read = exchange(
            &server,
            "/mcp",
            json!({"threadId":"t","modelSelection":{"instanceId":"codex","model":"gpt-6.3-astra",
                "options":[{"id":"reasoningEffort","value":"high"},{"id":"serviceTier","value":"priority"}]}}),
        );
        assert_eq!(read["name"], "t3_thread_configure");
        assert_eq!(read["arguments"], json!({"threadId":"t"}));
        let set = exchange(&server, "/mcp", json!({"sequence":1}));
        assert_eq!(
            set["arguments"],
            json!({"threadId":"t","modelSelection":{"instanceId":"codex","model":"gpt-6.3-astra",
                "options":{"reasoningEffort":"low","serviceTier":"priority"}}})
        );
    });
    let mut model = client.model("t").unwrap();
    assert_eq!(model.options["reasoningEffort"], "high");
    model.options.insert("reasoningEffort".into(), "low".into());
    client.set_model("t", &model).unwrap();
    service.join().unwrap();
}

#[test]
#[cfg(feature = "perf")]
fn completion_latency() {
    use std::time::Instant;
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = local_client(&server);
    let delay = std::env::var("REPLY_MS")
        .unwrap_or_else(|_| "500".into())
        .parse::<u64>()
        .unwrap();
    let service = thread::spawn(move || {
        let response = json!({"threadId":"t","runId":"r","timedOut":false,"status":"completed",
            "recentRuns":[{"runId":"r","status":"completed"}],
            "items":[{"itemId":"a","runId":"r","position":1,"type":"assistant_message","text":"Done"}]});
        thread::sleep(Duration::from_millis(delay));
        let ready = Instant::now();
        let mut call = exchange(&server, "/mcp", response.clone());
        if call["name"] == "t3_thread_wait" {
            assert_eq!(call["arguments"]["runId"], "r");
            call = exchange(&server, "/mcp", response);
        }
        assert_eq!(call["name"], "t3_thread_read");
        ready
    });
    let result = client
        .wait_for_reply(
            &crate::Launch {
                thread_id: "t".into(),
                run_id: "r".into(),
                link: None,
            },
            &mut |_| (),
        )
        .unwrap();
    let end = Instant::now();
    assert_eq!(result.text.as_deref(), Some("Done"));
    println!(
        "detection_ms {}",
        end.duration_since(service.join().unwrap()).as_secs_f64() * 1000.
    );
}

fn launch() -> crate::Launch {
    crate::Launch {
        thread_id: "t".into(),
        run_id: "r".into(),
        link: None,
    }
}

#[test]
fn reports_progress_until_the_exact_run_stops() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = local_client(&server);
    let service = thread::spawn(move || {
        let wait = exchange(
            &server,
            "/mcp",
            json!({"threadId":"t","runId":"r","status":"running","timedOut":true}),
        );
        assert_eq!(wait["name"], "t3_thread_wait");
        assert_eq!(
            wait["arguments"],
            json!({"threadId":"t","runId":"r","timeoutMs":1000})
        );
        let first =
            json!({"type":"assistant_message","runId":"r","position":4,"text":"I will check."});
        exchange(
            &server,
            "/mcp",
            json!({"recentRuns":[{"runId":"r","status":"running"}],
            "items":[{"type":"assistant_message","runId":"old","position":1,"text":"Old"}, first]}),
        );
        let activity = exchange(
            &server,
            "/mcp",
            json!({"items":[{"type":"command_execution","runId":"r","status":"running","commandInput":"cargo test"}]}),
        );
        assert_eq!(activity["arguments"]["view"], "activity");
        exchange(
            &server,
            "/mcp",
            json!({"threadId":"t","runId":"r","status":"waiting","timedOut":false}),
        );
        exchange(
            &server,
            "/mcp",
            json!({"recentRuns":[{"runId":"r","status":"waiting"}],
            "items":[first, {"type":"assistant_message","runId":"r","position":6,"text":"Choose a date"}]}),
        );
    });
    let mut progress = Vec::new();
    let update = client
        .wait_for_reply(&launch(), &mut |step| progress.push(step))
        .unwrap();
    service.join().unwrap();
    assert_eq!(progress.len(), 1);
    assert_eq!(progress[0].text, "I will check.");
    let Some(crate::Step::Tool(name, input)) = &progress[0].step else {
        panic!("no step");
    };
    assert_eq!(
        (name.as_str(), &input["command"]),
        ("Bash", &json!("cargo test"))
    );
    assert_eq!(update.status, "waiting");
    assert_eq!(
        update.text.as_deref(),
        Some("I will check.\n\nChoose a date")
    );
}

#[test]
fn polls_when_waiting_fails_or_wakes_early() {
    for wait in [
        json!({"error":{"code":-32601,"message":"Unknown method"}}),
        json!({"result":{"isError":true,"content":[{"type":"text","text":"Unknown tool"}]}}),
        json!({"result":{"structuredContent":{}}}),
        json!({"result":{"structuredContent":{
            "threadId":"t","runId":"r","status":"running","timedOut":false
        }}}),
    ] {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = local_client(&server);
        let service = thread::spawn(move || {
            let call = super::fixture::exchange_raw(&server, "/mcp", wait);
            assert_eq!(call["name"], "t3_thread_wait");
            let run =
                |status: &str| json!({"recentRuns":[{"runId":"r","status":status}],"items":[]});
            let read = exchange(&server, "/mcp", run("running"));
            assert_eq!(read["name"], "t3_thread_read");
            exchange(&server, "/mcp", json!({"items":[]}));
            let start = std::time::Instant::now();
            let read = exchange(&server, "/mcp", run("completed"));
            assert_eq!(read["name"], "t3_thread_read");
            assert!(start.elapsed() >= Duration::from_millis(900));
        });
        let update = client.wait_for_reply(&launch(), &mut |_| ()).unwrap();
        assert_eq!(update.status, "completed");
        service.join().unwrap();
    }
}

#[test]
fn history_pages_back_and_leaves_out_the_new_run() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = local_client(&server);
    let service = thread::spawn(move || {
        exchange(
            &server,
            "/mcp",
            json!({"earlierPosition":5,"items":[
                {"type":"assistant_message","runId":"a","position":4,"text":"\n\n"},
                {"type":"assistant_message","runId":"a","position":5,"text":"Noon"},
                {"type":"assistant_message","runId":"a","position":6,"text":"\n\nBy train."},
                {"type":"user_message","runId":"r","position":7,"text":"New"}]}),
        );
        let earlier = exchange(
            &server,
            "/mcp",
            json!({"items":[
                {"type":"user_message","runId":"a","position":2,"text":format!("{}When?", crate::follow::QUICK)}]}),
        );
        assert_eq!(earlier["arguments"]["beforePosition"], 5);
    });
    let (messages, cut) = client.history(&launch(), 200).unwrap();
    service.join().unwrap();
    let texts: Vec<_> = messages.iter().map(|m| (m.agent, &*m.text)).collect();
    assert_eq!(texts, [(false, "When?"), (true, "Noon\n\nBy train.")]);
    assert!(!cut);
}
