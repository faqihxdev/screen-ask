use anyhow::{Result, ensure};
use capture_core::{Frame, Selection};
use t3_client::{Client, Destination, Submission};
use uuid::Uuid;

fn main() -> Result<()> {
    let mut client = Client::open(false)?;
    let directory = client.directory()?;
    ensure!(!directory.unavailable, "Thread list unavailable");
    println!(
        "{} projects plus Scratch, {} threads ({} in Scratch, {} with links)",
        directory.projects.len(),
        directory.threads.len(),
        directory
            .threads
            .iter()
            .filter(|t| t.project.is_none())
            .count(),
        directory
            .threads
            .iter()
            .filter(|t| t.link.is_some())
            .count()
    );
    if std::env::args().nth(1).as_deref() != Some("--live") {
        return Ok(());
    }
    // Seven-segment digits on an opaque black frame. This example never reads a screen.
    let mut rgba = vec![0; 500 * 200 * 4];
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    for (index, segments) in ["abcdefg", "abc", "abcdfg", "bcfg"].iter().enumerate() {
        for (letter, (x, y, w, h)) in "abcdefg".chars().zip([
            (10, 0, 70, 12),
            (78, 8, 12, 65),
            (78, 80, 12, 65),
            (10, 140, 70, 12),
            (0, 80, 12, 65),
            (0, 8, 12, 65),
            (10, 70, 70, 12),
        ]) {
            if !segments.contains(letter) {
                continue;
            }
            for row in y + 24..y + 24 + h {
                let start = (row * 500 + 25 + index * 120 + x) * 4;
                rgba[start..start + 4 * w].fill(255);
            }
        }
    }
    let frame = Frame {
        rgba,
        width: 500,
        height: 200,
    };
    let png = frame.encode(Selection {
        rect: [0, 0, 500, 200],
        strokes: vec![],
        arrows: vec![],
        redactions: vec![],
        scale: 1.,
    })?;
    let launch=client.launch(&Submission{destination:Destination::New(None),model:None,message:"Read the four digits in the generated test image. Reply with just those digits. Do not use tools or change anything.".into(),png:Some(png.into()),request_id:Uuid::new_v4()})?;
    println!(
        "Thread {} run {} link {:?}",
        launch.thread_id, launch.run_id, launch.link
    );
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_secs(2));
        let result = client.read(&launch)?;
        if matches!(
            result.status.as_str(),
            "preparing" | "queued" | "running" | "starting"
        ) {
            continue;
        }
        println!("{} {:?}", result.status, result.text);
        ensure!(
            result.text.as_deref().map(str::trim) == Some("8794"),
            "Unexpected response"
        );
        return Ok(());
    }
    anyhow::bail!("No reply yet.")
}
