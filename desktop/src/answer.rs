use crate::{State, capture, delivery, glass, is_active, markdown, menu::Controls, notice, worker};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use t3_client::{Client, Launch, QuickModel, Update};
use tauri::{
    AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

#[derive(Default)]
pub struct Answers {
    windows: HashMap<String, Arc<Answer>>,
    latest: Option<Arc<Answer>>,
}

struct Answer {
    label: String,
    launch: Launch,
    model: String,
    result: Mutex<Option<Reply>>,
    lifecycle: Mutex<Lifecycle>,
}

#[derive(Default)]
struct Lifecycle {
    opened: bool,
    settled: bool,
}

#[derive(Clone, serde::Serialize)]
pub struct Reply {
    title: String,
    body: String,
    html: String,
}

impl Answer {
    fn new(launch: Launch, model: String) -> Arc<Self> {
        Arc::new(Self {
            label: format!("answer-{}", uuid::Uuid::new_v4()),
            launch,
            model,
            result: Mutex::default(),
            lifecycle: Mutex::default(),
        })
    }

    fn finish(&self, update: anyhow::Result<Update>) -> bool {
        let (title, body, completed) = match update {
            Ok(u) => {
                let completed = u.status == "completed";
                (
                    if completed {
                        "Quick answer"
                    } else {
                        delivery::title(&u.status)
                    },
                    u.answer,
                    completed,
                )
            }
            Err(_) => ("Couldn’t check the reply", None, false),
        };
        let body = body.filter(|s| !s.trim().is_empty());
        let success = completed && body.is_some();
        let body = body.unwrap_or_else(|| "Open the thread in T3 Code for details.".into());
        *self.result.lock().unwrap() = Some(Reply {
            title: title.into(),
            html: markdown::render(&body),
            body,
        });
        success
    }
}

fn get(app: &AppHandle, window: &WebviewWindow) -> Result<Arc<Answer>, String> {
    app.state::<State>()
        .answers
        .lock()
        .unwrap()
        .windows
        .get(window.label())
        .cloned()
        .ok_or("Answer closed".into())
}

pub fn follow(app: &AppHandle, launch: Launch, monitor: Monitor, model: &QuickModel) {
    let name = match model.model.as_str() {
        "claude-opus-5-5" => "Opus 5.5",
        "gemini-4-neon" => "Gemini 4 Neon",
        id => id,
    };
    let fast = model.options.get("fastMode").is_some_and(|v| v == true);
    let job = Answer::new(
        launch,
        format!("{name}{}", if fast { " · Fast" } else { "" }),
    );
    let created = create(app, &monitor, &job).is_ok();
    let success = job.finish(delivery::reply(&job.launch, true));
    if success {
        app.state::<State>().answers.lock().unwrap().latest = Some(job.clone());
        let _ = app.state::<Controls>().last_answer.set_enabled(true);
    }
    if let Some(window) = app.get_webview_window(&job.label) {
        let _ = window.eval("window.refreshAnswer?.()");
    } else if !created {
        notice::show(
            app,
            notice::Notice::new(
                "Quick answer",
                "Read the reply in T3 Code.",
                "Open",
                notice::Action::Open(job.launch.link.clone()),
            ),
        );
        return;
    }
    if !success || job.launch.link.is_none() {
        return;
    }
    // Serialize settlement with Open so that even a click during the RPC wins.
    if let Ok(mut client) = Client::open(false) {
        let mut state = job.lifecycle.lock().unwrap();
        if !state.opened {
            state.settled = client.settle_answer(&job.launch).unwrap_or(false);
        }
    }
}

pub fn restore(app: &AppHandle) {
    if is_active(app) {
        return;
    }
    let job = app.state::<State>().answers.lock().unwrap().latest.clone();
    let Some(job) = job else { return };
    if let Some(w) = app.get_webview_window(&job.label) {
        let _ = w.set_focus();
    } else if let Ok(screen) = capture::active_monitor(app) {
        let _ = create(app, &screen, &job);
    }
}

fn create(app: &AppHandle, monitor: &Monitor, job: &Arc<Answer>) -> anyhow::Result<()> {
    let state = app.state::<State>();
    let offset = {
        let mut answers = state.answers.lock().unwrap();
        let offset = (answers.windows.len() % 5) as i32;
        answers.windows.insert(job.label.clone(), job.clone());
        offset
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let inset = ((6. + f64::from(offset) * 26.) * scale) as i32;
    let width = 446_f64.min(f64::from(area.size.width) / scale - 12.);
    let window = WebviewWindowBuilder::new(app, &job.label, WebviewUrl::App("answer.html".into()))
        .title("ScreenAsk · Quick answer")
        .inner_size(width, 100.)
        .min_inner_size(320., 96.)
        .transparent(true)
        .shadow(false)
        .decorations(false)
        .resizable(true)
        .skip_taskbar(true)
        .focused(false)
        .always_on_top(true)
        .visible(false)
        .on_navigation(|url| {
            matches!(
                (url.scheme(), url.host_str()),
                ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
            ) && url.path() == "/answer.html"
        })
        .disable_drag_drop_handler()
        .build();
    let window = window.inspect_err(|_| {
        state.answers.lock().unwrap().windows.remove(&job.label);
    })?;
    glass::apply(&window);
    let handle = app.clone();
    let label = job.label.clone();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            handle
                .state::<State>()
                .answers
                .lock()
                .unwrap()
                .windows
                .remove(&label);
        }
    });
    let pos = PhysicalPosition::new(
        area.position.x + (area.size.width as i32 - (width * scale).round() as i32 - inset).max(0),
        area.position.y + (area.size.height as i32 - (100. * scale).round() as i32 - inset).max(0),
    );
    #[cfg(windows)]
    window.set_position(pos)?;
    #[cfg(target_os = "macos")]
    window.set_position(pos.to_logical::<f64>(scale))?;
    Ok(())
}

#[tauri::command]
pub fn answer_content(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<(String, Option<Reply>), String> {
    let job = get(&app, &window)?;
    let reply = job.result.lock().unwrap().clone();
    Ok((job.model.clone(), reply))
}

#[tauri::command]
pub async fn fit_answer(app: AppHandle, window: WebviewWindow, height: u32) -> Result<(), String> {
    let job = get(&app, &window)?;
    let fit = || -> anyhow::Result<()> {
        let monitor = window
            .current_monitor()?
            .ok_or_else(|| anyhow::anyhow!("No display"))?;
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        let old = window.outer_size()?;
        let pos = window.outer_position()?;
        let h = ((f64::from(height.clamp(100, 600)) * scale).ceil() as u32).min(area.size.height);
        let size = PhysicalSize::new(old.width, h);
        let target = PhysicalPosition::new(
            pos.x,
            (pos.y + old.height as i32 - h as i32).max(area.position.y),
        );
        #[cfg(windows)]
        {
            window.set_position(target)?;
            window.set_size(size)?;
        }
        #[cfg(target_os = "macos")]
        {
            window.set_size(size.to_logical::<f64>(scale))?;
            window.set_position(target.to_logical::<f64>(scale))?;
        }
        Ok(())
    };
    let fitted = fit().is_ok();
    if job.result.lock().unwrap().is_some() {
        let _ = window.set_min_size(Some(tauri::LogicalSize::new(320., 180.)));
    }
    if crate::smoke_test() {
        if !fitted
            || window
                .current_monitor()
                .ok()
                .flatten()
                .as_ref()
                .map(Monitor::position)
                != Some(app.state::<Monitor>().position())
        {
            app.exit(8);
            return Ok(());
        }
        if job.result.lock().unwrap().is_none() {
            #[cfg(feature = "perf")]
            crate::perf::mark(&app, "answer");
            job.finish(Ok(Update {
                status: "completed".into(),
                answer: Some("**90 minutes**\n\n```txt\nexample\n```".into()),
            }));
            let _ = window.eval("window.refreshAnswer()");
        } else {
            #[cfg(feature = "perf")]
            if crate::perf::enabled() {
                crate::perf::stop(&app, "answer");
                crate::perf::save(&app);
                app.exit(0);
                return Ok(());
            }
            if !window
                .outer_size()
                .is_ok_and(|s| s.height > (110. * window.scale_factor().unwrap_or(1.)) as u32)
            {
                app.exit(7);
            } else if crate::settings::create(&app).is_err() {
                app.exit(9);
            }
        }
    } else if !is_active(&app) {
        window.show().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn close_answer(app: AppHandle, window: WebviewWindow, open: bool) -> Result<(), String> {
    let job = get(&app, &window)?;
    if open {
        worker(&app, move |app| {
            let mut state = job.lifecycle.lock().unwrap();
            state.opened = true;
            if state.settled
                && Client::open(false)
                    .and_then(|mut c| c.reopen_answer(&job.launch))
                    .is_ok()
            {
                state.settled = false;
            }
            delivery::open(&app, job.launch.link.clone());
        });
    }
    window.destroy().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn open_link(app: AppHandle, window: WebviewWindow, url: String) -> Result<(), String> {
    if window.label() != "notice" || !notice::showing_reply(&app) {
        get(&app, &window)?;
    }
    let url = markdown::web_url(&url).ok_or("Invalid link")?;
    delivery::open(&app, Some(url));
    Ok(())
}

pub fn check(app: &AppHandle) -> anyhow::Result<()> {
    let job = Answer::new(
        Launch {
            thread_id: "test".into(),
            run_id: "test".into(),
            link: None,
        },
        "Synthetic".into(),
    );
    create(app, &app.state::<Monitor>(), &job)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_completed_answers_are_eligible_for_settlement() {
        let job = Answer::new(
            Launch {
                thread_id: "a".into(),
                run_id: "r".into(),
                link: None,
            },
            "Model".into(),
        );
        for (status, text, success) in [
            ("waiting", "Can you clarify?", false),
            ("failed", "Stopped", false),
            ("completed", " ", false),
            ("completed", "**Yes**", true),
        ] {
            assert_eq!(
                job.finish(Ok(Update {
                    status: status.into(),
                    answer: Some(text.into())
                })),
                success
            );
        }
        let result = job.result.lock().unwrap();
        let reply = result.as_ref().unwrap();
        assert_eq!(reply.body, "**Yes**");
        assert!(reply.html.contains("<strong>Yes</strong>"));
    }
}
