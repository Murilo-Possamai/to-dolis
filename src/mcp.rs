
use crate::data::{Data, Stored};
use crate::{quick, views};
use chrono::{Local, NaiveDate};
use serde_json::{Value, json};
use tiny_http::{Header, Method, Response, Server};

const PROTOCOL_VERSION: &str = "2025-06-18";
pub type Dispatch = dyn Fn(Value) -> Option<Value> + Send;
const SHOW_REPLY: &str = "to-dolis";
pub fn serve(port: u16, dispatch: Box<Dispatch>, show: Box<dyn Fn() + Send>) -> Result<(), String> {
    let server = Server::http(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        for mut req in server.incoming_requests() {
            let (status, body) = if req.url() == "/show" && *req.method() == Method::Post && !has_foreign_origin(&req) {
                show();
                (200, SHOW_REPLY.to_string())
            } else {
                respond(&mut req, &*dispatch)
            };
            let mut resp = Response::from_string(body).with_status_code(status);
            if status == 200 {
                resp.add_header(Header::from_bytes("Content-Type", "application/json").unwrap());
            }
            if status == 405 {
                resp.add_header(Header::from_bytes("Allow", "POST").unwrap());
            }
            let _ = req.respond(resp);
        }
    });
    Ok(())
}

fn respond(req: &mut tiny_http::Request, dispatch: &Dispatch) -> (u16, String) {
    let path = req.url().split('?').next().unwrap_or_default().to_string();
    let tool = path.strip_prefix("/api").map(|t| t.trim_matches('/').to_string());
    if path != "/mcp" && !path.starts_with("/api/") && path != "/api" {
        return (404, String::new());
    }
    if has_foreign_origin(req) {
        return (403, String::new());
    }
    if tool.as_deref() == Some("") && *req.method() == Method::Get {
        return (200, pretty(tools()));
    }
    if *req.method() != Method::Post {
        return (405, String::new());
    }
    let mut body = String::new();
    if req.as_reader().read_to_string(&mut body).is_err() {
        return (400, String::new());
    }
    if let Some(tool) = tool {
        return rest(&tool, &body, dispatch);
    }
    let msg = match serde_json::from_str::<Value>(&body) {
        Ok(msg) => msg,
        Err(e) => return (400, error(Value::Null, -32700, &format!("parse error: {e}")).to_string()),
    };
    match dispatch(msg) {
        Some(resp) => (200, resp.to_string()),
        None => (202, String::new()),
    }
}

/// `POST /api/<ferramenta>` com os argumentos em JSON: as mesmas ferramentas do MCP, para scripts.
fn rest(tool: &str, body: &str, dispatch: &Dispatch) -> (u16, String) {
    let fail = |status: u16, e: &str| (status, json!({ "error": e }).to_string());
    if !tools().as_array().unwrap().iter().any(|t| t["name"] == tool) {
        return fail(404, &format!("unknown tool: {tool}"));
    }
    let args = match serde_json::from_str::<Value>(if body.trim().is_empty() { "{}" } else { body }) {
        Ok(args) if args.is_object() => args,
        _ => return fail(400, "body must be a JSON object"),
    };
    let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } });
    let resp = dispatch(msg).unwrap_or_default();
    let text = resp["result"]["content"][0]["text"].as_str().unwrap_or_default();
    if text.is_empty() || resp["result"]["isError"] == true {
        return fail(400, text);
    }
    match serde_json::from_str::<Value>(text) {
        Ok(v) if v.is_object() => (200, text.to_string()),
        _ => (200, json!({ "result": text }).to_string()),
    }
}

fn has_foreign_origin(req: &tiny_http::Request) -> bool {
    req.headers().iter().find(|h| h.field.equiv("Origin")).is_some_and(|h| !is_local_origin(h.value.as_str()))
}
pub fn show_running_instance(port: u16) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_millis(800)))
        .build()
        .into();
    agent
        .post(&format!("http://127.0.0.1:{port}/show"))
        .send_empty()
        .ok()
        .filter(|r| r.status() == 200)
        .and_then(|mut r| r.body_mut().read_to_string().ok())
        .is_some_and(|body| body == SHOW_REPLY)
}

fn is_local_origin(origin: &str) -> bool {
    let host = origin.split("://").nth(1).unwrap_or_default();
    let host = host.split(':').next().unwrap_or_default();
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
pub fn handle(msg: &Value, data: &mut Data) -> (Option<Value>, bool) {
    let Some(id) = msg.get("id").cloned() else { return (None, false) };
    let mut changed = false;
    let result = match msg["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL_VERSION),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "to-dolis", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "Tasks and projects from the to-dolis desktop app (available while the app is open). Use list_tasks/list_projects to look things up; task ids are stable.",
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or_default();
            let args = &msg["params"]["arguments"];
            let before = data.clone();
            match call(data, name, args) {
                Ok((text, did_change)) => {
                    changed = did_change;
                    json!({ "content": [{ "type": "text", "text": text }] })
                }
                // Erro no meio não deixa a tarefa pela metade.
                Err(e) => {
                    *data = before;
                    json!({ "content": [{ "type": "text", "text": e }], "isError": true })
                }
            }
        }
        other => return (Some(error(id, -32601, &format!("method not found: {other}"))), false),
    };
    (Some(json!({ "jsonrpc": "2.0", "id": id, "result": result })), changed)
}

fn tools() -> Value {
    let task_fields = json!({
        "title": { "type": "string" },
        "project": { "type": "string", "description": "Project name. Created if it does not exist. Empty string = no project." },
        "due": { "type": "string", "description": "Due date as YYYY-MM-DD. Empty string clears it." },
        "priority": { "type": "integer", "minimum": 0, "maximum": 3, "description": "0 = none, 1 = high, 2 = medium, 3 = low" },
        "notes": { "type": "string" },
        "time": { "type": "string", "description": "Time of day as HH:MM (needs due). Empty string clears it." },
        "duration": { "type": "integer", "minimum": 0, "maximum": 1440, "description": "Expected duration in minutes, 0 = none" },
        "deadline": { "type": "string", "description": "Hard deadline as YYYY-MM-DD, separate from due (the day it is planned for). Empty string clears it." },
        "repeat": { "type": "string", "description": "day:N, week:N, month:N, month:N@DAY, year:N, weekday, or text such as 'every monday'. Empty string clears it." },
        "remind": { "type": "integer", "minimum": -1, "maximum": 43200, "description": "Notify this many minutes before the due time, 0 = on time, -1 = no reminder" },
        "labels": { "type": "array", "items": { "type": "string" }, "description": "Replaces the labels, without @" },
        "doing": { "type": "boolean", "description": "In progress (middle column of the board)" },
    });
    let with = |extra: Value| {
        let mut props = task_fields.clone();
        props.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        props
    };
    json!([
        {
            "name": "list_tasks",
            "description": "List tasks. Tasks of projects in the trash are never returned.",
            "inputSchema": { "type": "object", "properties": {
                "project": { "type": "string", "description": "Only tasks of this project. Empty string = tasks without project." },
                "status": { "type": "string", "enum": ["open", "done", "all"], "description": "Default: open" },
                "due": { "type": "string", "enum": ["today", "overdue", "upcoming"], "description": "today = due today or earlier" },
                "query": { "type": "string", "description": "Case-insensitive search in title and notes" },
                "label": { "type": "string", "description": "Only tasks with this label, without @" },
                "parent": { "type": "integer", "description": "Only the direct children of this task id (0 = top-level tasks)" },
            }},
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "get_task",
            "description": "Get one task with its notes and direct children (subtasks).",
            "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" } }, "required": ["id"] },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "create_task",
            "description": "Create a task. Tasks form a tree (a mind map in the app): pass parent to create it as a child of another task. Returns the new task.",
            "inputSchema": { "type": "object", "properties": with(json!({
                "parent": { "type": "integer", "description": "Parent task id; the child goes into the parent's project" },
                "subtasks": { "type": "array", "items": { "type": "string" }, "description": "Titles of child tasks to create under it" },
            })), "required": ["title"] },
        },
        {
            "name": "quick_add",
            "description": "Create a task from one line of text, in Portuguese or English, e.g. 'pay bill tomorrow 3pm for 30min #Home !high @bills every month'. #Project must already exist. Numeric dates are DD/MM.",
            "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] },
        },
        {
            "name": "completed_report",
            "description": "Completed tasks per day over the last days, plus totals for today, this week and the current streak.",
            "inputSchema": { "type": "object", "properties": { "days": { "type": "integer", "minimum": 1, "maximum": 365, "description": "Default: 14" } } },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "update_task",
            "description": "Change fields of a task. Only the fields given are changed. parent moves the task (and its children) under another task; 0 makes it top-level.",
            "inputSchema": { "type": "object", "properties": with(json!({
                "id": { "type": "integer" },
                "done": { "type": "boolean" },
                "parent": { "type": "integer" },
            })), "required": ["id"] },
        },
        {
            "name": "delete_task",
            "description": "Delete a task and all its children permanently.",
            "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" } }, "required": ["id"] },
            "annotations": { "destructiveHint": true },
        },
        {
            "name": "add_subtask",
            "description": "Add a child task (subtask) to a task.",
            "inputSchema": { "type": "object", "properties": {
                "id": { "type": "integer", "description": "Task id" },
                "title": { "type": "string" },
            }, "required": ["id", "title"] },
        },
        {
            "name": "set_subtask",
            "description": "Mark a child task done or not done, by its 0-based position among the task's children.",
            "inputSchema": { "type": "object", "properties": {
                "id": { "type": "integer", "description": "Task id" },
                "index": { "type": "integer", "minimum": 0 },
                "done": { "type": "boolean" },
            }, "required": ["id", "index", "done"] },
        },
        {
            "name": "list_projects",
            "description": "List projects with their open and total task counts. Projects in the trash are listed separately.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "create_project",
            "description": "Create an empty project.",
            "inputSchema": { "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"] },
        },
        {
            "name": "rename_project",
            "description": "Rename a project; its tasks follow.",
            "inputSchema": { "type": "object", "properties": {
                "name": { "type": "string" },
                "new_name": { "type": "string" },
            }, "required": ["name", "new_name"] },
        },
        {
            "name": "trash_project",
            "description": "Move a project (and hide its tasks) to the trash. It can be restored from the app.",
            "inputSchema": { "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"] },
        },
    ])
}

fn task_json(data: &Data, t: &Stored) -> Value {
    let children: Vec<Value> = data
        .children(t.id)
        .into_iter()
        .enumerate()
        .map(|(n, c)| json!({ "index": n, "id": data.tasks[c].id, "title": data.tasks[c].title, "done": data.tasks[c].done }))
        .collect();
    json!({
        "id": t.id,
        "title": t.title,
        "done": t.done,
        "project": t.project,
        "parent": data.parent_of(t),
        "due": t.due,
        "priority": t.priority,
        "notes": t.notes,
        "time": t.time,
        "duration": t.duration,
        "deadline": t.deadline,
        "repeat": t.repeat,
        "remind": t.remind,
        "labels": t.labels,
        "doing": t.doing,
        "children": children,
    })
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)?.as_str()
}

fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    str_arg(args, key).filter(|s| !s.trim().is_empty()).ok_or(format!("missing argument: {key}"))
}

fn task_id(args: &Value) -> Result<u64, String> {
    args.get("id").and_then(Value::as_u64).ok_or("missing argument: id".into())
}

fn find(data: &Data, id: u64) -> Result<usize, String> {
    data.task_index(id).filter(|&i| !data.is_hidden(&data.tasks[i])).ok_or(format!("no task with id {id}"))
}

fn parse_due(s: &str) -> Result<Option<String>, String> {
    if s.trim().is_empty() {
        return Ok(None);
    }
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").map(|d| Some(d.to_string())).map_err(|_| format!("invalid due date (use YYYY-MM-DD): {s}"))
}
fn apply_fields(data: &mut Data, i: usize, args: &Value) -> Result<(), String> {
    if let Some(title) = str_arg(args, "title").filter(|s| !s.trim().is_empty()) {
        data.tasks[i].title = title.trim().into();
    }
    if let Some(project) = str_arg(args, "project") {
        let project = project.trim();
        if !project.is_empty() {
            data.add_project(project);
        }
        if data.tasks[i].project != project {
            data.move_to_project(i, project);
        }
    }
    if let Some(due) = str_arg(args, "due") {
        data.tasks[i].due = parse_due(due)?;
    }
    if let Some(p) = args.get("priority") {
        data.tasks[i].priority = p.as_u64().filter(|&p| p <= 3).ok_or("priority must be 0..3")? as u8;
    }
    if let Some(notes) = str_arg(args, "notes") {
        data.tasks[i].notes = notes.into();
    }
    if let Some(time) = str_arg(args, "time") {
        data.tasks[i].time = match time.trim() {
            "" => None,
            s => Some(quick::parse_time(s).ok_or(format!("invalid time (use HH:MM): {s}"))?.format("%H:%M").to_string()),
        };
    }
    if let Some(d) = args.get("duration") {
        data.tasks[i].duration = d.as_u64().filter(|&d| d <= 1440).ok_or("duration must be 0..1440 minutes")? as u32;
    }
    if let Some(d) = str_arg(args, "deadline") {
        data.tasks[i].deadline = parse_due(d)?;
    }
    if let Some(r) = str_arg(args, "repeat").map(str::trim) {
        let today = Local::now().date_naive();
        let (rule, first) = match r {
            "" => (String::new(), None),
            r if quick::valid_repeat(r) => (r.to_string(), Some(today)),
            r => quick::parse_repeat(r, today).ok_or(format!("invalid repeat: {r}"))?,
        };
        data.tasks[i].repeat = rule;
        // Sem data não há o que repetir.
        if data.tasks[i].due.is_none() && !r.is_empty() {
            data.tasks[i].due = Some(first.unwrap_or(today).to_string());
        }
    }
    if let Some(r) = args.get("remind").and_then(Value::as_i64) {
        data.tasks[i].remind = u32::try_from(r).ok().filter(|&r| r <= 43200);
    }
    if let Some(labels) = args.get("labels").and_then(Value::as_array) {
        data.tasks[i].labels = labels.iter().filter_map(Value::as_str).map(|l| l.trim().trim_start_matches('@').replace(' ', "-")).filter(|l| !l.is_empty()).collect();
    }
    if let Some(doing) = args.get("doing").and_then(Value::as_bool) {
        data.tasks[i].doing = doing;
    }
    if data.tasks[i].time.is_some() && data.tasks[i].due.is_none() {
        return Err("time needs a due date".into());
    }
    if let Some(done) = args.get("done").and_then(Value::as_bool) {
        let id = data.tasks[i].id;
        data.set_done(id, done);
    }
    if let Some(p) = args.get("parent").and_then(Value::as_u64) {
        let id = data.tasks[i].id;
        let parent = Some(p).filter(|&p| p != 0);
        if parent.is_some_and(|p| find(data, p).is_err()) || !data.set_parent(id, parent) {
            return Err(format!("cannot move task {id} under {p}"));
        }
    }
    let i = data.task_index(data.tasks[i].id).unwrap_or(i);
    data.touch_task(i);
    Ok(())
}

fn pretty(v: Value) -> String {
    serde_json::to_string_pretty(&v).unwrap()
}
fn call(data: &mut Data, name: &str, args: &Value) -> Result<(String, bool), String> {
    let today = Local::now().date_naive();
    match name {
        "list_tasks" => {
            let status = str_arg(args, "status").unwrap_or("open");
            let query = str_arg(args, "query").unwrap_or_default().to_lowercase();
            let tasks: Vec<Value> = data
                .tasks
                .iter()
                .filter(|t| !data.is_hidden(t))
                .filter(|t| str_arg(args, "project").is_none_or(|p| t.project == p))
                .filter(|t| match status {
                    "done" => t.done,
                    "all" => true,
                    _ => !t.done,
                })
                .filter(|t| {
                    let due = t.due_date();
                    match str_arg(args, "due") {
                        Some("today") => due.is_some_and(|d| d <= today),
                        Some("overdue") => due.is_some_and(|d| d < today),
                        Some("upcoming") => due.is_some_and(|d| d > today),
                        _ => true,
                    }
                })
                .filter(|t| query.is_empty() || t.title.to_lowercase().contains(&query) || t.notes.to_lowercase().contains(&query))
                .filter(|t| str_arg(args, "label").is_none_or(|l| t.labels.iter().any(|x| quick::fold(x) == quick::fold(l.trim_start_matches('@')))))
                .filter(|t| args.get("parent").and_then(Value::as_u64).is_none_or(|p| data.parent_of(t).unwrap_or(0) == p))
                .map(|t| task_json(data, t))
                .collect();
            Ok((pretty(json!({ "today": today.to_string(), "count": tasks.len(), "tasks": tasks })), false))
        }
        "get_task" => {
            let i = find(data, task_id(args)?)?;
            Ok((pretty(task_json(data, &data.tasks[i])), false))
        }
        "create_task" => {
            let title = required(args, "title")?;
            if let Some(due) = str_arg(args, "due") {
                parse_due(due)?;
            }
            let parent = args.get("parent").and_then(Value::as_u64).filter(|&p| p != 0);
            if let Some(p) = parent {
                find(data, p)?;
            }
            let id = match parent {
                Some(p) => data.add_child(p, title).unwrap(),
                None => data.push_task(Stored { title: title.trim().into(), ..Default::default() }),
            };
            let mut fields = args.clone();
            if parent.is_some() {
                if let Some(obj) = fields.as_object_mut() {
                    obj.remove("project");
                    obj.remove("parent");
                }
            }
            apply_fields(data, data.task_index(id).unwrap(), &fields)?;
            for sub in args["subtasks"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                data.add_child(id, sub);
            }
            Ok((pretty(task_json(data, &data.tasks[data.task_index(id).unwrap()])), true))
        }
        "quick_add" => {
            let text = required(args, "text")?;
            let names: Vec<&str> = data.projects.iter().filter(|p| p.active()).map(|p| p.name.as_str()).collect();
            let q = quick::parse(text, Local::now().naive_local(), false, &names);
            let mut t = Stored { project: q.project.clone().unwrap_or_default(), ..Default::default() };
            q.apply(&mut t);
            let id = data.push_task(t);
            let i = data.task_index(id).unwrap();
            data.touch_task(i);
            Ok((pretty(task_json(data, &data.tasks[i])), true))
        }
        "completed_report" => {
            let days = args.get("days").and_then(Value::as_u64).unwrap_or(14).clamp(1, 365);
            let r = views::report(data, today, days);
            let from = r.days.first().map_or(today, |(d, _)| *d);
            let done: Vec<Value> = data.log.iter().filter(|l| l.day().is_some_and(|d| d >= from)).map(|l| json!({ "title": l.title, "project": l.project, "at": l.at })).collect();
            let per_day: serde_json::Map<String, Value> = r.days.iter().map(|(d, n)| (d.to_string(), json!(n))).collect();
            Ok((pretty(json!({ "today": r.today, "week": r.week, "streak": r.streak, "per_day": per_day, "completed": done })), false))
        }
        "update_task" => {
            let id = task_id(args)?;
            let i = find(data, id)?;
            apply_fields(data, i, args)?;
            Ok((pretty(task_json(data, &data.tasks[data.task_index(id).unwrap()])), true))
        }
        "delete_task" => {
            let id = task_id(args)?;
            let i = find(data, id)?;
            data.touch_task(i);
            let title = data.tasks[i].title.clone();
            let count = data.subtree(id).len();
            data.delete_task(id);
            Ok((format!("deleted task {id}: {title} ({count} task(s) including children)"), true))
        }
        "add_subtask" => {
            let id = task_id(args)?;
            find(data, id)?;
            let title = required(args, "title")?;
            data.add_child(id, title);
            Ok((pretty(task_json(data, &data.tasks[data.task_index(id).unwrap()])), true))
        }
        "set_subtask" => {
            let id = task_id(args)?;
            let i = find(data, id)?;
            let index = args.get("index").and_then(Value::as_u64).ok_or("missing argument: index")? as usize;
            let done = args.get("done").and_then(Value::as_bool).ok_or("missing argument: done")?;
            let c = *data.children(id).get(index).ok_or(format!("task has no child {index}"))?;
            let child = data.tasks[c].id;
            data.set_done(child, done);
            data.touch_task(i);
            Ok((pretty(task_json(data, &data.tasks[data.task_index(id).unwrap()])), true))
        }
        "list_projects" => {
            let project = |p: &crate::data::Project| {
                let tasks: Vec<&Stored> = data.tasks.iter().filter(|t| t.project == p.name).collect();
                json!({ "name": p.name, "open": tasks.iter().filter(|t| !t.done).count(), "total": tasks.len() })
            };
            let active: Vec<Value> = data.projects.iter().filter(|p| p.active()).map(project).collect();
            let trashed: Vec<Value> = data.projects.iter().filter(|p| p.trashed).map(project).collect();
            Ok((pretty(json!({ "projects": active, "trash": trashed })), false))
        }
        "create_project" => {
            let name = required(args, "name")?;
            if data.project_index(name.trim()).is_some() {
                return Err(format!("project already exists: {name}"));
            }
            data.add_project(name);
            Ok((format!("created project {}", name.trim()), true))
        }
        "rename_project" => {
            let (name, new_name) = (required(args, "name")?, required(args, "new_name")?);
            let i = data.project_index(name).ok_or(format!("no project named {name}"))?;
            if data.project_index(new_name.trim()).is_some() {
                return Err(format!("project already exists: {new_name}"));
            }
            data.rename_project(i, new_name);
            Ok((format!("renamed {name} to {}", new_name.trim()), true))
        }
        "trash_project" => {
            let name = required(args, "name")?;
            let i = data.project_index(name).ok_or(format!("no project named {name}"))?;
            data.set_trashed(i, true);
            Ok((format!("moved {name} to the trash"), true))
        }
        _ => Err(format!("unknown tool: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rpc(method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
    }

    #[test]
    fn http_roundtrip() {
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let data = Mutex::new(Data::default());
        let port = 47_999;
        assert!(!show_running_instance(port), "nada rodando ainda");
        let shown = Arc::new(AtomicBool::new(false));
        let flag = shown.clone();
        serve(port, Box::new(move |msg| handle(&msg, &mut data.lock().unwrap()).0), Box::new(move || flag.store(true, Ordering::SeqCst))).unwrap();
        assert!(show_running_instance(port) && shown.load(Ordering::SeqCst));
        assert!(serve(port, Box::new(|_| None), Box::new(|| {})).is_err());
        let url = format!("http://127.0.0.1:{port}/mcp");
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let post = |body: Value| agent.post(&url).send_json(body).unwrap();

        let mut r = post(rpc("tools/call", json!({ "name": "create_task", "arguments": { "title": "via http" } })));
        assert_eq!(r.status(), 200);
        let v: Value = r.body_mut().read_json().unwrap();
        assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains("via http"));

        let api = |tool: &str, body: &str| {
            let mut r = agent.post(&format!("http://127.0.0.1:{port}/api/{tool}")).send(body).unwrap();
            (r.status().as_u16(), r.body_mut().read_json::<Value>().unwrap())
        };
        assert_eq!(api("quick_add", r#"{"text":"pagar luz amanhã 15h !alta"}"#).1["time"], "15:00");
        assert_eq!(api("list_tasks", "").1["count"], 2);
        assert_eq!(api("delete_task", r#"{"id":99}"#).0, 400);
        assert_eq!((api("nada", "{}").0, api("list_tasks", "[1]").0), (404, 400));
        let evil = agent.post(&format!("http://127.0.0.1:{port}/api/list_tasks")).header("Origin", "https://evil.example").send("{}").unwrap();
        assert_eq!(evil.status(), 403);

        assert_eq!(post(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).status(), 202);
        assert_eq!(agent.get(&url).call().unwrap().status(), 405);
        let evil = agent.post(&url).header("Origin", "https://evil.example").send_json(rpc("ping", json!({}))).unwrap();
        assert_eq!(evil.status(), 403);
    }

    #[test]
    fn local_origins_only() {
        assert!(is_local_origin("http://localhost:3000") && is_local_origin("http://127.0.0.1"));
        assert!(!is_local_origin("https://evil.example") && !is_local_origin("http://localhost.evil.example"));
    }

    #[test]
    fn handshake_and_tool_list() {
        let mut d = Data::default();
        let mut handle = |m: Value| super::handle(&m, &mut d).0;
        let init = handle(rpc("initialize", json!({ "protocolVersion": "2025-03-26" }))).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(handle(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
        let list = handle(rpc("tools/list", json!({}))).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"create_task") && names.contains(&"list_projects"));
        assert_eq!(handle(rpc("nope", json!({}))).unwrap()["error"]["code"], -32601);
    }

    #[test]
    fn new_fields_and_rollback() {
        let mut d = Data::default();
        let (out, _) = call(&mut d, "create_task", &json!({
            "title": "Reunião", "due": "2026-12-28", "time": "9:30", "duration": 45, "deadline": "2026-12-30",
            "repeat": "week:1", "remind": 10, "labels": ["@cliente"], "doing": true
        }))
        .unwrap();
        let t: Value = serde_json::from_str(&out).unwrap();
        assert_eq!((t["time"].as_str(), t["repeat"].as_str(), t["labels"][0].as_str()), (Some("09:30"), Some("week:1"), Some("cliente")));
        let (resp, changed) = handle(&rpc("tools/call", json!({ "name": "create_task", "arguments": { "title": "x", "repeat": "nunca" } })), &mut d);
        assert!(!changed && resp.unwrap()["result"]["isError"] == true);
        assert_eq!(d.tasks.len(), 1);
        call(&mut d, "update_task", &json!({ "id": 1, "done": true })).unwrap();
        assert!(!d.tasks[0].done && d.tasks[0].due.as_deref() != Some("2026-12-28"));
        let (out, _) = call(&mut d, "completed_report", &json!({})).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["today"], 1);
    }

    #[test]
    fn task_lifecycle() {
        let mut d = Data::default();
        let (out, changed) = call(&mut d, "create_task", &json!({
            "title": "Comprar pão", "project": "Casa", "due": "2026-12-24", "priority": 1, "subtasks": ["padaria"]
        }))
        .unwrap();
        assert!(changed);
        let created: Value = serde_json::from_str(&out).unwrap();
        let id = created["id"].as_u64().unwrap();
        assert_eq!(created["project"], "Casa");
        assert_eq!(d.projects.len(), 1);

        call(&mut d, "set_subtask", &json!({ "id": id, "index": 0, "done": true })).unwrap();
        call(&mut d, "update_task", &json!({ "id": id, "done": true, "due": "" })).unwrap();
        let t = &d.tasks[0];
        assert!(t.done && t.due.is_none());
        let child = d.children(id)[0];
        assert!(d.tasks[child].done && d.tasks[child].title == "padaria");
        let child_id = d.tasks[child].id;
        let (out, _) = call(&mut d, "create_task", &json!({ "title": "neta", "parent": child_id })).unwrap();
        let neta: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(neta["project"], "Casa");
        call(&mut d, "update_task", &json!({ "id": neta["id"], "parent": 0 })).unwrap();
        assert_eq!(d.parent_of(&d.tasks[d.task_index(neta["id"].as_u64().unwrap()).unwrap()]), None);
        assert!(call(&mut d, "create_task", &json!({ "title": "x", "due": "amanhã" })).is_err());
        assert_eq!(d.tasks.len(), 3);
        call(&mut d, "update_task", &json!({ "id": id, "project": "Rua" })).unwrap();
        assert!(d.children(id).iter().all(|&c| d.tasks[c].project == "Rua"));
        call(&mut d, "update_task", &json!({ "id": id, "project": "Casa" })).unwrap();
        call(&mut d, "trash_project", &json!({ "name": "Casa" })).unwrap();
        assert!(call(&mut d, "get_task", &json!({ "id": id })).is_err());
        let (out, _) = call(&mut d, "list_tasks", &json!({ "status": "all" })).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["count"], 0);
    }
}
