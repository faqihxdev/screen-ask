use crate::{
    State, destinations,
    menu::{Controls, SHORTCUT},
    notice::{self, Action, Notice},
    worker,
};
use std::{sync::atomic::Ordering::Relaxed, time::Duration};
use t3_client::{Client, Destination, Launch, Submission, Unconfirmed, expired};
use tauri::{AppHandle, Manager};

pub fn pairing(app: &AppHandle) {
    notice::show(
        app,
        Notice::new(
            "Connect to T3 Code",
            "Allow full access to run tasks using each project’s default mode.",
            "Connect",
            Action::Connect,
        ),
    );
}

pub fn refresh(app: &AppHandle, interactive: bool) {
    if app.state::<State>().refreshing.swap(true, Relaxed) {
        return;
    }
    worker(app, move |app| {
        let state = app.state::<State>();
        let controls = app.state::<Controls>();
        let pair = !Client::paired() || state.reconnect.load(Relaxed);
        if pair && !interactive {
            pairing(&app);
        } else {
            let _ = controls.connect.set_enabled(false);
            let _ = controls.connect.set_text("Connecting…");
            match Client::open(pair).and_then(|mut c| destinations::load(&app, &mut c)) {
                Ok(()) => {
                    state.reconnect.store(false, Relaxed);
                    let _ = controls.connect.set_text("Refresh projects");
                    if interactive {
                        notice::show(
                            &app,
                            Notice::plain(
                                if pair {
                                    "Connected to T3 Code"
                                } else {
                                    "Projects updated"
                                },
                                if controls.registered {
                                    format!("Press {SHORTCUT} to capture.")
                                } else {
                                    "Choose Capture in the ScreenAsk menu.".to_string()
                                },
                            ),
                        );
                    }
                }
                Err(err) => {
                    let reconnect = pair || expired(&err);
                    state.reconnect.store(reconnect, Relaxed);
                    let _ = controls.connect.set_text(if reconnect {
                        "Reconnect to T3 Code…"
                    } else {
                        "Refresh projects"
                    });
                    notice::show(
                        &app,
                        Notice::new(
                            "T3 Code unavailable",
                            if reconnect {
                                "Open T3 Code and check Sharing & access."
                            } else {
                                "Open T3 Code to refresh your projects."
                            },
                            "Try again",
                            Action::Connect,
                        ),
                    );
                }
            }
            let _ = controls.connect.set_enabled(true);
        }
        state.refreshing.store(false, Relaxed);
    });
}

pub fn open(app: &AppHandle, link: Option<String>) {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else {
        "/usr/bin/open"
    };
    if let Some(link) = link
        && std::process::Command::new(program)
            .arg(link)
            .spawn()
            .is_ok()
    {
        return;
    }
    notice::show(
        app,
        Notice::plain(
            "Open T3 Code",
            "Find this thread in your recent conversations.",
        ),
    );
}

pub fn send(app: &AppHandle, request: Submission, reconnect: bool, monitor: tauri::Monitor) {
    worker(app, move |app| {
        let result = Client::open(reconnect).and_then(|mut c| {
            if reconnect {
                app.state::<State>().reconnect.store(false, Relaxed);
                refresh(&app, false);
            }
            c.launch(&request)
        });
        match result {
            Ok(launch) => {
                let title = match &request.destination {
                    Destination::Quick(model) => {
                        drop(request.png);
                        return crate::answer::follow(&app, launch, monitor, model);
                    }
                    Destination::New(p) => {
                        format!("Started in {}", p.as_ref().map_or("Scratch", |p| &p.title))
                    }
                    Destination::Reply(t) => format!("Sent to {}", t.title),
                };
                destinations::remember(&app, &request, &launch);
                notice::show(
                    &app,
                    Notice::new(
                        title,
                        request.message,
                        "Open",
                        Action::Open(launch.link.clone()),
                    ),
                );
                drop(request.png);
                follow(&app, launch);
            }
            Err(err) => {
                if err.is::<Unconfirmed>()
                    && !expired(&err)
                    && let Destination::Reply(t) = &request.destination
                {
                    notice::show(
                        &app,
                        Notice::new(
                            "Couldn’t confirm delivery",
                            "Check the thread before sending again to avoid a duplicate.",
                            "Check thread",
                            Action::Open(t.link.clone()),
                        ),
                    );
                    return;
                }
                let auth =
                    expired(&err) || (reconnect && app.state::<State>().reconnect.load(Relaxed));
                if auth {
                    app.state::<State>().reconnect.store(true, Relaxed);
                    let _ = app
                        .state::<Controls>()
                        .connect
                        .set_text("Reconnect to T3 Code…");
                }
                let (title, body, label) = if auth {
                    (
                        "Connection expired",
                        "Reconnect to send this selection. Dismiss to discard it.",
                        "Connect and retry",
                    )
                } else {
                    (
                        "Couldn’t confirm T3 received this",
                        "Check T3 Code and try again. Dismiss to discard this selection.",
                        "Retry",
                    )
                };
                notice::show(
                    &app,
                    Notice::new(
                        title,
                        body,
                        label,
                        Action::Retry(Box::new(request), auth, monitor),
                    ),
                );
            }
        }
    })
}

pub fn reply(launch: &Launch, quick: bool) -> anyhow::Result<t3_client::Update> {
    let mut client = Client::open(false)?;
    for i in 0..720 {
        let seconds = if quick && i < 30 {
            1
        } else if i < 10 || quick && i < 60 {
            2
        } else {
            10
        };
        std::thread::sleep(Duration::from_secs(seconds));
        let update = client.read(launch)?;
        if !matches!(
            update.status.as_str(),
            "preparing" | "queued" | "running" | "starting"
        ) {
            return Ok(update);
        }
    }
    anyhow::bail!("Timeout")
}

pub fn title(status: &str) -> &'static str {
    match status {
        "completed" => "T3 replied",
        "waiting" => "T3 needs your input",
        "failed" => "T3 couldn’t finish the task",
        "cancelled" => "Thread cancelled",
        _ => "Thread stopped",
    }
}

fn follow(app: &AppHandle, launch: Launch) {
    let status = reply(&launch, false).map(|u| (title(&u.status).to_string(), u.answer));
    let notification = match status {
        Ok((title, Some(body))) => Notice::reply(title, body, launch.link),
        Ok((title, None)) => Notice::new(
            title,
            "View the thread in T3 Code.",
            "Open",
            Action::Open(launch.link),
        ),
        Err(_) => Notice::new(
            "Couldn’t check the reply",
            "Open the thread to check its progress.",
            "Open",
            Action::Open(launch.link),
        ),
    };
    notice::show(app, notification);
}
