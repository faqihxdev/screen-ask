use agent_tools::{Reply, Request, Settings, Status};
use anyhow::{Context, Result};
use capture_core::{Frame, Selection};

/// Sends a generated square to a tool, prints the reply and returns the exit code.
pub fn run(id: &str) -> i32 {
    #[cfg(windows)]
    attach_console();
    match ask(id) {
        Ok(reply) => {
            println!("Status: {:?}", reply.status);
            println!("Session: {}", reply.session.as_deref().unwrap_or("none"));
            println!("Reply: {}", reply.text.as_deref().unwrap_or("none"));
            (reply.status != Status::Completed || reply.text.is_none()).into()
        }
        Err(err) => {
            eprintln!("{err:#}");
            1
        }
    }
}

fn ask(id: &str) -> Result<Reply> {
    let tool = Settings::load()?
        .tool(id)
        .with_context(|| format!("No command tool named \"{id}\" in settings.json."))?;
    const SIDE: u32 = 64;
    let png = Frame {
        width: SIDE,
        height: SIDE,
        rgba: [0, 160, 60, 255].repeat((SIDE * SIDE) as usize),
    }
    .encode(Selection {
        rect: [0, 0, SIDE, SIDE],
        strokes: Vec::new(),
        arrows: Vec::new(),
        redactions: Vec::new(),
        scale: 1.,
    })?;
    let folder = std::env::temp_dir().join(format!("screenask-check-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&folder)?;
    let image = folder.join("capture.png");
    let reply = std::fs::write(&image, png)
        .map_err(Into::into)
        .and_then(|()| {
            let request = Request {
                tool: &tool,
                folder: None,
                session: None,
                prompt: "What colour is this square? Answer in one word.",
                image: Some(&image),
                model: None,
                effort: None,
                speed: None,
            };
            agent_tools::run(&request, &mut |_| ())
        });
    let _ = std::fs::remove_dir_all(folder);
    reply
}

/// A windowed app starts without the console it was run from. A redirected stdout stays as it is.
#[cfg(windows)]
fn attach_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}
