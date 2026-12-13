use crate::{
    State,
    menu::{Controls, SHORTCUT},
    notice::{self, Action, Notice},
    worker,
};
use std::{sync::atomic::Ordering::Relaxed, time::Duration};
use t3_client::{Client, Launch, Submission, expired};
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
            match Client::open(pair).and_then(|mut c| c.projects()) {
                Ok(projects) => {
                    *state.projects.lock().unwrap() = projects;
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

pub fn send(app: &AppHandle, request: Submission, reconnect: bool) {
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
                *app.state::<State>().latest.lock().unwrap() = launch.link.clone();
                let _ = app.state::<Controls>().open.set_enabled(true);
                let target = request.project.as_ref().map_or("Scratch", |p| &p.title);
                notice::show(
                    &app,
                    Notice::new(
                        format!("Started in {target}"),
                        request.message,
                        "Open",
                        Action::Open(launch.link.clone()),
                    ),
                );
                drop(request.png);
                follow(&app, launch);
            }
            Err(err) => {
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
                    Notice::new(title, body, label, Action::Retry(request, auth)),
                );
            }
        }
    })
}

fn follow(app: &AppHandle, launch: Launch) {
    let status = (|| -> anyhow::Result<_> {
        let mut client = Client::open(false)?;
        for i in 0..720 {
            std::thread::sleep(Duration::from_secs(if i < 10 { 2 } else { 10 }));
            let update = client.read(&launch)?;
            let title: String = match update.status.as_str() {
                "preparing" | "queued" | "running" | "starting" => continue,
                "completed" => "T3 replied".into(),
                "waiting" => "T3 needs your input".into(),
                "failed" => "T3 couldn’t finish the task".into(),
                "cancelled" => "Thread cancelled".into(),
                _ => "Thread stopped".into(),
            };
            return Ok((
                title,
                update
                    .answer
                    .unwrap_or_else(|| "View the thread in T3 Code.".into()),
            ));
        }
        anyhow::bail!("Timeout")
    })();
    let (title, body) = status.unwrap_or_else(|_| {
        (
            "Couldn’t check the reply".into(),
            "Open the thread to check its progress.".into(),
        )
    });
    notice::show(
        app,
        Notice::new(title, body, "Open", Action::Open(launch.link)),
    );
}
