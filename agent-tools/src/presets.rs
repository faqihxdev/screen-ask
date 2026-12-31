use crate::{Output, Tool};

pub const BUILT_IN: [&str; 3] = ["claude", "codex", "antigravity"];

pub fn preset(id: &str) -> Option<Tool> {
    let tool =
        |name: &str, new: &[&str], resume: &[&str], open: &[&str], output, models: &[&str]| {
            let words = |list: &[&str]| list.iter().map(|word| (*word).to_owned()).collect();
            Tool {
                id: id.to_owned(),
                name: name.to_owned(),
                new: words(new),
                resume: Some(words(resume)),
                open: Some(words(open)),
                output,
                models: words(models),
            }
        };
    // Claude Code attaches an @ mention only up to a few hundred kilobytes and otherwise
    // leaves the model to read the file, which needs --add-dir outside the working folder.
    const CLAUDE_PROMPT: &str = "{prompt}\n\n@\"{image}\"";
    Some(match id {
        "claude" => tool(
            "Claude Code",
            &[
                "claude",
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--model",
                "{model}",
                "--effort",
                "{effort}",
                "--add-dir",
                "{image_dir}",
                "--",
                CLAUDE_PROMPT,
            ],
            &[
                "claude",
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--resume",
                "{session}",
                "--model",
                "{model}",
                "--effort",
                "{effort}",
                "--add-dir",
                "{image_dir}",
                "--",
                CLAUDE_PROMPT,
            ],
            &["claude", "--resume", "{session}"],
            Output::Claude,
            // Aliases follow the latest model. The other tools only take versioned names.
            &["sonnet", "opus", "haiku", "fable"],
        ),
        "codex" => tool(
            "Codex",
            &[
                "codex",
                "exec",
                "--json",
                "--skip-git-repo-check",
                "-m",
                "{model}",
                "--effort",
                "{effort}",
                "--service-tier",
                "{speed}",
                "-i",
                "{image}",
                "--",
                "{prompt}",
            ],
            &[
                "codex",
                "exec",
                "resume",
                "--json",
                "--skip-git-repo-check",
                "-m",
                "{model}",
                "--effort",
                "{effort}",
                "-i",
                "{image}",
                "--",
                "{session}",
                "{prompt}",
            ],
            &["codex", "resume", "--", "{session}"],
            Output::Codex,
            &[],
        ),
        "antigravity" => tool(
            "Antigravity",
            &[
                "agy",
                "--output-format",
                "stream-json",
                "--model",
                "{model}",
                "-p",
                "{prompt}\n\n@\"{image}\"",
            ],
            &[
                "agy",
                "--output-format",
                "stream-json",
                "--conversation",
                "{session}",
                "--model",
                "{model}",
                "-p",
                "{prompt}\n\n@\"{image}\"",
            ],
            &["agy", "--conversation", "{session}"],
            Output::Antigravity,
            &[],
        ),
        _ => return None,
    })
}
