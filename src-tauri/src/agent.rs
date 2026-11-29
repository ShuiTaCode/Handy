//! Spoken commands through the user's OmniRoute.
//!
//! Holding Space while a dictation is recorded sends the transcript to the
//! configured OpenAI-compatible model instead of pasting it. Programs the
//! model starts are opened in a visible Windows Terminal tab. The chat window
//! only shows the exchange. The address, model, and API key are local settings.

use crate::managers::audio::AudioRecordingManager;
use crate::portable;
use crate::settings::get_settings;
use log::{info, warn};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

const VK_SPACE: i32 = 0x20;
const MODEL_ROUNDS: usize = 8;

static SPACE_LATCHED: AtomicBool = AtomicBool::new(false);

fn sessions_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Watch the Space key until this recording ends. One press latches agent mode.
pub fn watch_space_while_recording(recording: Arc<AudioRecordingManager>) {
    SPACE_LATCHED.store(false, Ordering::SeqCst);
    std::thread::spawn(move || {
        while recording.is_recording() {
            if space_down() {
                SPACE_LATCHED.store(true, Ordering::SeqCst);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
}

/// Sample Space at the moment the shortcut is released, before the mic stops.
pub fn sample_space() {
    if space_down() {
        SPACE_LATCHED.store(true, Ordering::SeqCst);
    }
}

pub fn take_agent_request() -> bool {
    SPACE_LATCHED.swap(false, Ordering::SeqCst)
}

fn space_down() -> bool {
    #[cfg(windows)]
    {
        unsafe { (GetAsyncKeyState(VK_SPACE) as u16) & 0x8000 != 0 }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(v_key: i32) -> i16;
}

/// Open the chat and ask the configured model to carry out `transcript`.
pub fn submit(app: AppHandle, transcript: String) {
    let text = transcript.trim().to_string();
    if text.is_empty() {
        return;
    }
    if let Err(err) = show_chat(&app) {
        warn!("Could not open the agent window: {err}");
    }
    let _ = app.emit("agent-user", text.clone());
    std::thread::spawn(move || {
        if let Err(err) = run_turn(&app, &text) {
            warn!("Agent turn failed: {err}");
            let _ = app.emit("agent-assistant", err);
        }
    });
}

fn show_chat(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("agent") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }
    let mut builder = tauri::WebviewWindowBuilder::new(
        app,
        "agent",
        tauri::WebviewUrl::App("src/agent/index.html".into()),
    )
    .title("Handy")
    .inner_size(420.0, 560.0)
    .min_inner_size(320.0, 280.0)
    .resizable(true)
    .always_on_top(true)
    .visible(true)
    .focused(true);
    if let Some(data_dir) = portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }
    builder.build().map(|_| ()).map_err(|err| err.to_string())
}

fn run_turn(app: &AppHandle, transcript: &str) -> Result<(), String> {
    let _ = app.emit("agent-status", "");
    let settings = get_settings(app);
    let key = read_api_key(app)?;
    let base = settings
        .agent_base_url
        .trim()
        .trim_end_matches('/')
        .to_string();
    let model = settings.agent_model.trim().to_string();
    if base.is_empty() {
        return Err("Set the OmniRoute address in Handy settings.".into());
    }
    if model.is_empty() {
        return Err("Set the OmniRoute model in Handy settings.".into());
    }
    let url = format!("{base}/chat/completions");

    let mut messages = vec![
        json!({
            "role": "system",
            "content": SYSTEM_PROMPT
        }),
        json!({
            "role": "user",
            "content": transcript
        }),
    ];

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|err| err.to_string())?;

    for _ in 0..MODEL_ROUNDS {
        let body = json!({
            "model": model,
            "messages": messages,
            "tools": tools_schema(),
            "tool_choice": "auto"
        });
        let response = client
            .post(&url)
            .bearer_auth(&key)
            .json(&body)
            .send()
            .map_err(|err| format!("OmniRoute is not reachable: {err}"))?;
        let status = response.status();
        let payload: Value = response
            .json()
            .map_err(|err| format!("OmniRoute did not return JSON: {err}"))?;
        if !status.is_success() {
            let message = payload
                .pointer("/error/message")
                .and_then(|v| v.as_str())
                .unwrap_or("OmniRoute rejected the request");
            return Err(format!("{status}: {message}"));
        }

        let choice = payload
            .pointer("/choices/0/message")
            .cloned()
            .ok_or_else(|| "OmniRoute returned no answer".to_string())?;
        let calls = tool_calls(&choice);
        let reply = message_text(&choice);
        if calls.is_empty() {
            let text = if reply.trim().is_empty() {
                "Done.".to_string()
            } else {
                reply
            };
            let _ = app.emit("agent-assistant", text);
            let _ = app.emit("agent-status", "");
            return Ok(());
        }

        messages.push(assistant_message(&reply, &calls));
        for call in calls {
            let _ = app.emit("agent-status", format!("Terminal: {}", call.name));
            let result = run_tool(app, &call.name, &call.arguments);
            info!("Agent tool {} finished", call.name);
            messages.push(json!({
                "role": "tool",
                "tool_call_id": call.id,
                "content": result
            }));
        }
    }
    Err("The model used too many terminal steps.".into())
}

struct ToolCall {
    id: String,
    name: String,
    arguments: Value,
}

fn tool_calls(message: &Value) -> Vec<ToolCall> {
    let Some(calls) = message.get("tool_calls").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    calls
        .iter()
        .filter_map(|call| {
            let id = call.get("id")?.as_str()?.to_string();
            let function = call.get("function")?;
            let name = function.get("name")?.as_str()?.to_string();
            let arguments = match function.get("arguments") {
                Some(Value::String(text)) => {
                    serde_json::from_str(text).unwrap_or_else(|_| json!({}))
                }
                Some(other) => other.clone(),
                None => json!({}),
            };
            Some(ToolCall {
                id,
                name,
                arguments,
            })
        })
        .collect()
}

fn message_text(message: &Value) -> String {
    match message.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(|text| text.as_str()))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

fn assistant_message(reply: &str, calls: &[ToolCall]) -> Value {
    json!({
        "role": "assistant",
        "content": reply,
        "tool_calls": calls.iter().map(|call| {
            let arguments = match &call.arguments {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            json!({
                "id": call.id,
                "type": "function",
                "function": {
                    "name": call.name,
                    "arguments": arguments
                }
            })
        }).collect::<Vec<_>>()
    })
}

fn tools_schema() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "terminal_start",
                "description": "Open a visible Windows Terminal tab and run a PowerShell command in it. The tab stays open and keeps the process. Use this for every program you start.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Short stable session name, reused later. Example: reaper" },
                        "command": { "type": "string", "description": "PowerShell command that runs inside the tab. Example: & 'C:\\Tools\\ReaperAI.exe'" },
                        "working_directory": { "type": "string" }
                    },
                    "required": ["name", "command"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "terminal_list",
                "description": "List terminal sessions started earlier, including whether the process is still running and the command that started it.",
                "parameters": { "type": "object", "properties": {} }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "terminal_log",
                "description": "Read the latest output of a terminal session.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string" },
                        "max_lines": { "type": "integer" }
                    },
                    "required": ["name"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "terminal_stop",
                "description": "Stop the process tree of a terminal session.",
                "parameters": {
                    "type": "object",
                    "properties": { "name": { "type": "string" } },
                    "required": ["name"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "terminal_restart",
                "description": "Stop a session and start its last command again in a new visible tab.",
                "parameters": {
                    "type": "object",
                    "properties": { "name": { "type": "string" } },
                    "required": ["name"]
                }
            }
        }
    ])
}

fn run_tool(app: &AppHandle, name: &str, arguments: &Value) -> String {
    let outcome = match name {
        "terminal_start" => terminal_start(app, arguments),
        "terminal_list" => terminal_list(app),
        "terminal_log" => terminal_log(app, arguments),
        "terminal_stop" => terminal_stop(app, arguments),
        "terminal_restart" => terminal_restart(app, arguments),
        other => Err(format!("unknown tool {other}")),
    };
    match outcome {
        Ok(text) => text,
        Err(err) => format!("error: {err}"),
    }
}

fn arg_string(arguments: &Value, key: &str) -> Result<String, String> {
    arguments
        .get(key)
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("{key} is missing"))
}

fn session_name(raw: &str) -> String {
    let mut name: String = raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    while name.contains("--") {
        name = name.replace("--", "-");
    }
    let name = name.trim_matches('-').to_string();
    if name.is_empty() {
        "session".to_string()
    } else {
        name.chars().take(40).collect()
    }
}

fn sessions_root(app: &AppHandle) -> Result<PathBuf, String> {
    let root = portable::app_data_dir(app)
        .map_err(|err| err.to_string())?
        .join("agent-sessions");
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    Ok(root)
}

fn terminal_start(app: &AppHandle, arguments: &Value) -> Result<String, String> {
    let name = session_name(&arg_string(arguments, "name")?);
    let command = arg_string(arguments, "command")?;
    let workdir = arguments
        .get("working_directory")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string);
    let _guard = sessions_lock()
        .lock()
        .map_err(|_| "session lock".to_string())?;
    let root = sessions_root(app)?;
    let dir = root.join(&name);
    if dir.join("pid.txt").exists() && pid_alive(&read_pid(&dir)) {
        return Ok(format!(
            "session {name} is already running. use terminal_restart or terminal_stop"
        ));
    }
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    write_text(&dir.join("command.txt"), &command)?;
    if let Some(dir_name) = &workdir {
        write_text(&dir.join("workdir.txt"), dir_name)?;
    } else {
        let _ = fs::remove_file(dir.join("workdir.txt"));
    }
    write_text(&dir.join("title.txt"), &format!("Handy {name}"))?;
    let _ = fs::remove_file(dir.join("pid.txt"));
    let record = json!({
        "name": name,
        "command": command.clone(),
        "working_directory": workdir,
        "started_at": unix_now()
    });
    write_text(
        &dir.join("session.json"),
        &serde_json::to_string_pretty(&record).map_err(|err| err.to_string())?,
    )?;
    let runner = ensure_runner(&root)?;
    open_tab(&runner, &dir, &name)?;
    Ok(format!(
        "opened Windows Terminal session {name}. command: {command}"
    ))
}

fn terminal_list(app: &AppHandle) -> Result<String, String> {
    let _guard = sessions_lock()
        .lock()
        .map_err(|_| "session lock".to_string())?;
    let root = sessions_root(app)?;
    let mut lines = Vec::new();
    let mut entries = fs::read_dir(&root).map_err(|err| err.to_string())?;
    while let Some(entry) = entries.next().transpose().map_err(|err| err.to_string())? {
        let path = entry.path();
        let record_path = path.join("session.json");
        if !record_path.is_file() {
            continue;
        }
        let record: Value =
            serde_json::from_str(&fs::read_to_string(&record_path).map_err(|err| err.to_string())?)
                .unwrap_or_else(|_| json!({}));
        let pid = read_pid(&path);
        let alive = pid_alive(&pid);
        lines.push(format!(
            "{} alive={alive} pid={} command={}",
            record.get("name").and_then(|v| v.as_str()).unwrap_or("?"),
            pid.map(|value| value.to_string())
                .unwrap_or_else(|| "-".into()),
            record.get("command").and_then(|v| v.as_str()).unwrap_or("")
        ));
    }
    if lines.is_empty() {
        Ok("no terminal sessions".into())
    } else {
        Ok(lines.join("\n"))
    }
}

fn terminal_log(app: &AppHandle, arguments: &Value) -> Result<String, String> {
    let name = session_name(&arg_string(arguments, "name")?);
    let max_lines = arguments
        .get("max_lines")
        .and_then(|value| value.as_u64())
        .unwrap_or(40)
        .clamp(1, 200) as usize;
    let path = sessions_root(app)?.join(&name).join("output.log");
    let text = fs::read_to_string(&path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    let tail = lines[start..].join("\n");
    if tail.trim().is_empty() {
        Ok(format!("session {name} has no output yet"))
    } else {
        Ok(tail)
    }
}

fn terminal_stop(app: &AppHandle, arguments: &Value) -> Result<String, String> {
    let name = session_name(&arg_string(arguments, "name")?);
    let dir = sessions_root(app)?.join(&name);
    stop_pid(&dir)?;
    Ok(format!("stopped session {name}"))
}

fn terminal_restart(app: &AppHandle, arguments: &Value) -> Result<String, String> {
    let name = session_name(&arg_string(arguments, "name")?);
    let root = sessions_root(app)?;
    let dir = root.join(&name);
    let record: Value = serde_json::from_str(
        &fs::read_to_string(dir.join("session.json")).map_err(|_| format!("no session {name}"))?,
    )
    .map_err(|err| err.to_string())?;
    let command = record
        .get("command")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let _ = stop_pid(&dir);
    let _ = fs::remove_file(dir.join("pid.txt"));
    let runner = ensure_runner(&root)?;
    open_tab(&runner, &dir, &name)?;
    Ok(format!("restarted session {name}: {command}"))
}

fn stop_pid(dir: &Path) -> Result<(), String> {
    let Some(pid) = read_pid(dir) else {
        return Ok(());
    };
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .output();
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        return Err("terminal sessions are implemented for Windows".into());
    }
    Ok(())
}

fn read_pid(dir: &Path) -> Option<u32> {
    fs::read_to_string(dir.join("pid.txt"))
        .ok()
        .and_then(|text| text.trim().parse().ok())
}

fn pid_alive(pid: &Option<u32>) -> bool {
    let Some(pid) = *pid else {
        return false;
    };
    #[cfg(windows)]
    {
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                false
            } else {
                let _ = CloseHandle(handle);
                true
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
}

fn ensure_runner(root: &Path) -> Result<PathBuf, String> {
    let path = root.join("runner.ps1");
    if !path.exists() {
        write_text(&path, RUNNER)?;
    }
    Ok(path)
}

fn open_tab(runner: &Path, dir: &Path, name: &str) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = (runner, dir, name);
        return Err("terminal sessions are implemented for Windows".into());
    }
    #[cfg(windows)]
    {
        let title = format!("Handy {name}");
        let session = dir.to_string_lossy().to_string();
        let script = runner.to_string_lossy().to_string();
        let spawned = Command::new("wt.exe")
            .args([
                "-w",
                "handy-agent",
                "new-tab",
                "--title",
                &title,
                "powershell.exe",
                "-NoExit",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script,
                "-SessionDir",
                &session,
            ])
            .spawn();
        if spawned.is_ok() {
            return Ok(());
        }
        Command::new("cmd.exe")
            .args([
                "/c",
                "start",
                &title,
                "powershell.exe",
                "-NoExit",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script,
                "-SessionDir",
                &session,
            ])
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("could not open a terminal: {err}"))
    }
}

fn write_text(path: &Path, contents: &str) -> Result<(), String> {
    let mut file = fs::File::create(path).map_err(|err| err.to_string())?;
    // PowerShell 5.1 reads UTF-8 only when the file starts with a BOM.
    file.write_all(&[0xEF, 0xBB, 0xBF])
        .and_then(|_| file.write_all(contents.as_bytes()))
        .map_err(|err| err.to_string())
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn read_api_key(app: &AppHandle) -> Result<String, String> {
    let path = portable::app_data_dir(app)
        .map_err(|err| err.to_string())?
        .join("agent-api-key");
    let key = fs::read_to_string(&path)
        .map_err(|_| "Add an OmniRoute API key in Handy settings.".to_string())?;
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err("Add an OmniRoute API key in Handy settings.".into());
    }
    Ok(key)
}

pub fn api_key_configured(app: &AppHandle) -> bool {
    read_api_key(app).is_ok()
}

pub fn set_api_key(app: &AppHandle, key: &str) -> Result<(), String> {
    let path = portable::app_data_dir(app)
        .map_err(|err| err.to_string())?
        .join("agent-api-key");
    let key = key.trim();
    if key.is_empty() {
        if path.exists() {
            fs::remove_file(&path).map_err(|err| err.to_string())?;
        }
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    fs::write(&path, key).map_err(|err| err.to_string())
}

const SYSTEM_PROMPT: &str = "\
You control this Windows computer for the person who just spoke.
Carry out the request with the terminal tools. Reply in the user's language, briefly, after the tools finish.
Every program must be started with terminal_start so it runs in a visible Windows Terminal tab that stays open. Never start a program as a hidden child of this app.
When the person refers to something already started, call terminal_list, then terminal_log, terminal_stop, or terminal_restart on that session.
The command is PowerShell and must keep running in that tab. Prefer `& 'C:\\Path\\app.exe'` over Start-Process.
Do not delete files, change credentials, or run irreversible commands unless the person asked for that exact action.
If the program name is ambiguous, ask instead of guessing.";

const RUNNER: &str = r#"param(
  [Parameter(Mandatory = $true)][string]$SessionDir
)
$ErrorActionPreference = "Continue"
$titlePath = Join-Path $SessionDir "title.txt"
if (Test-Path -LiteralPath $titlePath) {
  $Host.UI.RawUI.WindowTitle = (Get-Content -LiteralPath $titlePath -Raw).Trim()
}
$log = Join-Path $SessionDir "output.log"
Start-Transcript -Path $log -Force | Out-Null
Set-Content -LiteralPath (Join-Path $SessionDir "pid.txt") -Value $PID
$workdir = Join-Path $SessionDir "workdir.txt"
if (Test-Path -LiteralPath $workdir) {
  Set-Location -LiteralPath ((Get-Content -LiteralPath $workdir -Raw).Trim())
}
Write-Host "Handy session ready"
$command = Get-Content -LiteralPath (Join-Path $SessionDir "command.txt") -Raw
if ($command) {
  Invoke-Expression $command
}
Write-Host "Command finished with exit $LASTEXITCODE. This tab stays open."
"#;
