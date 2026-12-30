use crate::{
    State, answer, destinations,
    menu::{Controls, SHORTCUT},
    notice::{self, Action, Notice},
    session::{Conversation, Session},
    settings, worker,
};
use std::sync::atomic::Ordering::Relaxed;
use t3_client::{Client, Destination, Submission, Unconfirmed, expired};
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
            settings::refresh(&app);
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
        settings::refresh(&app);
    });
}

pub fn browse(link: &str) -> bool {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else {
        "/usr/bin/open"
    };
    std::process::Command::new(program)
        .arg(link)
        .spawn()
        .is_ok()
}

pub fn open(app: &AppHandle, link: Option<String>) {
    if link.is_some_and(|link| browse(&link)) {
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

pub fn connect(app: &AppHandle, reconnect: bool) -> anyhow::Result<Client> {
    let client = Client::open(reconnect)?;
    if reconnect {
        app.state::<State>().reconnect.store(false, Relaxed);
        refresh(app, false);
    }
    Ok(client)
}

/// Whether the user has to approve the connection again. Updates the menu if so.
pub fn lost_access(app: &AppHandle, err: &anyhow::Error, reconnect: bool) -> bool {
    let state = app.state::<State>();
    let lost = expired(err) || (reconnect && state.reconnect.load(Relaxed));
    if lost {
        state.reconnect.store(true, Relaxed);
        let _ = app
            .state::<Controls>()
            .connect
            .set_text("Reconnect to T3 Code…");
    }
    lost
}

pub fn send(app: &AppHandle, request: Submission, reconnect: bool, monitor: tauri::Monitor) {
    worker(app, move |app| {
        match connect(&app, reconnect).and_then(|mut c| c.launch(&request)) {
            Ok(launch) => {
                let title = match &request.destination {
                    Destination::Quick(model) => {
                        drop(request.png);
                        let session = Session::T3 {
                            launch,
                            quick: true,
                        };
                        return answer::follow(&app, session, &monitor, answer::label(model));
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
                let session = Session::T3 {
                    launch,
                    quick: false,
                };
                notice::converse(&app, &Conversation::new(session));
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
                let auth = lost_access(&app, &err, reconnect);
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

pub fn title(status: &str) -> &'static str {
    match status {
        "completed" => "T3 replied",
        "waiting" => "T3 needs your input",
        "failed" => "T3 couldn’t finish the task",
        "cancelled" => "Thread cancelled",
        _ => "Thread stopped",
    }
}
