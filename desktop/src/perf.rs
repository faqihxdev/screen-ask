//! Release-only fixture instrumentation. Never enabled in distributed builds.
use crate::{answer, markdown};
use capture_core::{Frame, Selection};
use std::{collections::BTreeMap, sync::Mutex, time::Instant};
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Default)]
struct Run {
    marks: BTreeMap<String, Instant>,
    values: BTreeMap<String, f64>,
}

pub fn enabled() -> bool {
    crate::smoke_test() && std::env::args_os().nth(3).is_some_and(|s| s == "--perf")
}

pub fn mark(app: &AppHandle, key: &str) {
    if let Some(run) = app.try_state::<Mutex<Run>>() {
        run.lock().unwrap().marks.insert(key.into(), Instant::now());
    }
}
pub fn stop(app: &AppHandle, key: &str) {
    let run = app.state::<Mutex<Run>>();
    let mut run = run.lock().unwrap();
    let ms = run.marks.remove(key).unwrap().elapsed().as_secs_f64() * 1000.;
    run.values.insert(key.into(), ms);
}

fn sample() -> Frame {
    let mut rgba = Vec::with_capacity(2560 * 1440 * 4);
    for y in 0..1440u32 {
        for x in 0..2560u32 {
            let pixel = if x > 1870 {
                [(x / 4) as u8, (y / 4) as u8, ((x + y) / 9) as u8, 255]
            } else if y % 64 < 2 || x % 386 < 2 {
                [119, 122, 130, 255]
            } else if y % 32 < 14 && x % 11 < 6 && x % 386 < 304 {
                [22, 26, 35, 255]
            } else {
                [248, 249, 250, 255]
            };
            rgba.extend_from_slice(&pixel);
        }
    }
    Frame {
        width: 2560,
        height: 1440,
        rgba,
    }
}

pub fn prepare(app: &AppHandle, start: Instant) {
    if !enabled() {
        return;
    }
    let mut run = Run::default();
    run.values
        .insert("setup".into(), start.elapsed().as_secs_f64() * 1000.);
    let display = app.state::<tauri::Monitor>();
    for (key, value) in [
        ("width", display.size().width as f64),
        ("height", display.size().height as f64),
        ("scale", display.scale_factor()),
    ] {
        run.values.insert(key.into(), value);
    }
    app.manage(Mutex::new(run));
}

#[tauri::command]
pub async fn measured(
    app: AppHandle,
    window: WebviewWindow,
    metrics: BTreeMap<String, f64>,
) -> Result<(), String> {
    if !enabled() || window.label() != "capture" {
        return Err("Invalid benchmark".into());
    }
    if !metrics.contains_key("search") {
        app.state::<Mutex<Run>>()
            .lock()
            .unwrap()
            .values
            .extend(metrics);
        mark(&app, "answerWindow");
        save(&app);
        app.exit(10);
        return Ok(());
    }
    app.state::<Mutex<Run>>()
        .lock()
        .unwrap()
        .values
        .extend(metrics);
    crate::worker(&app, |app| {
        let frame = sample();
        let mut results = BTreeMap::<String, f64>::new();
        for (key, rect) in [("crop", [80, 100, 800, 450]), ("full", [0, 0, 2560, 1440])] {
            let mut png = Vec::new();
            let mut elapsed = 0.;
            for _ in 0..3 {
                let input = Frame {
                    rgba: frame.rgba.clone(),
                    ..frame
                };
                let selection = Selection {
                    rect,
                    strokes: vec![
                        (0..200)
                            .map(|i| [i as f32 * 2., 180. + (i as f32 * 0.08).sin() * 110.])
                            .collect(),
                    ],
                    redactions: vec![[50, 70, 250, 130]],
                    scale: 1.5,
                };
                let start = Instant::now();
                png = input.encode(selection).unwrap();
                elapsed += start.elapsed().as_secs_f64() * 1000.;
            }
            results.insert(key.into(), elapsed / 3.);
            results.insert(format!("{key}Bytes"), png.len() as f64);
            if key == "crop" {
                let mut times = (0..5)
                    .map(|_| t3_client::measure_delivery(&png))
                    .collect::<Vec<_>>();
                times.sort_by(f64::total_cmp);
                results.insert("delivery".into(), times[2]);
            }
        }
        let body="## Arrival\n\n**90 minutes** until dinner. [Map](https://example.com)\n\n|Event|Time|\n|---|---|\n|Land|17:30|\n\n```txt\n19:00\n```\n\n".repeat(20);
        let start = Instant::now();
        for _ in 0..50 {
            std::hint::black_box(markdown::render(&body));
        }
        results.insert("markdown".into(), start.elapsed().as_secs_f64() * 20.);
        app.state::<Mutex<Run>>()
            .lock()
            .unwrap()
            .values
            .extend(results);
        mark(&app, "answerWindow");
        if answer::check(&app).is_err() {
            app.exit(11)
        }
    });
    Ok(())
}

pub fn save(app: &AppHandle) {
    stop(app, "answerWindow");
    let path = std::env::current_exe().unwrap().with_extension("perf.json");
    let run = app.state::<Mutex<Run>>();
    std::fs::write(
        path,
        serde_json::to_vec(&run.lock().unwrap().values).unwrap(),
    )
    .unwrap();
}
