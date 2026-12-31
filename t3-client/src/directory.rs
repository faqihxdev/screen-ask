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
    pub unavailable: bool,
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
}
