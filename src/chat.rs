
use crate::data::Data;
use crate::{AppWindow, ChatMsg};
use serde_json::{Value, json};
use slint::{Model, VecModel};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
#[derive(Default)]
pub struct Cancel {
    flag: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Cancel {
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            let _ = child.kill();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

pub const DEFAULT_OPENROUTER_MODEL: &str = "anthropic/claude-opus-5.5";

pub enum Backend {
    Anthropic { key: String },
    OpenRouter { key: String, model: String },
}
pub fn tasks_snapshot(data: &Data) -> String {
    let roots: Vec<usize> = (0..data.tasks.len())
        .filter(|&i| data.parent_of(&data.tasks[i]).is_none() && !data.is_hidden(&data.tasks[i]))
        .collect();
    data.tree_order(&roots, false)
        .into_iter()
        .map(|(i, depth)| {
            let t = &data.tasks[i];
            let project = if t.project.is_empty() || depth > 0 { String::new() } else { format!(" #{}", t.project) };
            let mut extra = String::new();
            if let Some(d) = &t.due {
                extra += &format!(" (data {d}{})", t.time.as_ref().map(|h| format!(" {h}")).unwrap_or_default());
            }
            if let Some(d) = &t.deadline {
                extra += &format!(" (prazo final {d})");
            }
            if t.duration > 0 {
                extra += &format!(" ({} min)", t.duration);
            }
            if t.priority > 0 {
                extra += &format!(" (prioridade {})", ["", "alta", "média", "baixa"][t.priority.min(3) as usize]);
            }
            if !t.repeat.is_empty() {
                extra += &format!(" (repete {})", t.repeat);
            }
            for l in &t.labels {
                extra += &format!(" @{l}");
            }
            format!("{}- [{}] {} (id {}){}{}\n", "  ".repeat(depth), if t.done { "x" } else { " " }, t.title, t.id, project, extra)
        })
        .collect()
}
pub fn history(model: &VecModel<ChatMsg>) -> Vec<Value> {
    let mut out: Vec<(&str, String)> = Vec::new();
    for m in model.iter().filter(|m| !m.error && !m.text.is_empty()) {
        let role = if m.user { "user" } else { "assistant" };
        match out.last_mut() {
            Some((r, text)) if *r == role => {
                text.push_str("\n\n");
                text.push_str(&m.text);
            }
            _ => out.push((role, m.text.to_string())),
        }
    }
    if out.last().is_some_and(|(r, _)| *r == "user") {
        out.pop();
    }
    out.into_iter().map(|(role, content)| json!({ "role": role, "content": content })).collect()
}

pub fn append(ui: &AppWindow, delta: &str) {
    let chat = ui.get_chat();
    let n = chat.row_count();
    if let Some(mut last) = chat.row_data(n.wrapping_sub(1)) {
        last.text = format!("{}{}", last.text, delta).into();
        chat.set_row_data(n - 1, last);
    }
}
pub fn mark_cancelled(ui: &AppWindow, note: &str) {
    let chat = ui.get_chat();
    let n = chat.row_count();
    if let Some(mut last) = chat.row_data(n.wrapping_sub(1)) {
        last.text = if last.text.is_empty() { note.into() } else { format!("{}\n\n{note}", last.text).into() };
        chat.set_row_data(n - 1, last);
    }
}
pub fn fail(ui: &AppWindow, lang: &HashMap<String, String>, err: String) {
    let chat = ui.get_chat();
    let n = chat.row_count();
    let text = lang.get(&err).cloned().unwrap_or(err);
    chat.set_row_data(n - 1, ChatMsg { user: false, text: text.into(), error: true });
}
pub fn stream(backend: &Backend, system: &str, messages: Vec<Value>, on_text: &dyn Fn(String), cancel: &Cancel) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let resp = match backend {
        Backend::Anthropic { key } => agent
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .header("anthropic-beta", "server-side-fallback-2026-07-01")
            .send_json(json!({
                "model": "claude-opus-5-5",
                "max_tokens": 64000,
                "stream": true,
                "system": system,
                "messages": messages,
                "output_config": { "effort": "low" },
                "fallbacks": "default",
            })),
        Backend::OpenRouter { key, model } => {
            let mut all = vec![json!({ "role": "system", "content": system })];
            all.extend(messages);
            agent
                .post("https://openrouter.ai/api/v1/chat/completions")
                .header("Authorization", &format!("Bearer {key}"))
                .header("X-Title", "to-dolis")
                .send_json(json!({ "model": model, "stream": true, "messages": all }))
        }
    }
    .map_err(|e| e.to_string())?;

    let status = resp.status();
    let mut body = resp.into_body();
    if !status.is_success() {
        let raw = body.read_to_string().unwrap_or_default();
        let msg = serde_json::from_str::<Value>(&raw)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(String::from))
            .unwrap_or(raw);
        return Err(format!("HTTP {}: {msg}", status.as_u16()));
    }

    for line in BufReader::new(body.into_reader()).lines() {
        if cancel.is_cancelled() {
            break;
        }
        let line = line.map_err(|e| e.to_string())?;
        let Some(data) = line.strip_prefix("data: ") else { continue };
        if data == "[DONE]" {
            break;
        }
        let ev: Value = serde_json::from_str(data).map_err(|e| e.to_string())?;
        match parse_event(&ev)? {
            Some(text) => on_text(text),
            None => continue,
        }
    }
    Ok(())
}
pub fn find_claude() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|dir| ["claude.exe", "claude.cmd", "claude"].map(|name| dir.join(name)))
        .find(|p| p.is_file())
}
pub fn claude_code(
    exe: &Path,
    mcp_config: &Path,
    system_file: &Path,
    session: Option<&str>,
    prompt: &str,
    on_text: &dyn Fn(String),
    cancel: &Cancel,
) -> Result<Option<String>, String> {
    let mut cmd = Command::new(exe);
    cmd.args(["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages"])
        .args(["--tools", ""])
        .args(["--disallowedTools", "Bash", "PowerShell", "Edit", "Write", "MultiEdit", "NotebookEdit", "Read", "Glob", "Grep", "WebFetch", "WebSearch", "Task"])
        .args(["--permission-mode", "dontAsk"])
        .arg("--strict-mcp-config")
        .arg("--mcp-config")
        .arg(mcp_config)
        .args(["--allowedTools", "mcp__to-dolis"])
        .arg("--append-system-prompt-file")
        .arg(system_file)
        .env_remove("ANTHROPIC_API_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(id) = session {
        cmd.args(["--resume", id]);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("claude: {e}"))?;
    child.stdin.take().unwrap().write_all(prompt.as_bytes()).map_err(|e| e.to_string())?;
    let (stdout, mut stderr_pipe) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    *cancel.child.lock().unwrap() = Some(child);
    if cancel.is_cancelled() {
        cancel.cancel();
    }

    let mut session_id = None;
    let mut error = None;
    let mut wrote = false;
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let Ok(ev) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(id) = ev["session_id"].as_str() {
            session_id = Some(id.to_string());
        }
        match ev["type"].as_str() {
            Some("stream_event") => {
                let inner = &ev["event"];
                if inner["type"] == "message_start" && wrote {
                    on_text("\n\n".into());
                }
                if let Ok(Some(text)) = parse_event(inner) {
                    wrote = true;
                    on_text(text);
                }
            }
            Some("result") if ev["is_error"] == true => {
                error = Some(ev["result"].as_str().unwrap_or("Claude Code: erro").to_string());
            }
            _ => {}
        }
    }
    let mut stderr = String::new();
    let _ = stderr_pipe.read_to_string(&mut stderr);
    let mut child = cancel.child.lock().unwrap().take().unwrap();
    let status = child.wait().map_err(|e| e.to_string())?;
    if cancel.is_cancelled() {
        return Ok(None);
    }
    match error {
        Some(e) => Err(e),
        None if !status.success() && !wrote => Err(stderr.trim().lines().last().unwrap_or("Claude Code falhou").to_string()),
        None => Ok(session_id),
    }
}
fn parse_event(ev: &Value) -> Result<Option<String>, String> {
    if let Some(msg) = ev["error"]["message"].as_str() {
        return Err(msg.into());
    }
    match ev["type"].as_str() {
        Some("content_block_delta") if ev["delta"]["type"] == "text_delta" => {
            return Ok(ev["delta"]["text"].as_str().map(String::from));
        }
        Some("message_delta") if ev["delta"]["stop_reason"] == "refusal" => return Err("chat.refusal".into()),
        Some(_) => return Ok(None),
        None => {}
    }
    Ok(ev["choices"][0]["delta"]["content"].as_str().filter(|s| !s.is_empty()).map(String::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_both_stream_formats() {
        let anthropic = json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": "Oi" } });
        assert_eq!(parse_event(&anthropic).unwrap().as_deref(), Some("Oi"));
        let openrouter = json!({ "choices": [{ "delta": { "content": "Olá" } }] });
        assert_eq!(parse_event(&openrouter).unwrap().as_deref(), Some("Olá"));
        assert_eq!(parse_event(&json!({ "type": "ping" })).unwrap(), None);
        assert_eq!(parse_event(&json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] })).unwrap(), None);
        assert_eq!(parse_event(&json!({ "error": { "message": "sem crédito" } })).unwrap_err(), "sem crédito");
        assert_eq!(
            parse_event(&json!({ "type": "message_delta", "delta": { "stop_reason": "refusal" } })).unwrap_err(),
            "chat.refusal"
        );
    }
}
