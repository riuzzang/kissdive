//! Drawing on top of the screen: boxes, circles, arrows and labels that point things out, and a
//! panel with the answer to what the user asked. Clicks pass straight through it.
//!
//! Claude's tools run in another process (the MCP server), so a drawing travels as a small file
//! that the bar's process watches.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use crate::coords::Scale;

const DEFAULT_SECONDS: f64 = 20.0;
const MAX_SECONDS: f64 = 120.0;
const MAX_SHAPES: usize = 40;

/// `color` is red in the lowest byte, then green, then blue.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Box { x: i32, y: i32, w: i32, h: i32, label: String, color: u32 },
    Circle { x: i32, y: i32, r: i32, label: String, color: u32 },
    /// From (x, y) to the tip at (x2, y2).
    Arrow { x: i32, y: i32, x2: i32, y2: i32, label: String, color: u32 },
    Text { x: i32, y: i32, label: String, color: u32 },
}

fn color(name: &str) -> u32 {
    let (r, g, b) = match name {
        "yellow" => (255, 210, 0),
        "green" => (40, 200, 90),
        "blue" => (60, 140, 255),
        "orange" => (255, 140, 0),
        "white" => (250, 250, 250),
        _ => (255, 50, 50),
    };
    r | g << 8 | b << 16
}

/// Read shapes as Claude sends them, in picture coordinates.
pub fn parse_shapes(value: &Value) -> Result<Vec<Shape>> {
    let list = value.as_array().context("\"shapes\" must be a list")?;
    if list.len() > MAX_SHAPES {
        bail!("too many shapes ({}); at most {MAX_SHAPES}", list.len());
    }
    list.iter()
        .enumerate()
        .map(|(i, s)| {
            let int = |key: &str| {
                s.get(key)
                    .and_then(Value::as_f64)
                    .map(|v| v.round() as i32)
                    .ok_or_else(|| anyhow!("shape {i}: missing number \"{key}\""))
            };
            let label = s
                .get("label")
                .or_else(|| s.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let color = color(s.get("color").and_then(Value::as_str).unwrap_or("red"));
            let kind = s.get("type").and_then(Value::as_str).unwrap_or("");
            Ok(match kind {
                "box" => Shape::Box { x: int("x")?, y: int("y")?, w: int("w")?, h: int("h")?, label, color },
                "circle" => Shape::Circle { x: int("x")?, y: int("y")?, r: int("r")?, label, color },
                "arrow" => Shape::Arrow { x: int("x")?, y: int("y")?, x2: int("x2")?, y2: int("y2")?, label, color },
                "text" => {
                    if label.is_empty() {
                        bail!("shape {i}: text needs a \"label\"");
                    }
                    Shape::Text { x: int("x")?, y: int("y")?, label, color }
                }
                other => bail!("shape {i}: unknown type \"{other}\" (box, circle, arrow, text)"),
            })
        })
        .collect()
}

fn to_screen(shape: Shape, s: &Scale) -> Shape {
    let size = |v: i32| (v as f64 * s.screen_w as f64 / s.image_w as f64).round() as i32;
    match shape {
        Shape::Box { x, y, w, h, label, color } => {
            let (x, y) = s.to_screen(x, y);
            Shape::Box { x, y, w: size(w), h: size(h), label, color }
        }
        Shape::Circle { x, y, r, label, color } => {
            let (x, y) = s.to_screen(x, y);
            Shape::Circle { x, y, r: size(r), label, color }
        }
        Shape::Arrow { x, y, x2, y2, label, color } => {
            let (x, y) = s.to_screen(x, y);
            let (x2, y2) = s.to_screen(x2, y2);
            Shape::Arrow { x, y, x2, y2, label, color }
        }
        Shape::Text { x, y, label, color } => {
            let (x, y) = s.to_screen(x, y);
            Shape::Text { x, y, label, color }
        }
    }
}

fn file_path() -> PathBuf {
    std::env::temp_dir().join("kissdive").join("draw.json")
}

fn answer_path() -> PathBuf {
    std::env::temp_dir().join("kissdive").join("answer.txt")
}

/// Hand an answer to the bar's process from another process (the typed-command mode).
pub fn publish_answer(text: &str) -> Result<()> {
    let path = answer_path();
    std::fs::create_dir_all(path.parent().unwrap()).context("creating work folder")?;
    std::fs::write(path, text).context("handing over the answer")
}

/// Called in the MCP server: check the drawing and hand it to the bar's process.
pub fn publish(shapes: &Value, seconds: Option<f64>) -> Result<usize> {
    let count = parse_shapes(shapes)?.len();
    let path = file_path();
    std::fs::create_dir_all(path.parent().unwrap()).context("creating work folder")?;
    let seconds = seconds.unwrap_or(DEFAULT_SECONDS).clamp(1.0, MAX_SECONDS);
    // The bar's process does not know which screen the picture was of: tell it.
    let s = crate::screen::current_scale();
    let area = json!([s.left, s.top, s.screen_w, s.screen_h]);
    std::fs::write(&path, json!({"shapes": shapes, "seconds": seconds, "area": area}).to_string())
        .context("handing over the drawing")?;
    Ok(count)
}

#[derive(Default)]
struct Scene {
    shapes: Vec<Shape>,
    shapes_until: Option<Instant>,
    answer: String,
    answer_until: Option<Instant>,
}

static SCENE: Mutex<Scene> = Mutex::new(Scene {
    shapes: Vec::new(),
    shapes_until: None,
    answer: String::new(),
    answer_until: None,
});
static LAST_FILE: Mutex<Option<SystemTime>> = Mutex::new(None);
static TICKS: AtomicU32 = AtomicU32::new(0);

fn refresh() {
    crate::platform::overlay::refresh();
}

/// What there is to draw right now: the shapes in screen coordinates, and the answer text.
pub fn snapshot() -> (Vec<Shape>, String) {
    let scene = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    (scene.shapes.clone(), scene.answer.clone())
}

/// A drawing or answer left over from an earlier run is stale. Called once when the bar starts.
pub fn forget_leftovers() {
    let _ = std::fs::remove_file(file_path());
    let _ = std::fs::remove_file(answer_path());
}

/// Wipe everything drawn. Safe from any thread.
pub fn clear() {
    *SCENE.lock().unwrap() = Scene::default();
    let _ = std::fs::remove_file(file_path());
    *LAST_FILE.lock().unwrap() = None;
    refresh();
}

/// Show the answer panel for a time that fits its length. Safe from any thread.
pub fn show_answer(text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let seconds = (4.0 + text.chars().count() as f64 / 9.0).clamp(6.0, 40.0);
    let mut scene = SCENE.lock().unwrap();
    scene.answer = text.to_string();
    scene.answer_until = Some(Instant::now() + Duration::from_secs_f64(seconds));
    drop(scene);
    refresh();
}

/// Called often from the bar's timer: pick up new drawings, drop expired ones.
pub fn tick() {
    if TICKS.fetch_add(1, Ordering::Relaxed) % 8 != 0 {
        return;
    }
    let mut changed = false;

    let modified = std::fs::metadata(file_path()).and_then(|m| m.modified()).ok();
    let mut last = LAST_FILE.lock().unwrap();
    if modified.is_some() && modified != *last {
        *last = modified;
        if let Some((shapes, seconds, area)) = read_file() {
            let scale = area.unwrap_or_else(crate::win::primary_scale);
            let mut scene = SCENE.lock().unwrap();
            scene.shapes = shapes.into_iter().map(|s| to_screen(s, &scale)).collect();
            scene.shapes_until = Some(Instant::now() + Duration::from_secs_f64(seconds));
            changed = true;
        }
    }
    drop(last);

    if let Ok(text) = std::fs::read_to_string(answer_path()) {
        let _ = std::fs::remove_file(answer_path());
        show_answer(&text);
    }

    let now = Instant::now();
    let mut scene = SCENE.lock().unwrap();
    if scene.shapes_until.is_some_and(|t| now >= t) {
        scene.shapes.clear();
        scene.shapes_until = None;
        changed = true;
    }
    if scene.answer_until.is_some_and(|t| now >= t) {
        scene.answer.clear();
        scene.answer_until = None;
        changed = true;
    }
    drop(scene);
    if changed {
        refresh();
    }
}

/// The screen a drawing is for, as written by `publish`: left, top, width, height.
fn parse_area(value: &Value) -> Option<Scale> {
    let n: Vec<i64> = value.as_array()?.iter().filter_map(Value::as_i64).collect();
    match n[..] {
        [left, top, w, h] if w > 0 && h > 0 => Some(Scale::for_area(left as i32, top as i32, w as u32, h as u32)),
        _ => None,
    }
}

fn read_file() -> Option<(Vec<Shape>, f64, Option<Scale>)> {
    let text = std::fs::read_to_string(file_path()).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let shapes = parse_shapes(value.get("shapes")?).ok()?;
    let seconds = value.get("seconds").and_then(Value::as_f64).unwrap_or(DEFAULT_SECONDS);
    Some((shapes, seconds.clamp(1.0, MAX_SECONDS), value.get("area").and_then(parse_area)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_shape_type() {
        let shapes = parse_shapes(&json!([
            {"type": "box", "x": 10, "y": 20, "w": 100, "h": 40, "label": "저장", "color": "green"},
            {"type": "circle", "x": 50, "y": 60, "r": 30},
            {"type": "arrow", "x": 0, "y": 0, "x2": 10.6, "y2": 20},
            {"type": "text", "x": 5, "y": 5, "text": "여기"},
        ]))
        .unwrap();
        assert_eq!(shapes.len(), 4);
        assert_eq!(shapes[0], Shape::Box { x: 10, y: 20, w: 100, h: 40, label: "저장".into(), color: color("green") });
        assert_eq!(shapes[2], Shape::Arrow { x: 0, y: 0, x2: 11, y2: 20, label: String::new(), color: color("red") });
        assert_eq!(shapes[3], Shape::Text { x: 5, y: 5, label: "여기".into(), color: color("red") });
    }

    #[test]
    fn rejects_bad_shapes() {
        assert!(parse_shapes(&json!({"type": "box"})).is_err());
        assert!(parse_shapes(&json!([{"type": "box", "x": 1, "y": 2, "w": 3}])).is_err());
        assert!(parse_shapes(&json!([{"type": "star", "x": 1, "y": 2}])).is_err());
        assert!(parse_shapes(&json!([{"type": "text", "x": 1, "y": 2}])).is_err());
    }

    #[test]
    fn a_drawing_says_which_screen_it_is_for() {
        let scale = parse_area(&json!([-1920, 0, 1920, 1080])).unwrap();
        assert_eq!((scale.left, scale.top, scale.screen_w, scale.screen_h), (-1920, 0, 1920, 1080));
        let shape = to_screen(Shape::Circle { x: 784, y: 441, r: 10, label: String::new(), color: 0 }, &scale);
        let Shape::Circle { x, y, .. } = shape else { panic!() };
        assert!((x - -960).abs() <= 2 && (y - 540).abs() <= 2, "{x},{y}");
        assert!(parse_area(&json!([0, 0, 0, 1080])).is_none());
        assert!(parse_area(&json!([0, 0, 1920])).is_none());
        assert!(parse_area(&json!("left")).is_none());
    }

    #[test]
    fn picture_coordinates_become_screen_coordinates() {
        let scale = Scale::for_screen(2560, 1440);
        let shape = to_screen(Shape::Box { x: 784, y: 441, w: 98, h: 49, label: String::new(), color: 0 }, &scale);
        let Shape::Box { x, y, w, h, .. } = shape else { panic!() };
        assert!((x - 1280).abs() <= 2 && (y - 720).abs() <= 2, "{x},{y}");
        assert_eq!((w, h), (160, 80));
    }
}
