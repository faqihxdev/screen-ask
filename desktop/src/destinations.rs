use crate::{State, menu::Controls, sessions::Saved};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use t3_client::{Client, Destination, Directory, Launch, Project, Submission, Thread};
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

pub fn name(folder: &Path) -> String {
    folder.file_name().map_or_else(
        || folder.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// A folder in the shape of a T3 project, so the picker treats both alike.
fn project(folder: &Path, all: &[PathBuf]) -> Project {
    let title = name(folder);
    let twin = all.iter().any(|f| f != folder && name(f) == title);
    Project {
        id: folder.to_string_lossy().into_owned(),
        title: match folder.parent() {
            Some(parent) if twin => format!("{}/{title}", name(parent)),
            _ => title,
        },
    }
}

impl Destinations {
    /// A command tool's folders and sessions, newest session first.
    pub fn for_tool<'a>(folders: &[PathBuf], sessions: impl Iterator<Item = &'a Saved>) -> Self {
        let threads: Vec<_> = sessions
            .map(|s| Thread {
                id: s.session.clone(),
                title: s.title.clone(),
                project: s.folder.as_deref().map(|f| project(f, folders)),
                updated: s.updated.to_string(),
                status: "completed".into(),
                quiet: false,
                link: None,
            })
            .collect();
        let recent = threads.iter().find_map(|t| t.project.as_ref());
        Self {
            history: History {
                thread: threads.first().map(|t| t.id.clone()),
                project: recent.map(|p| p.id.clone()),
            },
            directory: Directory {
                scratch: None,
                projects: folders.iter().map(|f| project(f, folders)).collect(),
                threads,
                ..Default::default()
            },
            loaded: None,
        }
    }

    pub fn stale(&self) -> bool {
        self.loaded
            .is_none_or(|t| t.elapsed() > Duration::from_secs(30))
    }

    pub fn restore(&mut self, app: &AppHandle) {
        if let Some(bytes) = file(app).and_then(|path| fs::read(path).ok()) {
            self.history = serde_json::from_slice(&bytes).unwrap_or_default();
        }
    }

    pub fn scratch(&self) -> Option<&str> {
        self.directory.scratch.as_deref()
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

    #[test]
    fn a_tool_offers_its_folders_and_replies_where_the_session_ran() {
        let folders = ["code/site", "old/site", "code/api"].map(PathBuf::from);
        let saved = |session: &str, folder: Option<&str>| Saved {
            tool: "claude".into(),
            session: session.into(),
            title: "Why does it wrap?".into(),
            folder: folder.map(Into::into),
            updated: 7,
            model: None,
        };
        let sessions = [saved("s1", None), saved("s2", Some("gone/blog"))];
        let places = Destinations::for_tool(&folders, sessions.iter());
        let titles: Vec<_> = places.directory.projects.iter().map(|p| &p.title).collect();
        assert_eq!(titles, ["code/site", "old/site", "api"]);
        assert_eq!(places.latest().unwrap().id, "s1");
        assert_eq!(places.history.project.as_deref(), Some("gone/blog"));

        let resolve = |folder: Option<&str>, session: Option<&str>| {
            places.resolve(folder.map(Into::into), session.map(Into::into))
        };
        assert!(matches!(
            resolve(Some("gone/blog"), Some("s2")),
            Ok(Destination::Reply(t)) if t.id == "s2"
        ));
        assert!(matches!(resolve(None, None), Ok(Destination::New(None))));
        assert!(matches!(
            resolve(Some("code/api"), None),
            Ok(Destination::New(Some(p))) if p.id == "code/api"
        ));
        assert!(resolve(Some("code/api"), Some("s2")).is_err());
        assert!(resolve(Some("gone/blog"), None).is_err());
    }

    #[test]
    fn scratch_preserves_last_project_and_does_not_reuse_a_thread() {
        let mut data = Destinations::default();
        data.directory.projects.push(Project {
            id: "p".into(),
            title: "Project".into(),
        });
        let mut request = Submission {
            destination: data.resolve(Some("p".into()), None).unwrap(),
            model: None,
            message: "Private title".into(),
            request_id: uuid::Uuid::new_v4(),
            png: vec![9].into(),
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
