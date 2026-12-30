//! Names an agent's current step in a few words, such as "Reading main.rs".
use serde_json::Value;

pub const THINKING: &str = "Thinking";
pub const WRITING: &str = "Writing";

const LONGEST: usize = 90;

/// `tool` and `input` as the agent reports them. An unknown tool shows its own name.
pub fn step(tool: &str, input: &Value) -> String {
    let find = |keys: &[&str]| keys.iter().find_map(|key| input[*key].as_str());
    let file = || {
        find(&[
            "file_path",
            "notebook_path",
            "path",
            "Path",
            "AbsolutePath",
            "TargetFile",
            "DirectoryPath",
        ])
        .and_then(name)
    };
    let query = || find(&["pattern", "query", "Query", "Pattern"]);
    let text = match tool {
        "Read" | "read_file" | "view_file" | "list_dir" | "LS" => with("Reading", file(), "files"),
        "Edit"
        | "MultiEdit"
        | "NotebookEdit"
        | "edit_file"
        | "multi_replace_file_content"
        | "replace_file_content"
        | "sed_file"
        | "notebook_edit"
        | "file_change" => with("Editing", file(), "files"),
        "Write" | "write_file" | "write_to_file" => with("Writing", file(), "a file"),
        "Bash" | "PowerShell" | "run_command" | "command_execution" => {
            match find(&["description"]) {
                Some(description) => description.to_owned(),
                None => with(
                    "Running",
                    find(&["command", "CommandLine"]).map(command),
                    "a command",
                ),
            }
        }
        "Grep" | "Glob" | "grep_search" | "find_by_name" | "file_search" => {
            with("Searching for", query(), "files")
        }
        "WebSearch" | "search_web" | "web_search" => {
            with("Searching the web for", query(), "an answer")
        }
        "WebFetch" | "read_url_content" => {
            with("Reading", find(&["url", "Url"]).map(host), "a page")
        }
        "Task" | "Agent" | "invoke_subagent" => {
            with("Asking an agent to", find(&["description", "Role"]), "help")
        }
        "TodoWrite" | "todo_list" | "update_plan" => "Planning".into(),
        _ => with("Using", tool.rsplit("__").next(), "a tool"),
    };
    short(&text)
}

/// One line that fits under a reply.
pub fn short(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default().trim_end();
    match line.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line.to_owned(),
    }
}

fn with(verb: &str, object: Option<&str>, otherwise: &str) -> String {
    let object = object.map(str::trim).filter(|object| !object.is_empty());
    format!("{verb} {}", object.unwrap_or(otherwise))
}

fn name(path: &str) -> Option<&str> {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
}

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// Codex reports the shell around a command: `"C:\...\pwsh.exe" -Command 'cargo test'`.
fn command(line: &str) -> &str {
    let inner = [" -Command ", " -lc ", " -c "]
        .iter()
        .find_map(|flag| line.split_once(flag))
        .map_or(line, |(_, inner)| inner)
        .trim();
    ['\'', '"']
        .iter()
        .find_map(|quote| inner.strip_prefix(*quote)?.strip_suffix(*quote))
        .unwrap_or(inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn steps_name_what_the_agent_works_on() {
        for (tool, input, expected) in [
            (
                "Read",
                json!({"file_path":r"C:\code\app\main.rs"}),
                "Reading main.rs",
            ),
            (
                "Bash",
                json!({"command":"cargo test","description":"Run the tests"}),
                "Run the tests",
            ),
            (
                "command_execution",
                json!({"command":r#""C:\\Program Files\\pwsh.exe" -Command 'cargo test'"#}),
                "Running cargo test",
            ),
            (
                "command_execution",
                json!({"command":"/bin/zsh -lc \"npm run build\""}),
                "Running npm run build",
            ),
            (
                "WebFetch",
                json!({"url":"https://example.com/a?b"}),
                "Reading example.com",
            ),
            ("mcp__linear__get_issue", json!({}), "Using get_issue"),
            ("Edit", json!({}), "Editing files"),
        ] {
            assert_eq!(step(tool, &input), expected);
        }
        let long = step("run_command", &json!({"CommandLine":"é".repeat(300)}));
        assert_eq!(long.chars().count(), LONGEST + 1);
        assert_eq!(short("one\ntwo"), "one");
    }
}
