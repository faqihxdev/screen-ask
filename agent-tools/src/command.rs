use crate::{Event, Output, Reply, Request, Status, Tool, home, output::Reader, preset, scratch};
use anyhow::{Context, Result};
use std::{
    env,
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Runs the tool to completion, reports what it writes and does, and returns its reply.
/// Blocks; call it from a worker thread.
pub fn run(request: &Request, sink: &mut dyn FnMut(Event)) -> Result<Reply> {
    let tool = request.tool;
    let template = match request.session {
        Some(_) => tool
            .resume
            .as_ref()
            .with_context(|| format!("{} can’t continue a session.", tool.name))?,
        None => &tool.new,
    };
    let folder = working_folder(request.folder)?;
    let path = |path: &Path| path.to_string_lossy().into_owned();
    let args = expand(
        template,
        &[
            ("{prompt}", Some(request.prompt.to_owned())),
            ("{image}", request.image.map(path)),
            (
                "{image_dir}",
                request.image.and_then(Path::parent).map(path),
            ),
            ("{folder}", Some(path(&folder))),
            ("{session}", request.session.map(str::to_owned)),
            ("{model}", request.model.map(str::to_owned)),
            ("{effort}", request.effort.map(str::to_owned)),
            ("{speed}", request.speed.map(str::to_owned)),
        ],
    );
    let mut command = command(&args)?;
    command.current_dir(folder);
    execute(tool, command, TIMEOUT, sink)
}

/// Starts the tool's `open` command detached. Built-in commands get a new terminal window.
pub fn open(tool: &Tool, folder: Option<&Path>, session: &str) -> Result<()> {
    let template = tool
        .open
        .as_ref()
        .with_context(|| format!("{} has no open command.", tool.name))?;
    let folder = working_folder(folder)?;
    let args = expand(
        template,
        &[
            ("{folder}", Some(folder.to_string_lossy().into_owned())),
            ("{session}", Some(session.to_owned())),
        ],
    );
    let mut command = command(&args)?;
    command.current_dir(&folder);
    let built_in = preset(&tool.id).and_then(|tool| tool.open);
    if built_in.as_ref() == Some(template) {
        terminal(command, &folder)
    } else {
        #[cfg(windows)]
        new_console(&mut command);
        detach(command)
    }
    .with_context(|| format!("Couldn’t open {}.", tool.name))
}

fn working_folder(folder: Option<&Path>) -> Result<PathBuf> {
    match folder {
        Some(folder) => {
            anyhow::ensure!(folder.is_dir(), "{} is not a folder.", folder.display());
            Ok(folder.to_owned())
        }
        None => {
            let folder = scratch();
            fs::create_dir_all(&folder).context("Couldn’t create the Scratch folder.")?;
            Ok(folder)
        }
    }
}

type Values<'a> = [(&'a str, Option<String>)];

fn expand(template: &[String], values: &Values) -> Vec<String> {
    let mut args = Vec::with_capacity(template.len());
    let mut after_flag = false;
    for arg in template {
        let flag = arg.starts_with('-');
        if let Some(value) = expand_arg(arg, values) {
            args.push(value);
            after_flag = flag && arg != "--";
        } else {
            if after_flag && !flag {
                args.pop();
            }
            after_flag = false;
        }
    }
    args
}

/// The prompt must survive a missing value, so only the line around that value goes.
fn expand_arg(arg: &str, values: &Values) -> Option<String> {
    const PROMPT: &str = "{prompt}";
    if !arg.contains(PROMPT) {
        let (text, complete) = fill(arg, values);
        return complete.then_some(text);
    }
    let lines: Vec<_> = arg
        .split('\n')
        .filter_map(|line| {
            let (text, complete) = fill(line, values);
            (complete || line.contains(PROMPT)).then_some(text)
        })
        .collect();
    Some(lines.join("\n").trim_end().to_owned())
}

/// Reads the template once, so a placeholder inside a value stays as typed.
fn fill(template: &str, values: &Values) -> (String, bool) {
    let (mut text, mut complete, mut rest) = (String::new(), true, template);
    while let Some(start) = rest.find('{') {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        if let Some((name, value)) = values.iter().find(|(name, _)| rest.starts_with(name)) {
            match value {
                Some(value) => text.push_str(value),
                None => complete = false,
            }
            rest = &rest[name.len()..];
        } else {
            text.push('{');
            rest = &rest[1..];
        }
    }
    text.push_str(rest);
    (text, complete)
}

/// PATH, then the usual install folders: an app started from Finder does not get the shell's PATH.
pub fn search_dirs() -> Vec<PathBuf> {
    let home = home();
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect())
        .unwrap_or_default();
    let mut usual = vec![home.join(".local/bin"), home.join(".bun/bin")];
    if cfg!(windows) {
        let base = |name: &str| env::var_os(name).map(PathBuf::from).unwrap_or_default();
        usual.extend([
            base("LOCALAPPDATA").join("agy/bin"),
            base("LOCALAPPDATA").join("pnpm"),
            base("LOCALAPPDATA").join("Microsoft/WinGet/Links"),
            base("APPDATA").join("npm"),
            home.join("scoop/shims"),
        ]);
    } else {
        usual.extend([
            "/opt/homebrew/bin".into(),
            "/usr/local/bin".into(),
            home.join(".npm-global/bin"),
            home.join(".volta/bin"),
            home.join("Library/pnpm"),
        ]);
        usual.extend(node_versions(&home.join(".nvm/versions/node")));
    }
    for dir in usual {
        if dir.is_dir() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// Newest first.
fn node_versions(root: &Path) -> Vec<PathBuf> {
    let mut versions: Vec<(Vec<u32>, PathBuf)> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let numbers = name.trim_start_matches('v').split('.');
            (
                numbers.filter_map(|n| n.parse().ok()).collect(),
                entry.path().join("bin"),
            )
        })
        .collect();
    versions.sort_by(|a, b| b.cmp(a));
    versions.into_iter().map(|(_, dir)| dir).collect()
}

pub fn find(program: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    if Path::new(program).components().count() > 1 {
        return candidate(Path::new(program));
    }
    dirs.iter().find_map(|dir| candidate(&dir.join(program)))
}

#[cfg(windows)]
fn candidate(path: &Path) -> Option<PathBuf> {
    const RUNNABLE: [&str; 5] = ["exe", "com", "cmd", "bat", "ps1"];
    if RUNNABLE.iter().any(|ext| has_extension(path, ext)) {
        return path.is_file().then(|| path.to_owned());
    }
    RUNNABLE.iter().find_map(|ext| {
        let mut name = path.as_os_str().to_owned();
        name.push(".");
        name.push(ext);
        let path = PathBuf::from(name);
        path.is_file().then_some(path)
    })
}

#[cfg(not(windows))]
fn candidate(path: &Path) -> Option<PathBuf> {
    path.is_file().then(|| path.to_owned())
}

#[cfg(windows)]
fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
}

fn command(args: &[String]) -> Result<Command> {
    let (name, args) = args.split_first().context("The command is empty.")?;
    let dirs = search_dirs();
    let program = find(name, &dirs).with_context(|| format!("Couldn’t find {name}."))?;
    let mut command = launcher(&program, &dirs)?;
    command.args(args);
    // A tool installed with npm looks for node on PATH.
    if let Ok(path) = env::join_paths(program.parent().map(Path::to_owned).iter().chain(&dirs)) {
        command.env("PATH", path);
    }
    Ok(command)
}

#[cfg(not(windows))]
fn launcher(program: &Path, _: &[PathBuf]) -> Result<Command> {
    Ok(Command::new(program))
}

#[cfg(windows)]
fn launcher(program: &Path, dirs: &[PathBuf]) -> Result<Command> {
    if has_extension(program, "ps1") {
        let mut command = Command::new("powershell.exe");
        command
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(program);
        return Ok(command);
    }
    if !["cmd", "bat"].iter().any(|ext| has_extension(program, ext)) {
        return Ok(Command::new(program));
    }
    if let Some(target) = shim_target(program) {
        if has_extension(&target, "exe") {
            return Ok(Command::new(target));
        }
        let beside = program.with_file_name("node.exe");
        let node = Some(beside)
            .filter(|node| node.is_file())
            .or_else(|| find("node", dirs));
        if let Some(node) = node {
            let mut command = Command::new(node);
            command.arg(target);
            return Ok(command);
        }
    }
    // cmd.exe reads arguments again as code, so a prompt could run commands. No escaping
    // covers every script, and a line break is always an error.
    anyhow::bail!(
        "{} is a batch file, which can’t take a question safely. Use the program or PowerShell script it starts.",
        program.display()
    )
}

/// What a shim from npm, pnpm or Scoop starts.
#[cfg(windows)]
fn shim_target(shim: &Path) -> Option<PathBuf> {
    let script = fs::read_to_string(shim).ok()?;
    if let Some(target) = only_program(&script) {
        return (has_extension(&target, "exe") && target.is_file()).then_some(target);
    }
    let line = script.lines().rfind(|line| line.contains("%*"))?;
    let target = line.split('"').rev().find_map(|quoted| {
        quoted
            .strip_prefix(r"%dp0%\")
            .or_else(|| quoted.strip_prefix(r"%~dp0\"))
    })?;
    let target = shim.parent()?.join(target);
    let known = ["js", "mjs", "cjs", "exe"]
        .iter()
        .any(|ext| has_extension(&target, ext));
    (target.is_file() && (known || node_script(&target))).then_some(target)
}

/// The program in `@"C:\...\tool.exe" %*` when the script does nothing else.
#[cfg(windows)]
fn only_program(script: &str) -> Option<PathBuf> {
    let mut lines = script
        .lines()
        .map(|line| line.trim().trim_start_matches('@'))
        .filter(|line| {
            let start = line.get(..4).unwrap_or(line).to_ascii_lowercase();
            !(line.is_empty() || start == "rem " || line.eq_ignore_ascii_case("echo off"))
        });
    let line = lines.next().filter(|_| lines.next().is_none())?;
    let path = line.strip_prefix('"')?.strip_suffix("%*")?.trim_end();
    let path = Path::new(path.strip_suffix('"').filter(|path| !path.contains('"'))?);
    path.is_absolute().then(|| path.to_owned())
}

/// npm packages can name their script without an extension.
#[cfg(windows)]
fn node_script(path: &Path) -> bool {
    let mut start = [0; 64];
    let read = File::open(path).and_then(|mut file| file.read(&mut start));
    let start = String::from_utf8_lossy(&start[..read.unwrap_or(0)]);
    let first = start.lines().next().unwrap_or_default();
    path.extension().is_none() && first.starts_with("#!") && first.contains("node")
}

/// Runs a command with `input` on stdin and returns what it wrote.
pub fn ask(args: &[String], input: &str) -> Result<String> {
    const TIMEOUT: Duration = Duration::from_secs(20);
    let (mut stdin, mut stdout) = (tempfile::tempfile()?, tempfile::tempfile()?);
    stdin.write_all(input.as_bytes())?;
    stdin.rewind()?;
    let mut command = command(args)?;
    command
        .current_dir(working_folder(None)?)
        .stdin(stdin)
        .stdout(stdout.try_clone()?)
        .stderr(Stdio::null());
    quietly(&mut command);
    wait(&mut command.spawn()?, TIMEOUT, &mut || Ok(()))?.context("No answer in time.")?;
    Ok(read(&mut stdout)?)
}

/// Without a window, and in its own group so that everything it starts can be stopped.
fn quietly(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
}

fn execute(
    tool: &Tool,
    mut command: Command,
    timeout: Duration,
    sink: &mut dyn FnMut(Event),
) -> Result<Reply> {
    // Files, not pipes: a process the agent leaves running would hold a pipe open.
    let (output, mut stderr) = (tempfile::NamedTempFile::new()?, tempfile::tempfile()?);
    // Opened again, because a cloned handle would move the place the tool writes at.
    let mut stdout = output.reopen()?;
    command
        .stdin(Stdio::null())
        .stdout(output.as_file().try_clone()?)
        .stderr(stderr.try_clone()?);
    quietly(&mut command);
    let mut child = command
        .spawn()
        .with_context(|| format!("Couldn’t start {}.", tool.name))?;
    let mut reader = Reader::new(tool.output, sink);
    let mut bytes = vec![0; 64 * 1024];
    let mut advance = || -> io::Result<()> {
        loop {
            match stdout.read(&mut bytes)? {
                0 => return Ok(()),
                read => reader.feed(&bytes[..read]),
            }
        }
    };
    let exit = wait(&mut child, timeout, &mut advance)?;
    advance()?;
    let mut reply = reader.finish();
    let failed = matches!(reply.status, Status::Failed(_));
    match exit {
        None => {
            let minutes = timeout.as_secs() / 60;
            reply.status = Status::Failed(format!("Stopped after {minutes} minutes."));
        }
        Some(exit) if !exit.success() && !failed => {
            let error = tail(&read(&mut stderr)?);
            reply.status = Status::Failed(if error.is_empty() {
                format!("{} stopped ({exit}).", tool.name)
            } else {
                error
            });
        }
        Some(_)
            if !matches!(tool.output, Output::Text | Output::Jsonl)
                && reply.session.is_none()
                && !failed =>
        {
            reply.status = Status::Failed(format!("{} returned no result.", tool.name));
        }
        Some(_) => {}
    }
    Ok(reply)
}

fn wait(
    child: &mut Child,
    timeout: Duration,
    advance: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(exit) = child.try_wait()? {
            return Ok(Some(exit));
        }
        advance()?;
        if Instant::now() >= deadline {
            kill_tree(child);
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn kill_tree(child: &mut Child) {
    let id = child.id();
    #[cfg(windows)]
    let mut kill = {
        use std::os::windows::process::CommandExt;
        let mut kill = Command::new("taskkill.exe");
        kill.args(["/T", "/F", "/PID", &id.to_string()])
            .creation_flags(0x0800_0000);
        kill
    };
    #[cfg(not(windows))]
    let mut kill = {
        let mut kill = Command::new("/bin/kill");
        kill.args(["-KILL", "--", &format!("-{id}")]);
        kill
    };
    let _ = kill.stdout(Stdio::null()).stderr(Stdio::null()).status();
    let _ = child.kill();
}

fn read(file: &mut File) -> io::Result<String> {
    let mut bytes = Vec::new();
    file.rewind()?;
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn tail(text: &str) -> String {
    let text = text.trim();
    let start = text.char_indices().rev().nth(599).map_or(0, |(at, _)| at);
    text[start..].to_owned()
}

fn detach(mut command: Command) -> Result<()> {
    let mut child = command.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(windows)]
fn new_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    command.creation_flags(CREATE_NEW_CONSOLE);
}

#[cfg(windows)]
fn terminal(mut command: Command, folder: &Path) -> Result<()> {
    // Windows Terminal splits its command line at semicolons.
    let escape = |arg: &OsStr| arg.to_string_lossy().replace(';', r"\;");
    let mut wt = Command::new("wt.exe");
    wt.arg("-d")
        .arg(escape(folder.as_os_str()))
        .arg(escape(command.get_program()))
        .args(command.get_args().map(escape));
    detach(wt).or_else(|_| {
        new_console(&mut command);
        detach(command)
    })
}

/// A command file opens in Terminal without the Automation permission AppleScript needs.
#[cfg(not(windows))]
fn terminal(command: Command, folder: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let file = scratch().with_file_name("open.command");
    fs::create_dir_all(file.parent().unwrap())?;
    fs::write(&file, shell_script(&command, folder))?;
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700))?;
    let mut open = Command::new("/usr/bin/open");
    open.args(["-a", "Terminal"]).arg(file);
    detach(open)
}

#[cfg(not(windows))]
fn shell_script(command: &Command, folder: &Path) -> String {
    let quote = |arg: &OsStr| format!("'{}'", arg.to_string_lossy().replace('\'', r"'\''"));
    let words: Vec<_> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(quote)
        .collect();
    format!(
        "#!/bin/sh\ncd {} && exec {}\n",
        quote(folder.as_os_str()),
        words.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(image: Option<&str>, model: Option<&str>) -> Vec<(&'static str, Option<String>)> {
        vec![
            ("{prompt}", Some("Fix {image}\n- now".into())),
            ("{image}", image.map(str::to_owned)),
            ("{image_dir}", image.map(|_| "/shots".into())),
            ("{folder}", Some("/work".into())),
            ("{session}", Some("s1".into())),
            ("{model}", model.map(str::to_owned)),
            ("{effort}", model.map(|_| "high".into())),
            ("{speed}", model.map(|_| "priority".into())),
        ]
    }

    fn check(template: &[&str], values: &Values, expected: &[&str]) {
        let template: Vec<_> = template.iter().map(|arg| (*arg).to_owned()).collect();
        assert_eq!(expand(&template, values), expected);
    }

    #[test]
    fn placeholders_are_filled_once() {
        check(
            &["x", "{prompt}\n\n@\"{image}\"", "{\"cwd\":\"{folder}\"}"],
            &values(Some("/shots/a b.png"), None),
            &[
                "x",
                "Fix {image}\n- now\n\n@\"/shots/a b.png\"",
                "{\"cwd\":\"/work\"}",
            ],
        );
    }

    #[test]
    fn missing_values_drop_their_argument_and_flag() {
        let none = values(None, None);
        check(
            &["x", "-m", "{model}", "-i", "{image}", "--", "{prompt}"],
            &none,
            &["x", "--", "Fix {image}\n- now"],
        );
        check(
            &["x", "-p", "--model={model}", "{prompt}\n\nSee {image}"],
            &none,
            &["x", "-p", "Fix {image}\n- now"],
        );
        check(
            &["x", "-v", "{image}", "{model}", "{prompt} {image}"],
            &none,
            &["x", "Fix {image}\n- now"],
        );
        check(&["x", "run", "{image}"], &none, &["x", "run"]);
        check(
            &["x", "-Prompt:{prompt}", "-Image:{image}"],
            &none,
            &["x", "-Prompt:Fix {image}\n- now"],
        );
    }

    #[test]
    fn typed_replies_keep_their_text_in_every_preset() {
        for id in crate::BUILT_IN {
            let args = expand(&preset(id).unwrap().resume.unwrap(), &values(None, None));
            assert_eq!(args.last().unwrap(), "Fix {image}\n- now", "{id}");
            assert!(args.contains(&"s1".to_owned()), "{id}");
            for flag in ["model", "effort", "tier"] {
                assert!(!args.iter().any(|arg| arg.contains(flag)), "{id}");
            }
        }
    }

    #[test]
    fn a_chosen_model_comes_with_its_reasoning_and_speed() {
        let values = values(None, Some("m"));
        let codex = preset("codex").unwrap();
        let start = "codex exec --json --skip-git-repo-check -m m --effort high";
        let args = expand(&codex.new, &values).join(" ");
        assert!(args.starts_with(&format!("{start} --service-tier priority -- ")));
        // Codex keeps the speed a session started with and refuses the flag here.
        let args = expand(&codex.resume.unwrap(), &values).join(" ");
        assert!(args.starts_with(&start.replace("exec", "exec resume")) && !args.contains("tier"));
        let claude = preset("claude").unwrap();
        for command in [claude.new, claude.resume.unwrap()] {
            let args = expand(&command, &values).join(" ");
            assert!(args.contains(" --model m --effort high -- "), "{args}");
        }
    }

    #[test]
    fn long_errors_keep_their_end() {
        assert_eq!(tail(" short\n"), "short");
        assert_eq!(tail(&format!("{}é", "x".repeat(900))).chars().count(), 600);
    }

    fn tool(output: Output) -> Tool {
        Tool {
            id: "test".into(),
            name: "Test".into(),
            new: Vec::new(),
            resume: None,
            open: None,
            output,
            models: Vec::new(),
        }
    }

    fn shell(script: &str) -> Command {
        let shell: &[&str] = if cfg!(windows) {
            &["cmd", "/c", script]
        } else {
            &["sh", "-c", script]
        };
        let args: Vec<_> = shell.iter().map(|arg| (*arg).to_owned()).collect();
        command(&args).unwrap()
    }

    #[test]
    fn exit_codes_decide_the_status() {
        let run =
            |output, script| execute(&tool(output), shell(script), TIMEOUT, &mut |_| ()).unwrap();
        let reply = run(Output::Text, "echo hi");
        assert_eq!(reply.status, Status::Completed);
        assert_eq!(reply.text.as_deref(), Some("hi"));
        let reply = run(Output::Text, "echo oops>&2&& exit 3");
        assert_eq!(reply.status, Status::Failed("oops".into()));
        let reply = run(Output::Claude, "echo hi");
        assert_eq!(
            reply.status,
            Status::Failed("Test returned no result.".into())
        );
    }

    #[test]
    fn text_arrives_while_the_tool_still_runs() {
        let script = if cfg!(windows) {
            "echo one& ping -n 3 127.0.0.1 >nul& echo two"
        } else {
            "echo one; sleep 2; echo two"
        };
        let mut arrivals = Vec::new();
        let reply = execute(&tool(Output::Text), shell(script), TIMEOUT, &mut |event| {
            arrivals.push((event, Instant::now()));
        })
        .unwrap();
        assert!(matches!(&arrivals[0].0, Event::Delta(text) if text.trim() == "one"));
        let gap = arrivals.last().unwrap().1 - arrivals[0].1;
        assert!(gap > Duration::from_secs(1), "{gap:?}");
        let lines: Vec<_> = reply.text.as_deref().unwrap().split_whitespace().collect();
        assert_eq!(lines, ["one", "two"]);
    }

    #[test]
    fn a_timeout_stops_the_whole_tree() {
        let script = if cfg!(windows) {
            "ping -n 30 127.0.0.1"
        } else {
            "sleep 30; true"
        };
        let start = Instant::now();
        let reply = execute(
            &tool(Output::Text),
            shell(script),
            Duration::from_millis(300),
            &mut |_| (),
        )
        .unwrap();
        assert!(matches!(reply.status, Status::Failed(m) if m.starts_with("Stopped after")));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[cfg(windows)]
    #[test]
    fn npm_shims_start_node_directly() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join(r"node_modules\tool\cli.js");
        fs::create_dir_all(script.parent().unwrap()).unwrap();
        fs::write(&script, "").unwrap();
        fs::write(dir.path().join("node.exe"), "").unwrap();
        let shim = dir.path().join("tool.cmd");
        fs::write(
            &shim,
            "@ECHO off\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\tool\\cli.js\" %*\r\n",
        )
        .unwrap();
        let dirs = [dir.path().to_owned()];
        assert_eq!(find("tool", &dirs).as_deref(), Some(shim.as_path()));
        let command = launcher(&shim, &dirs).unwrap();
        assert_eq!(command.get_program(), dir.path().join("node.exe"));
        assert_eq!(command.get_args().collect::<Vec<_>>(), [script.as_os_str()]);

        let script = script.with_extension("");
        fs::write(&script, "#!/usr/bin/env node\n").unwrap();
        fs::write(&shim, r#""%dp0%\node_modules\tool\cli" %*"#).unwrap();
        let command = launcher(&shim, &dirs).unwrap();
        assert_eq!(command.get_args().collect::<Vec<_>>(), [script.as_os_str()]);
    }

    #[cfg(windows)]
    #[test]
    fn a_batch_file_runs_only_as_a_plain_shim() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("my tool.exe");
        fs::write(&program, "").unwrap();
        let path = program.display();
        let missing = dir.path().join("gone.exe");
        for name in ["tool.cmd", "tool.bat"] {
            let shim = dir.path().join(name);
            for plain in [
                format!("@rem {path}\r\n@\"{path}\"  %*\r\n"),
                format!("@echo off\r\nREM made by hand\r\n\"{path}\" %*"),
            ] {
                fs::write(&shim, plain).unwrap();
                let command = launcher(&shim, &[]).unwrap();
                assert_eq!(command.get_program(), program);
                assert_eq!(command.get_args().count(), 0);
            }
            for script in [
                format!("@\"{path}\" --yolo %*"),
                format!("@set KEY=1\r\n@\"{path}\" %*"),
                format!("@\"{}\" %*", missing.display()),
                format!("@\"{}\" %*", shim.display()),
                "@echo off\r\nset \"ARGS=%*\"\r\necho %ARGS%".into(),
            ] {
                fs::write(&shim, &script).unwrap();
                let error = launcher(&shim, &[]).unwrap_err().to_string();
                assert!(error.contains("batch file"), "{script}: {error}");
            }
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn terminal_scripts_quote_every_word() {
        let mut command = Command::new("/bin/a b");
        command.arg("it's; rm");
        assert_eq!(
            shell_script(&command, Path::new("/x y")),
            "#!/bin/sh\ncd '/x y' && exec '/bin/a b' 'it'\\''s; rm'\n"
        );
    }
}
