use crate::{State, menu::Controls};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
use t3_client::{Client, Destination, Directory, Launch, Submission, Thread};
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct History {
    thread: Option<String>,
    project: Option<String>,
}

#[derive(Default, Clone, Serialize)]
pub struct Destinations {
    #[serde(flatten)]
    directory: Directory,
    history: History,
    #[serde(skip)]
    loaded: Option<Instant>,
}

fn file(app: &AppHandle) -> Option<PathBuf> {
    Some(
        app.path()
            .app_local_data_dir()
            .ok()?
            .join("destinations.json"),
    )
}

impl Destinations {
    pub fn stale(&self) -> bool {
        self.loaded
            .is_none_or(|t| t.elapsed() > Duration::from_secs(30))
    }

    pub fn restore(&mut self, app: &AppHandle) {
        if let Some(bytes) = file(app).and_then(|path| fs::read(path).ok()) {
            self.history = serde_json::from_slice(&bytes).unwrap_or_default();
        }
    }

    pub fn latest(&self) -> Option<&Thread> {
        let id = self.history.thread.as_ref()?;
        self.directory.threads.iter().find(|t| t.id == *id)
    }

    pub fn resolve(
        &self,
        project: Option<String>,
        thread: Option<String>,
    ) -> Result<Destination, String> {
        if let Some(id) = thread {
            return self
                .directory
                .threads
                .iter()
                .find(|t| t.id == id && t.project.as_ref().map(|p| &p.id) == project.as_ref())
                .cloned()
                .map(Destination::Reply)
                .ok_or_else(|| "Choose another thread or refresh projects from the menu.".into());
        }
        let project = project
            .map(|id| {
                self.directory
                    .projects
                    .iter()
                    .find(|p| p.id == id)
                    .cloned()
                    .ok_or("Refresh projects and try again.")
            })
            .transpose()?;
        Ok(Destination::New(project))
    }

    fn record(&mut self, request: &Submission, launch: &Launch) {
        let project = request.destination.project().cloned();
        if let Some(p) = &project {
            self.history.project = Some(p.id.clone())
        }
        self.history.thread = Some(launch.thread_id.clone());
        self.directory.threads.retain(|t| t.id != launch.thread_id);
        self.directory.threads.insert(
            0,
            Thread {
                id: launch.thread_id.clone(),
                title: request.title(),
                project,
                link: launch.link.clone(),
                updated: String::new(),
                status: "running".into(),
                quiet: false,
            },
        );
    }
}

pub fn remember(app: &AppHandle, request: &Submission, launch: &Launch) {
    let state = app.state::<State>();
    let mut destinations = state.destinations.lock().unwrap();
    destinations.record(request, launch);
    if let Some(path) = file(app)
        && let Ok(bytes) = serde_json::to_vec(&destinations.history)
        && let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_ok()
    {
        let _ = fs::write(path, bytes);
    }
    drop(destinations);
    let _ = app.state::<Controls>().open.set_enabled(true);
}

pub fn load(app: &AppHandle, client: &mut Client) -> anyhow::Result<()> {
    let state = app.state::<State>();
    let previous = state.destinations.lock().unwrap().history.thread.clone();
    let directory = client.directory()?;
    let mut data = state.destinations.lock().unwrap();
    if data.history.thread != previous {
        return Ok(());
    }
    data.loaded = Some(Instant::now());
    data.directory = directory;
    let has_latest = data.latest().is_some();
    drop(data);
    let _ = app.state::<Controls>().open.set_enabled(has_latest);
    Ok(())
}

#[tauri::command]
pub async fn destinations(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<Option<Destinations>, String> {
    if window.label() != "capture" || crate::smoke_test() {
        return Err("Invalid window".into());
    }
    let state = app.state::<State>();
    if state.destinations.lock().unwrap().stale() {
        if state
            .refreshing
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return Ok(None);
        }
        let handle = app.clone();
        let result = tauri::async_runtime::spawn_blocking(move || {
            Client::open(false).and_then(|mut c| load(&handle, &mut c))
        })
        .await;
        state
            .refreshing
            .store(false, std::sync::atomic::Ordering::Release);
        if !matches!(result, Ok(Ok(()))) {
            return Err("Unable to refresh destinations".into());
        }
    }
    Ok(Some(state.destinations.lock().unwrap().clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3_client::Project;
    #[test]
    fn scratch_preserves_last_project_and_does_not_reuse_a_thread() {
        let mut data = Destinations::default();
        data.directory.projects.push(Project {
            id: "p".into(),
            title: "Project".into(),
        });
        let mut request = Submission {
            destination: data.resolve(Some("p".into()), None).unwrap(),
            message: "Private title".into(),
            request_id: uuid::Uuid::new_v4(),
            png: vec![9],
        };
        let mut launch = Launch {
            thread_id: "first".into(),
            run_id: "run".into(),
            link: None,
        };
        data.record(&request, &launch);
        assert!(data.resolve(None, Some("first".into())).is_err());
        assert!(matches!(
            data.resolve(Some("p".into()), Some("first".into())),
            Ok(Destination::Reply(_))
        ));
        request.destination = data.resolve(None, None).unwrap();
        assert!(matches!(request.destination, Destination::New(None)));
        launch.thread_id = "second".into();
        data.record(&request, &launch);
        assert_eq!(data.latest().unwrap().id, "second");
        assert_eq!(
            serde_json::to_value(&data.history).unwrap(),
            serde_json::json!({"thread":"second","project":"p"})
        );
        assert!(data.resolve(None, Some("missing".into())).is_err());
    }
}
