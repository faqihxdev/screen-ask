use crate::{Client, Project, deep_link, rpc::field, store};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Serialize)]
pub struct Thread {
    pub id: String,
    pub title: String,
    pub project: Option<Project>,
    pub updated: String,
    pub status: String,
    pub quiet: bool,
    #[serde(skip)]
    pub link: Option<String>,
}

#[derive(Default, Clone, Serialize)]
pub struct Directory {
    pub projects: Vec<Project>,
    /// The project behind Scratch, which can have settings of its own.
    pub scratch: Option<String>,
    pub threads: Vec<Thread>,
    /// The thread currently visible in T3 Code's frontmost window, when detected.
    pub current: Option<String>,
    pub unavailable: bool,
}

/// Matches Z-ordered T3 window titles (e.g. `"ScreenAsk / ScreenAsk development"`) to a unique
/// writable thread in `threads`. Returns `None` when two equally active threads share the title.
pub fn match_active_thread<'a>(threads: &'a [Thread], titles: &[String]) -> Option<&'a str> {
    for raw in titles {
        let title = strip_app_suffix(raw.trim());
        if title.is_empty() {
            continue;
        }
        let matches: Vec<&Thread> = threads
            .iter()
            .filter(|thread| {
                let project = thread
                    .project
                    .as_ref()
                    .map_or("Scratch", |p| p.title.as_str());
                title == format!("{project} / {}", thread.title)
                    || (thread.project.is_none() && title == thread.title)
            })
            .collect();
        if matches.is_empty() {
            continue;
        }
        let active: Vec<&Thread> = matches.iter().copied().filter(|t| !t.quiet).collect();
        let pool = if active.is_empty() { &matches } else { &active };
        if pool.len() == 1 {
            return Some(&pool[0].id);
        }
        return None;
    }
    None
}

fn strip_app_suffix(title: &str) -> &str {
    for suffix in [
        " — T3 Code (Nightly)",
        " - T3 Code (Nightly)",
        " — T3 Code",
        " - T3 Code",
    ] {
        if let Some(stripped) = title.strip_suffix(suffix) {
            return stripped.trim();
        }
    }
    title
}

impl Client {
    fn pages(
        &mut self,
        tool: &str,
        key: &str,
        mut args: Value,
        mut visit: impl FnMut(&Value) -> Result<()>,
    ) -> Result<()> {
        let mut cursor = 0;
        loop {
            args["cursor"] = cursor.into();
            args["limit"] = 100.into();
            let page = self.tool(tool, args.clone())?;
            for item in page[key].as_array().context("Invalid directory")? {
                visit(item)?;
            }
            if page["nextCursor"].is_null() {
                return Ok(());
            }
            let next = page["nextCursor"].as_u64().context("Invalid cursor")?;
            ensure!(next > cursor, "Invalid cursor.");
            cursor = next;
        }
    }

    pub fn directory(&mut self) -> Result<Directory> {
        let mut directory = Directory::default();
        let mut scratch = None;
        let root = store::home().join("scratch");
        self.pages("t3_project_list", "projects", json!({}), |p| {
            if p["archivedAt"].is_string() || p["deletedAt"].is_string() {
                return Ok(());
            }
            let id = field(p, "id")?.to_owned();
            let title = field(p, "title")?;
            if title == "Scratch"
                || p["workspaceRoot"]
                    .as_str()
                    .is_some_and(|s| std::path::Path::new(s) == root)
            {
                scratch = Some(id);
            } else {
                directory.projects.push(Project {
                    id,
                    title: title.into(),
                });
            }
            Ok(())
        })?;
        let projects: HashMap<_, _> = directory
            .projects
            .iter()
            .map(|p| (p.id.as_str(), p))
            .collect();
        let mut seen = HashSet::new();
        let result = self.pages(
            "t3_thread_list",
            "threads",
            json!({"allProjects":true,"includeSubagents":false}),
            |t| {
                if let Some(thread) = parse_thread(t, &projects, scratch.as_deref())
                    && seen.insert(thread.id.clone())
                {
                    directory.threads.push(thread);
                }
                Ok(())
            },
        );
        directory.unavailable = result.is_err();
        directory.scratch = scratch;
        Ok(directory)
    }
}

fn parse_thread(
    t: &Value,
    projects: &HashMap<&str, &Project>,
    scratch: Option<&str>,
) -> Option<Thread> {
    if t["archived"] == true || t["readOnly"] == true || t["relationshipToParent"] == "subagent" {
        return None;
    }
    let project_id = field(t, "projectId").ok()?;
    let project = if Some(project_id) == scratch {
        None
    } else {
        Some((*projects.get(project_id)?).clone())
    };
    Some(Thread {
        id: field(t, "threadId").ok()?.into(),
        title: field(t, "title").unwrap_or("Untitled thread").into(),
        project,
        updated: t["updatedAt"].as_str().unwrap_or_default().into(),
        status: t["status"].as_str().unwrap_or_default().into(),
        quiet: t["snoozed"] == true || t["settled"] == true,
        link: t["link"].as_str().and_then(deep_link),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_inaccessible_threads_and_identifies_scratch() {
        let p = Project {
            id: "p".into(),
            title: "Project".into(),
        };
        let projects = HashMap::from([("p", &p)]);
        let parse = |v: &Value| parse_thread(v, &projects, Some("scratch-id"));
        let mut row = json!({"projectId":"scratch-id","threadId":"t","title":"Example"});
        assert!(parse(&row).unwrap().project.is_none());
        row["projectId"] = "p".into();
        assert_eq!(parse(&row).unwrap().project.unwrap().id, "p");
        for key in ["readOnly", "archived"] {
            row[key] = true.into();
            assert!(parse(&row).is_none());
            row[key] = false.into();
        }
        row["projectId"] = "unknown".into();
        assert!(parse(&row).is_none());
    }

    #[test]
    fn matches_frontmost_t3_window_title_even_with_slashes_in_thread_name() {
        let project = Project {
            id: "p1".into(),
            title: "ScreenAsk".into(),
        };
        let thread =
            |id: &str, title: &str, project: Option<Project>, updated: &str, quiet| Thread {
                id: id.into(),
                title: title.into(),
                project,
                updated: updated.into(),
                status: "completed".into(),
                quiet,
                link: None,
            };
        let threads = vec![
            thread(
                "t1",
                "UI / UX polish",
                Some(project.clone()),
                "2027-01-02T10:00:00Z",
                false,
            ),
            thread("t2", "Quick note", None, "2027-01-02T11:00:00Z", false),
            thread(
                "t3",
                "UI / UX polish",
                Some(project),
                "2027-01-02T09:00:00Z",
                true,
            ),
        ];
        assert_eq!(
            match_active_thread(
                &threads,
                &["ScreenAsk / UI / UX polish — T3 Code (Nightly)".into()]
            ),
            Some("t1")
        );
        assert_eq!(
            match_active_thread(&threads, &["Scratch / Quick note".into()]),
            Some("t2")
        );
        assert_eq!(
            match_active_thread(&threads, &["Quick note".into()]),
            Some("t2")
        );
        assert_eq!(
            match_active_thread(&threads, &["Unrelated / Window".into()]),
            None
        );
        // Two active threads with the same project and title are ambiguous, so offer nothing.
        let ambiguous = vec![
            thread("a1", "Same title", None, "", false),
            thread("a2", "Same title", None, "2027-01-02T11:00:00Z", false),
        ];
        assert_eq!(
            match_active_thread(&ambiguous, &["Scratch / Same title".into()]),
            None
        );
    }
}
