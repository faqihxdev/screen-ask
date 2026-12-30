use crate::{
    State, capture, delivery, glass, is_active, markdown,
    menu::Controls,
    notice,
    session::{Conversation, Draft, Failure, Session},
    worker,
};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};
use t3_client::{QuickModel, Update};
use tauri::{
    AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

#[derive(Default)]
pub struct Answers {
    windows: HashMap<String, Arc<Answer>>,
    latest: Option<Arc<Answer>>,
}

pub struct Answer {
    label: String,
    pub conversation: Arc<Conversation>,
    model: String,
    result: Mutex<Option<Reply>>,
    lifecycle: Mutex<Lifecycle>,
    /// Opened from the menu, so it takes the keyboard when it appears.
    focus: AtomicBool,
}

#[derive(Default)]
struct Lifecycle {
    opened: bool,
    settled: bool,
}

#[derive(serde::Serialize)]
pub struct Content {
    model: String,
    reply: Option<Reply>,
    draft: Option<Draft>,
    /// Where Open leads.
    open: Option<String>,
    /// The capture still needs an answer.
    retry: bool,
}

#[derive(Clone, serde::Serialize)]
pub struct Reply {
    title: String,
    body: String,
    html: String,
}

impl Answer {
    fn new(session: Session, model: String) -> Arc<Self> {
        Arc::new(Self {
            label: format!("answer-{}", uuid::Uuid::new_v4()),
            conversation: Conversation::new(session),
            model,
            result: Mutex::default(),
            lifecycle: Mutex::default(),
            focus: AtomicBool::default(),
        })
    }

    fn finish(&self, update: Result<Update, Failure>) -> bool {
        let session = self.conversation.session();
        let mut success = false;
        let (title, body, html) = match &update {
            Ok(u) => {
                let body = u.answer.as_deref().filter(|s| !s.trim().is_empty());
                let completed = u.status == "completed";
                success = completed && body.is_some();
                let title = if completed {
                    "Quick answer".into()
                } else {
                    session.title(&u.status)
                };
                let body = body.unwrap_or(session.silent());
                (title, body, markdown::render(body))
            }
            Err(failure) => {
                let (title, body) = session.explain(failure);
                (title, body, markdown::plain(body))
            }
        };
        *self.result.lock().unwrap() = Some(Reply {
            title: title.into(),
            html,
            body: body.into(),
        });
        success
    }
}

pub fn get(app: &AppHandle, window: &WebviewWindow) -> Result<Arc<Answer>, String> {
    app.state::<State>()
        .answers
        .lock()
        .unwrap()
        .windows
        .get(window.label())
        .cloned()
        .ok_or("Answer closed".into())
}

pub fn label(model: &QuickModel) -> String {
    let name = match model.model.as_str() {
        "claude-opus-5-5" => "Opus 5.5",
        "gemini-4-neon" => "Gemini 4 Neon",
        id => id,
    };
    let fast = model.options.get("fastMode").is_some_and(|v| v == true);
    format!("{name}{}", if fast { " · Fast" } else { "" })
}

pub fn follow(app: &AppHandle, session: Session, monitor: &Monitor, model: String) {
    let job = Answer::new(session, model);
    let created = create(app, monitor, &job).is_ok();
    if !created && matches!(job.conversation.session(), Session::Tool(_)) {
        return notice::converse(app, &job.conversation);
    }
    // Without a window the thread in the tool is the only place to read the reply.
    job.lifecycle.lock().unwrap().opened = !created;
    converse(app, &job);
    if !created {
        notice::show(
            app,
            notice::Notice::new(
                "Quick answer",
                "Read the reply in T3 Code.",
                "Open",
                notice::Action::Continue(job.conversation.session()),
            ),
        );
    }
}

fn refresh(app: &AppHandle, job: &Answer) -> bool {
    app.get_webview_window(&job.label)
        .is_some_and(|w| w.eval("window.refreshAnswer?.()").is_ok())
}

/// Runs the turn the conversation is claimed for and shows how it went.
pub fn converse(app: &AppHandle, job: &Arc<Answer>) {
    if job.conversation.session().unanswered().is_some() {
        job.result.lock().unwrap().take();
    }
    let result = job.conversation.run(app, || {
        refresh(app, job);
    });
    let failed = !matches!(result, Ok(_) | Err(Failure::Unchecked));
    if failed {
        if job.conversation.stopped() {
            job.finish(result);
        }
        // The question has no answer yet, so bring back a window that closed in the meantime.
        if !refresh(app, job)
            && let Ok(screen) = capture::active_monitor(app)
        {
            let _ = create(app, &screen, job);
        }
        return;
    }
    let success = job.finish(result);
    if success && let Some(controls) = app.try_state::<Controls>() {
        app.state::<State>().answers.lock().unwrap().latest = Some(job.clone());
        let _ = controls.last_answer.set_enabled(true);
    }
    refresh(app, job);
    if !success {
        return;
    }
    // Serialize settlement with Open so that even a click during the RPC wins.
    let mut state = job.lifecycle.lock().unwrap();
    if !state.opened {
        // `settle` also returns false for a thread that a reply left settled.
        state.settled |= job.conversation.session().settle();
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
        job.focus.store(true, Relaxed);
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
        .accept_first_mouse(true)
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
pub fn answer_content(app: AppHandle, window: WebviewWindow) -> Result<Content, String> {
    let job = get(&app, &window)?;
    let reply = job.result.lock().unwrap().clone();
    Ok(Content {
        model: job.model.clone(),
        reply,
        draft: job.conversation.draft(),
        open: job.conversation.session().opens().map(str::to_owned),
        retry: job.conversation.stopped(),
    })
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
        let _ = window.set_min_size(Some(tauri::LogicalSize::new(320., 224.)));
    }
    if crate::smoke_test() {
        static CHECKED: AtomicBool = AtomicBool::new(false);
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
            worker(&app, move |app| converse(&app, &job));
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
            } else if !CHECKED.swap(true, Relaxed) {
                crate::session::check(&window).map_err(|e| e.to_string())?;
            }
        }
    } else if !is_active(&app) {
        notice::present(&window).map_err(|e| e.to_string())?;
        if job.focus.swap(false, Relaxed) {
            window.set_focus().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn close_answer(app: AppHandle, window: WebviewWindow, open: bool) -> Result<(), String> {
    let job = get(&app, &window)?;
    if open {
        worker(&app, move |app| {
            let mut state = job.lifecycle.lock().unwrap();
            let session = job.conversation.session();
            state.opened = true;
            if state.settled && session.reopen().is_ok() {
                state.settled = false;
            }
            session.open(&app);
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
    let job = Answer::new(Session::Test { failed: false }, "Synthetic".into());
    create(app, &app.state::<Monitor>(), &job)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_completed_answers_are_eligible_for_settlement() {
        let job = Answer::new(Session::Test { failed: false }, "Model".into());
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
