//! Minimal MCP server over stdio: one JSON-RPC message per line.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

use crate::{input, screen, win};

const PROTOCOL_VERSION: &str = "2024-11-05";

#[cfg(not(target_os = "macos"))]
const KEYS_HELP: &str =
    "Press a key or combination, e.g. \"enter\", \"ctrl+s\", \"alt+f4\", \"win\", \"ctrl+shift+esc\".";
#[cfg(target_os = "macos")]
const KEYS_HELP: &str =
    "Press a key or combination, e.g. \"enter\", \"cmd+s\", \"cmd+w\", \"cmd+space\", \"cmd+shift+z\", \"option+left\".";

#[cfg(not(target_os = "macos"))]
const LAUNCH_HELP: &str =
    "Open an app by name (\"notepad\", \"chrome\", \"calc\"), a file path or a URL. The app gets no arguments.";
#[cfg(target_os = "macos")]
const LAUNCH_HELP: &str = "Open an app by its English name (\"Calculator\", \"Safari\", \"Google Chrome\"), a file path or a URL. The app gets no arguments.";

pub fn serve() -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("kissdive mcp: bad json: {e}");
                continue;
            }
        };
        // Notifications carry no id and get no reply.
        let Some(id) = msg.get("id").cloned() else {
            continue;
        };
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let reply = match handle(method, &params) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
            }
        };
        writeln!(stdout, "{reply}")?;
        stdout.flush()?;
    }
    Ok(())
}

fn handle(method: &str, params: &Value) -> Result<Value, (i64, String)> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL_VERSION),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "kissdive", "version": env!("CARGO_PKG_VERSION")},
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            Ok(match call_tool(name, &args) {
                Ok(content) => json!({"content": content}),
                Err(e) => json!({
                    "content": [{"type": "text", "text": format!("error: {e:#}")}],
                    "isError": true,
                }),
            })
        }
        other => Err((-32601, format!("method not found: {other}"))),
    }
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required},
    })
}

fn tools() -> Value {
    let int = json!({"type": "integer"});
    let string = json!({"type": "string"});
    let boolean = json!({"type": "boolean"});
    json!([
        tool(
            "ui_tree",
            "List the named, visible controls of the foreground window with their centre points. Fast and exact: try this before screenshot.",
            json!({}),
            &[],
        ),
        tool(
            "screenshot",
            "Capture one screen as a picture. All x,y in the other tools are in this picture's coordinates. With several screens it captures the one with the window in front; pass screen (1 is the main one) to look at another, and x,y are then on that screen.",
            json!({"screen": {"type": "integer", "description": "which screen, from 1; leave out for the one with the window in front"}}),
            &[],
        ),
        tool(
            "click",
            "Click at a point given in picture coordinates.",
            json!({
                "x": int, "y": int,
                "button": {"type": "string", "enum": ["left", "right", "middle"]},
                "double": boolean,
            }),
            &["x", "y"],
        ),
        tool(
            "scroll",
            "Turn the mouse wheel at a point. Positive amount scrolls down, negative up, in wheel notches.",
            json!({"x": int, "y": int, "amount": int, "horizontal": boolean}),
            &["x", "y", "amount"],
        ),
        tool(
            "type_text",
            "Type text into whatever has keyboard focus. Any language.",
            json!({"text": string}),
            &["text"],
        ),
        tool(
            "press_key",
            KEYS_HELP,
            json!({"keys": string}),
            &["keys"],
        ),
        tool(
            "draw",
            "Draw on top of the screen to show the user something: point out where a thing is, mark what to click, label parts. \
             Coordinates are picture coordinates. Each call replaces the previous drawing; an empty list wipes it. \
             Shapes: {type:\"box\",x,y,w,h}, {type:\"circle\",x,y,r}, {type:\"arrow\",x,y,x2,y2} (tip at x2,y2), {type:\"text\",x,y,label}. \
             Each may have label (short, shown next to it) and color (red, yellow, green, blue, orange, white). \
             The drawing shows in later screenshots, so draw after you have finished looking.",
            json!({
                "shapes": {"type": "array", "items": {"type": "object"}},
                "seconds": {"type": "number", "description": "How long it stays. Default 20."},
            }),
            &["shapes"],
        ),
        tool(
            "sequence",
            "Do several input actions in order, in one call. Use this whenever a command needs more than one click, key or text: \
             separate tool calls sent together can run out of order. Each step is {tool, ...that tool's arguments}; \
             tool is one of click, scroll, type_text, press_key, focus_window, launch_app, or wait ({tool:\"wait\",ms}). \
             Stops at the first step that fails. With show_ui_tree the foreground window's controls are listed afterwards, so you can check the result without another call.",
            json!({
                "steps": {"type": "array", "items": {"type": "object"}},
                "show_ui_tree": boolean,
            }),
            &["steps"],
        ),
        tool("list_windows", "List the titles of open top-level windows.", json!({}), &[]),
        tool(
            "focus_window",
            "Bring the window whose title contains the given text to the front.",
            json!({"title": string}),
            &["title"],
        ),
        tool(
            "launch_app",
            LAUNCH_HELP,
            json!({"target": string}),
            &["target"],
        ),
    ])
}

fn text(s: impl Into<String>) -> Value {
    json!([{"type": "text", "text": s.into()}])
}

fn int(args: &Value, key: &str) -> Result<i32> {
    args.get(key)
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .ok_or_else(|| anyhow!("missing integer \"{key}\""))
}

fn string<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("missing string \"{key}\""))
}

fn flag(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn call_tool(name: &str, args: &Value) -> Result<Value> {
    match name {
        "screenshot" => {
            let number = args.get("screen").and_then(Value::as_u64).map(|n| n as usize);
            let shot = screen::capture(number)?;
            let mut said = format!("picture {}x{}", shot.scale.image_w, shot.scale.image_h);
            if shot.count > 1 {
                said.push_str(&format!(
                    " of screen {} of {}. x,y in the other tools are on this screen until the next screenshot or ui_tree.",
                    shot.number, shot.count
                ));
            }
            Ok(json!([
                {"type": "text", "text": said},
                {"type": "image", "data": shot.jpeg_base64, "mimeType": "image/jpeg"},
            ]))
        }
        "ui_tree" => {
            let tree = win::ui_tree()?;
            Ok(text(if tree.is_empty() {
                "no named controls found; use screenshot".to_string()
            } else {
                tree
            }))
        }
        "click" => {
            let (x, y) = screen::current_scale().to_screen(int(args, "x")?, int(args, "y")?);
            let button = args.get("button").and_then(Value::as_str).unwrap_or("left");
            input::click(x, y, button, flag(args, "double"))?;
            Ok(text("clicked"))
        }
        "scroll" => {
            let (x, y) = screen::current_scale().to_screen(int(args, "x")?, int(args, "y")?);
            input::scroll(x, y, int(args, "amount")?, flag(args, "horizontal"))?;
            Ok(text("scrolled"))
        }
        "type_text" => {
            input::type_text(string(args, "text")?)?;
            Ok(text("typed"))
        }
        "press_key" => {
            input::press_key(string(args, "keys")?)?;
            Ok(text("pressed"))
        }
        "draw" => {
            let shapes = args.get("shapes").ok_or_else(|| anyhow!("missing \"shapes\""))?;
            let count = crate::overlay::publish(shapes, args.get("seconds").and_then(Value::as_f64))?;
            Ok(text(if count == 0 { "drawing wiped".to_string() } else { format!("drew {count} shapes") }))
        }
        "sequence" => {
            let steps = args.get("steps").and_then(Value::as_array).ok_or_else(|| anyhow!("missing list \"steps\""))?;
            if steps.len() > 40 {
                anyhow::bail!("too many steps ({}); at most 40", steps.len());
            }
            let mut report = Vec::new();
            for (i, step) in steps.iter().enumerate() {
                let tool = step.get("tool").and_then(Value::as_str).unwrap_or("");
                let outcome = match tool {
                    "wait" => {
                        let ms = step.get("ms").and_then(Value::as_u64).unwrap_or(300).min(5000);
                        std::thread::sleep(std::time::Duration::from_millis(ms));
                        Ok("waited".to_string())
                    }
                    "click" | "scroll" | "type_text" | "press_key" | "focus_window" | "launch_app" => {
                        call_tool(tool, step).map(|content| {
                            content[0].get("text").and_then(Value::as_str).unwrap_or("ok").to_string()
                        })
                    }
                    other => Err(anyhow!("\"{other}\" cannot be used in a sequence")),
                };
                match outcome {
                    Ok(done) => report.push(format!("{}. {tool}: {done}", i + 1)),
                    Err(e) => {
                        report.push(format!("{}. {tool}: FAILED: {e:#}. Stopped here; the remaining steps were not done.", i + 1));
                        break;
                    }
                }
                // Let the app take each action before the next one lands.
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            if flag(args, "show_ui_tree") {
                std::thread::sleep(std::time::Duration::from_millis(250));
                report.push(format!("--- foreground window now ---\n{}", win::ui_tree().unwrap_or_else(|e| format!("(could not read: {e:#})"))));
            }
            Ok(text(report.join("\n")))
        }
        "list_windows" => Ok(text(win::list_windows()?)),
        "focus_window" => {
            let name = win::focus_window(string(args, "title")?)?;
            Ok(text(format!("focused \"{name}\"")))
        }
        "launch_app" => {
            Ok(text(win::launch_app(string(args, "target")?)?))
        }
        other => anyhow::bail!("unknown tool: {other}"),
    }
}
