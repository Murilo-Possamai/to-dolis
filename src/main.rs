#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use chrono::{Datelike, Days, Local, Months, NaiveDate};
use data::{Data, SavedFilter, Store, Stored, data_dir, write_json};
use serde::{Deserialize, Serialize};
use serde_json::json;
use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::window::ResizeDirection;
use slint::{Model, ModelRc, SharedString, VecModel};
use std::path::Path;
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};
use std::{collections::HashMap, env, fs, path::PathBuf, rc::Rc, sync::Arc};

mod autostart;
mod chat;
mod data;
mod ics;
mod map;
mod mcp;
mod notify;
mod quick;
mod quota;
mod views;

slint::include_modules!();

const LANGS: [(&str, &str); 2] = [
    ("pt-BR", include_str!("../lang/pt-BR.json")),
    ("en", include_str!("../lang/en.json")),
];

#[derive(Serialize, Deserialize, Default)]
struct Config {
    #[serde(default)]
    lang: String,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    openrouter_key: String,
    #[serde(default)]
    openrouter_model: String,
    #[serde(default)]
    quota: Vec<String>,
    #[serde(default)]
    mcp_port: u16,
    #[serde(default)]
    theme: String,
    #[serde(default)]
    accent: String,
    #[serde(default)]
    ui_scale: u16,
    /// Pasta do tasks.json; vazia = pasta de dados.
    #[serde(default)]
    tasks_folder: String,
    /// Atalho global da captura rápida; "off" desliga.
    #[serde(default)]
    hotkey: String,
}

impl Config {
    fn tasks_path(&self) -> PathBuf {
        let folder = if self.tasks_folder.is_empty() { data_dir() } else { PathBuf::from(&self.tasks_folder) };
        folder.join("tasks.json")
    }

    fn hotkey(&self) -> &str {
        if self.hotkey.is_empty() { DEFAULT_HOTKEY } else { &self.hotkey }
    }
}

const DEFAULT_HOTKEY: &str = "Ctrl+Alt+Space";
const UNDO_LIMIT: usize = 50;
/// Letras digitadas em sequência viram um passo só do desfazer.
const TYPING_PAUSE: Duration = Duration::from_millis(1500);
struct Provider {
    id: &'static str,
    name: &'static str,
    bins: &'static [&'static str],
    dirs: &'static [&'static str],
    vscode_ext: Option<&'static str>,
}

const PROVIDERS: &[Provider] = &[
    Provider { id: "claude", name: "Claude Code", bins: &["claude"], dirs: &[".claude"], vscode_ext: None },
    Provider { id: "codex", name: "OpenAI Codex", bins: &["codex"], dirs: &[".codex"], vscode_ext: None },
    Provider { id: "antigravity", name: "Antigravity", bins: &["agy", "antigravity"], dirs: &[".gemini/antigravity", ".gemini/antigravity-cli"], vscode_ext: None },
    Provider { id: "cursor", name: "Cursor", bins: &["cursor"], dirs: &[".cursor"], vscode_ext: None },
    Provider { id: "copilot", name: "GitHub Copilot", bins: &[], dirs: &[], vscode_ext: Some("github.copilot") },
];

fn home_dir() -> Option<PathBuf> {
    env::var_os("USERPROFILE").or_else(|| env::var_os("HOME")).map(PathBuf::from)
}
fn in_path(bin: &str, path: &std::ffi::OsStr) -> bool {
    env::split_paths(path).any(|dir| ["", ".exe", ".cmd", ".bat"].iter().any(|ext| dir.join(format!("{bin}{ext}")).is_file()))
}

fn detect(p: &Provider, home: &Path, path: &std::ffi::OsStr) -> bool {
    p.bins.iter().any(|b| in_path(b, path))
        || p.dirs.iter().any(|d| home.join(d).is_dir())
        || p.vscode_ext.is_some_and(|prefix| {
            fs::read_dir(home.join(".vscode").join("extensions"))
                .map(|entries| entries.flatten().any(|e| e.file_name().to_string_lossy().starts_with(prefix)))
                .unwrap_or(false)
        })
}
fn fmt_reset(at: Option<chrono::DateTime<Local>>, relative: bool, lang: &HashMap<String, String>) -> String {
    let Some(at) = at else { return String::new() };
    let t = |k: &str| lang.get(k).cloned().unwrap_or_default();
    let when = if relative {
        let mins = (at - Local::now()).num_minutes().max(0);
        if mins >= 60 { format!("{} {}h {:02}min", t("quota.in"), mins / 60, mins % 60) } else { format!("{} {mins}min", t("quota.in")) }
    } else {
        let weekdays = t("date.weekdays");
        let day = weekdays.split(" ").nth(at.weekday().num_days_from_monday() as usize).unwrap_or_default();
        format!("{day} {}", at.format("%H:%M"))
    };
    format!("{} {when}", t("quota.resets"))
}

type QuotaResult = Result<(quota::Usage, Option<chrono::DateTime<Local>>), String>;

fn quota_status(name: &str, result: QuotaResult, lang: &HashMap<String, String>) -> QuotaStatus {
    match result {
        Ok((u, stale)) => QuotaStatus {
            name: name.into(),
            level: quota::level(&u).into(),
            has_session: u.session.is_some(),
            session_pct: u.session.map_or(0.0, |w| w.pct),
            session_reset: fmt_reset(u.session.and_then(|w| w.resets_at), true, lang).into(),
            has_week: u.week.is_some(),
            week_pct: u.week.map_or(0.0, |w| w.pct),
            week_reset: fmt_reset(u.week.and_then(|w| w.resets_at), false, lang).into(),
            note: stale
                .map(|at| lang.get("quota.stale").cloned().unwrap_or_default().replace("{time}", &at.format("%H:%M").to_string()))
                .unwrap_or_default()
                .into(),
        },
        Err(e) => QuotaStatus {
            name: name.into(),
            level: "none".into(),
            note: lang.get(&e).cloned().unwrap_or(e).into(),
            ..Default::default()
        },
    }
}

fn quota_rows(config: &Config, detected: &[&str]) -> Vec<QuotaProvider> {
    PROVIDERS
        .iter()
        .map(|p| QuotaProvider {
            id: p.id.into(),
            name: p.name.into(),
            enabled: config.quota.iter().any(|q| q == p.id),
            detected: detected.contains(&p.id),
        })
        .collect()
}

struct State {
    data: Data,
    store: Store,
    save_failed: bool,
    undo: Vec<Data>,
    redo: Vec<Data>,
    /// Último passo do desfazer, se foi digitação.
    typing: Option<Instant>,
    /// A edição em andamento é digitação.
    typing_now: bool,
    view: String,
    status: String,
    sort: String,
    sort_desc: bool,
    /// Tabela nas telas que não são de projeto (os projetos guardam o próprio modo).
    table: bool,
    query: String,
    cal_month: NaiveDate,
    cal_day: NaiveDate,
    cal_week: bool,
    closed_folders: Vec<String>,
    detail: Option<u64>,
    map_drag: Option<u64>,
    /// Datas numéricas em mês/dia (inglês).
    mdy: bool,
}

impl State {
    fn new(mut store: Store, mdy: bool) -> State {
        State {
            data: store.load(),
            store,
            save_failed: false,
            undo: Vec::new(),
            redo: Vec::new(),
            typing: None,
            typing_now: false,
            view: "today".into(),
            status: "all".into(),
            sort: "created".into(),
            sort_desc: false,
            table: false,
            query: String::new(),
            cal_month: today().with_day(1).unwrap(),
            cal_day: today(),
            cal_week: false,
            closed_folders: Vec::new(),
            detail: None,
            map_drag: None,
            mdy,
        }
    }

    fn save(&mut self) {
        self.save_failed = !self.store.save(&self.data);
    }

    /// Salva o que mudou desde `before` e deixa desfazer. Devolve se algo mudou.
    fn commit(&mut self, before: Data) -> bool {
        let typing = std::mem::take(&mut self.typing_now);
        if before == self.data {
            return false;
        }
        let merge = typing && self.typing.is_some_and(|t| t.elapsed() < TYPING_PAUSE);
        self.typing = typing.then(Instant::now);
        if !merge || self.undo.is_empty() {
            self.undo.push(before);
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.save();
        true
    }

    /// O projeto ou filtro aberto pode ter sumido (desfazer, outro computador).
    fn fix_view(&mut self) {
        let gone = self.view.starts_with("project:") && current_project_index(self).is_none() || self.view.starts_with("filter:") && self.filter_index().is_none();
        if gone {
            self.view = "today".into();
        }
    }

    fn step(&mut self, back: bool) {
        let Some(mut data) = (if back { self.undo.pop() } else { self.redo.pop() }) else { return };
        // Voltar no tempo não pode repetir lembretes que já apareceram.
        for t in &mut data.tasks {
            if let Some(i) = self.data.task_index(t.id) {
                t.reminded = self.data.tasks[i].reminded.clone();
            }
        }
        let current = std::mem::replace(&mut self.data, data);
        if back { &mut self.redo } else { &mut self.undo }.push(current);
        self.typing = None;
        self.fix_view();
        self.save();
    }

    fn parse(&self, text: &str) -> quick::Quick {
        let names: Vec<&str> = self.data.projects.iter().filter(|p| p.active()).map(|p| p.name.as_str()).collect();
        quick::parse(text, now(), self.mdy, &names)
    }

    fn filter_index(&self) -> Option<usize> {
        self.view.strip_prefix("filter:")?.parse().ok().filter(|i| *i < self.data.filters.len())
    }

    /// Consulta da tela de filtros ou do filtro salvo aberto.
    fn active_query(&self) -> Option<&str> {
        if self.view == "filters" {
            return Some(&self.query);
        }
        self.filter_index().map(|i| self.data.filters[i].query.as_str())
    }

    fn mode(&self) -> &str {
        match current_project_index(self).map(|i| &self.data.projects[i]) {
            Some(p) if p.map => "map",
            Some(p) if !p.mode.is_empty() => &p.mode,
            None if self.table => "table",
            _ => "list",
        }
    }
}

fn load_lang(config: &Config) -> (&'static str, HashMap<String, String>) {
    let want = if config.lang.is_empty() {
        env::var("TODOLIS_LANG").or_else(|_| env::var("LANG")).unwrap_or_default()
    } else {
        config.lang.clone()
    };
    let (code, src) = LANGS.iter().find(|(code, _)| want.starts_with(&code[..2])).unwrap_or(&LANGS[0]);
    (code, serde_json::from_str(src).expect("lang json inválido"))
}

const DEFAULT_MCP_PORT: u16 = 47821;
const DEFAULT_ACCENT: &str = "#D71921";
fn parse_hex(s: &str) -> Option<(slint::Color, String)> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some((slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8), format!("#{}", h.to_uppercase())))
}
fn show_window(ui: &AppWindow) {
    let _ = ui.show();
    ui.window().set_minimized(false);
    ui.window().with_winit_window(|w| w.focus_window());
}
fn mcp_clients(url: &str, lang: &HashMap<String, String>) -> Vec<McpClient> {
    let pretty = |v: serde_json::Value| serde_json::to_string_pretty(&v).unwrap();
    let clients = [
        ("Claude Code", "mcp.claude_code", format!("claude mcp add --transport http to-dolis {url}")),
        ("Cursor", "mcp.cursor", pretty(json!({ "mcpServers": { "to-dolis": { "url": url } } }))),
        ("VS Code", "mcp.vscode", pretty(json!({ "servers": { "to-dolis": { "type": "http", "url": url } } }))),
        ("Claude Desktop", "mcp.claude_desktop", pretty(json!({ "mcpServers": { "to-dolis": { "command": "npx", "args": ["-y", "mcp-remote", url] } } }))),
    ];
    clients
        .into_iter()
        .map(|(name, key, snippet)| McpClient {
            name: name.into(),
            steps: lang.get(key).cloned().unwrap_or_default().into(),
            snippet: snippet.into(),
        })
        .collect()
}

thread_local! {
    static MCP_HANDLER: RefCell<Option<Box<dyn Fn(&serde_json::Value) -> Option<serde_json::Value>>>> = RefCell::new(None);
}
fn dispatch_on_ui_thread(msg: serde_json::Value) -> Option<serde_json::Value> {
    let (tx, rx) = std::sync::mpsc::channel();
    slint::invoke_from_event_loop(move || {
        let resp = MCP_HANDLER.with(|h| h.borrow().as_ref().and_then(|f| f(&msg)));
        let _ = tx.send(resp);
    })
    .ok()?;
    rx.recv().ok().flatten()
}

fn load_config() -> Config {
    let mut c: Config = fs::read_to_string(data_dir().join("config.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    for id in c.quota.iter_mut().filter(|id| *id == "gemini") {
        *id = "antigravity".into();
    }
    c.quota.sort();
    c.quota.dedup();
    c
}
fn current_day(s: &State) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.view.strip_prefix("day:")?, "%Y-%m-%d").ok()
}

fn current_project_index(s: &State) -> Option<usize> {
    let i: usize = s.view.strip_prefix("project:")?.parse().ok()?;
    s.data.projects.get(i).filter(|p| p.active()).map(|_| i)
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

fn now() -> chrono::NaiveDateTime {
    Local::now().naive_local()
}

fn due_label(t: &Stored, today: NaiveDate, lang: &HashMap<String, String>) -> String {
    let Some(d) = t.due_date() else { return String::new() };
    let mut out = fmt_due(d, today, lang);
    if let Some(time) = &t.time {
        out += &format!(" {time}");
    }
    if !t.repeat.is_empty() {
        out += " ∞";
    }
    out
}

fn is_overdue(t: &Stored, now: chrono::NaiveDateTime) -> bool {
    let late = |d: Option<NaiveDate>| d.is_some_and(|d| d < now.date());
    !t.done && (late(t.due_date()) || late(t.deadline_date()) || t.due_at().is_some_and(|a| a < now))
}
fn fmt_due(d: NaiveDate, today: NaiveDate, lang: &HashMap<String, String>) -> String {
    let t = |k: &str| lang.get(k).cloned().unwrap_or_default();
    match (d - today).num_days() {
        0 => t("date.today"),
        1 => t("date.tomorrow"),
        -1 => t("date.yesterday"),
        _ => {
            let months = t("date.months");
            let month = months.split(' ').nth(d.month0() as usize).unwrap_or_default();
            if d.year() == today.year() {
                format!("{} {month}", d.day())
            } else {
                format!("{} {month} {}", d.day(), d.year())
            }
        }
    }
}

fn fmt_day_month(d: NaiveDate, lang: &HashMap<String, String>) -> String {
    let months = views::text(lang, "date.months");
    format!("{} {}", d.day(), months.split(' ').nth(d.month0() as usize).unwrap_or_default())
}

fn to_slint_date(d: NaiveDate) -> Date {
    Date { year: d.year(), month: d.month() as i32, day: d.day() as i32 }
}
fn task_meta(data: &Data, t: &Stored, show_project: bool, today: NaiveDate, lang: &HashMap<String, String>) -> String {
    let mut parts = Vec::new();
    if show_project && !t.project.is_empty() {
        parts.push(format!("# {}", t.project));
    }
    let children = data.children(t.id);
    if !children.is_empty() {
        let done = children.iter().filter(|&&c| data.tasks[c].done).count();
        parts.push(format!("□ {done}/{}", children.len()));
    }
    if let Some(d) = t.deadline_date() {
        parts.push(format!("{} {}", views::text(lang, "meta.until"), fmt_due(d, today, lang)));
    }
    if t.duration > 0 {
        parts.push(views::fmt_minutes(t.duration));
    }
    parts.extend(t.labels.iter().map(|l| format!("@{l}")));
    if !t.notes.trim().is_empty() {
        parts.push("≡".into());
    }
    parts.join("   ")
}
fn sync<T: Clone + PartialEq + 'static>(model: &ModelRc<T>, new: Vec<T>) {
    let m = model.as_any().downcast_ref::<VecModel<T>>().expect("model é VecModel");
    if m.row_count() != new.len() {
        return m.set_vec(new);
    }
    for (i, t) in new.into_iter().enumerate() {
        if m.row_data(i).as_ref() != Some(&t) {
            m.set_row_data(i, t);
        }
    }
}

fn project_item(data: &Data, i: usize) -> ProjectItem {
    let name = &data.projects[i].name;
    ProjectItem {
        idx: i as i32,
        name: name.as_str().into(),
        count: data.tasks.iter().filter(|t| t.project == *name).count() as i32,
    }
}
fn task_row(d: &Data, i: usize, depth: usize, show_project: bool, now: chrono::NaiveDateTime, lang: &HashMap<String, String>) -> Task {
    let t = &d.tasks[i];
    let today = now.date();
    Task {
        id: i as i32,
        title: t.title.as_str().into(),
        done: t.done,
        due: due_label(t, today, lang).into(),
        overdue: is_overdue(t, now),
        pick: to_slint_date(t.due_date().unwrap_or(today)),
        priority: t.priority as i32,
        meta: task_meta(d, t, show_project, today, lang).into(),
        depth: depth as i32,
        has_children: !d.children(t.id).is_empty(),
        collapsed: t.collapsed,
        project: t.project.as_str().into(),
        deadline: t.deadline_date().map(|x| fmt_due(x, today, lang)).unwrap_or_default().into(),
        duration: if t.duration > 0 { views::fmt_minutes(t.duration).into() } else { SharedString::new() },
    }
}

/// Linhas da barra lateral: pastas com seus projetos e depois os projetos soltos.
fn side_rows(d: &Data, closed: &[String]) -> Vec<SideRow> {
    let active: Vec<usize> = (0..d.projects.len()).filter(|&i| d.projects[i].active()).collect();
    let mut folders: Vec<&str> = active.iter().map(|&i| d.projects[i].folder.as_str()).filter(|f| !f.is_empty()).collect();
    folders.sort_by_key(|f| f.to_lowercase());
    folders.dedup();
    let row = |i: usize, inside: bool| SideRow { header: false, name: d.projects[i].name.as_str().into(), idx: i as i32, inside, closed: false };
    let mut out = Vec::new();
    for f in folders {
        let is_closed = closed.iter().any(|c| c == f);
        out.push(SideRow { header: true, name: f.into(), idx: -1, inside: false, closed: is_closed });
        if !is_closed {
            out.extend(active.iter().filter(|&&i| d.projects[i].folder == f).map(|&i| row(i, true)));
        }
    }
    out.extend(active.iter().filter(|&&i| d.projects[i].folder.is_empty()).map(|&i| row(i, false)));
    out
}

fn refresh(ui: &AppWindow, s: &State, lang: &HashMap<String, String>) {
    let now = now();
    let today = now.date();
    let project = current_project_index(s);
    let project_name = project.map(|i| s.data.projects[i].name.as_str());
    let day = current_day(s);
    let query = s.active_query();
    let mode = s.mode().to_string();
    let d = &s.data;
    let sort = if s.sort == "created" && matches!(s.view.as_str(), "today" | "upcoming") { "date" } else { s.sort.as_str() };
    let compare = |a: &Stored, b: &Stored| views::compare(a, b, sort, s.sort_desc);
    let status_ok = |t: &Stored| match s.status.as_str() {
        "open" => !t.done,
        "done" => t.done,
        _ => true,
    };
    let rows: Vec<(usize, usize)> = match project_name {
        Some(name) if mode == "list" => {
            let roots: Vec<usize> = (0..d.tasks.len())
                .filter(|&i| d.tasks[i].project == name && d.parent_of(&d.tasks[i]).is_none())
                .collect();
            let mut out = Vec::new();
            let mut skip_below: Option<usize> = None;
            for (i, depth) in d.tree_order_by(&roots, true, &compare) {
                if skip_below.is_some_and(|sd| depth > sd) {
                    continue;
                }
                skip_below = None;
                let done = d.tasks[i].done;
                match s.status.as_str() {
                    "open" if done => skip_below = Some(depth),
                    "done" if !done => {}
                    _ => out.push((i, depth)),
                }
            }
            out
        }
        _ => {
            let mut visible: Vec<usize> = (0..d.tasks.len())
                .filter(|&i| {
                    let t = &d.tasks[i];
                    let due = t.due_date();
                    let shown = match s.view.as_str() {
                        "today" => due.map_or(d.parent_of(t).is_none(), |x| x <= today) || t.deadline_date().is_some_and(|x| x <= today),
                        "upcoming" => due.is_some_and(|x| x > today) || t.deadline_date().is_some_and(|x| x > today),
                        _ if day.is_some() => due == day,
                        _ if project_name.is_some() => project_name == Some(t.project.as_str()),
                        _ => query.is_some_and(|q| quick::matches(q, d, t, today)),
                    };
                    shown && !d.is_hidden(t) && status_ok(t)
                })
                .collect();
            visible.sort_by(|a, b| compare(&d.tasks[*a], &d.tasks[*b]));
            visible.into_iter().map(|i| (i, 0)).collect()
        }
    };
    let tasks: Vec<Task> = rows.into_iter().map(|(i, depth)| task_row(d, i, depth, project.is_none(), now, lang)).collect();
    sync(&ui.get_tasks(), tasks);
    ui.set_mode(mode.as_str().into());
    ui.set_query(query.unwrap_or_default().into());
    ui.set_current_filter(s.filter_index().map_or(-1, |i| i as i32));
    ui.set_sort_desc(s.sort_desc);
    ui.set_save_failed(s.save_failed);
    sync(&ui.get_saved_filters(), d.filters.iter().map(|f| f.name.as_str().into()).collect());
    sync(&ui.get_labels(), d.all_labels().into_iter().map(SharedString::from).collect());
    sync(&ui.get_project_rows(), side_rows(d, &s.closed_folders));
    sync(&ui.get_templates(), (0..d.projects.len()).filter(|&i| d.projects[i].template && !d.projects[i].trashed).map(|i| project_item(d, i)).collect());
    ui.set_auto_roll(d.auto.roll_overdue);
    ui.set_auto_children(d.auto.finish_children);
    ui.set_auto_parent(d.auto.finish_parent);

    if let (true, Some(name)) = (mode == "board", project_name) {
        let column = |col: usize| -> Vec<Task> {
            let mut c: Vec<usize> = (0..d.tasks.len())
                .filter(|&i| {
                    let t = &d.tasks[i];
                    let at = if t.done { 2 } else { t.doing as usize };
                    t.project == name && d.parent_of(t).is_none() && at == col
                })
                .collect();
            c.sort_by(|a, b| compare(&d.tasks[*a], &d.tasks[*b]));
            c.into_iter().map(|i| task_row(d, i, 0, false, now, lang)).collect()
        };
        sync(&ui.get_board_todo(), column(0));
        sync(&ui.get_board_doing(), column(1));
        sync(&ui.get_board_done(), column(2));
    }
    let map_mode = mode == "map";
    if let (true, Some(name)) = (map_mode, project_name) {
        let l = map::layout(d, name);
        let dragged = s.map_drag.map(|id| d.subtree(id)).unwrap_or_default();
        let nodes: Vec<MapNode> = l
            .nodes
            .iter()
            .map(|n| {
                let t = d.task_index(n.id).map(|i| &d.tasks[i]);
                MapNode {
                    id: n.id as i32,
                    title: t.map_or(name, |t| t.title.as_str()).into(),
                    done: t.is_some_and(|t| t.done),
                    priority: t.map_or(0, |t| t.priority as i32),
                    root: n.id == 0,
                    x: n.x,
                    y: n.y,
                    w: n.w,
                    h: n.h,
                    children: n.children as i32,
                    collapsed: n.collapsed,
                    moving: dragged.contains(&n.id),
                }
            })
            .collect();
        let edges: Vec<MapEdge> = l
            .edges
            .iter()
            .map(|e| MapEdge {
                x1: e.x1,
                y1: e.y1,
                x2: e.x2,
                y2: e.y2,
                moving: match (dragged.contains(&e.from), dragged.contains(&e.to)) {
                    (true, _) => 1,
                    (false, true) => 2,
                    _ => 0,
                },
            })
            .collect();
        let (bx, by, bw, bh) = l.bounds();
        sync(&ui.get_map_nodes(), nodes);
        sync(&ui.get_map_edges(), edges);
        ui.set_map_bounds(MapBounds { x: bx, y: by, w: bw, h: bh });
    }

    let alive: Vec<ProjectItem> = (0..d.projects.len()).filter(|&i| d.projects[i].active()).map(|i| project_item(d, i)).collect();
    sync(&ui.get_projects(), alive);
    sync(&ui.get_recents(), d.recents().into_iter().map(|i| project_item(d, i)).collect());
    sync(&ui.get_trash(), (0..d.projects.len()).filter(|&i| d.projects[i].trashed).map(|i| project_item(d, i)).collect());

    let title = match (project_name, day) {
        (Some(p), _) => p.to_string(),
        (_, Some(d)) => fmt_due(d, today, lang),
        _ if s.filter_index().is_some() => d.filters[s.filter_index().unwrap()].name.clone(),
        _ => lang.get(&format!("nav.{}", s.view)).cloned().unwrap_or_default(),
    };
    ui.set_view(s.view.as_str().into());
    ui.set_view_title(title.into());
    ui.set_current_project(project.map_or(-1, |i| i as i32));
    ui.set_status(s.status.as_str().into());
    ui.set_sort(s.sort.as_str().into());

    if let Some(t) = s.detail.and_then(|id| d.task_index(id)).map(|i| &d.tasks[i]) {
        let meta = d.parent_of(t).and_then(|p| d.task_index(p)).map(|p| format!("▸ {}", d.tasks[p].title)).unwrap_or_default();
        let fields: Vec<DetailField> = ["when", "project", "deadline", "duration", "repeat", "remind", "labels", "then"]
            .into_iter()
            .map(|key| DetailField { key: key.into(), value: views::field_value(t, key, lang, s.mdy).into() })
            .collect();
        sync(&ui.get_detail_fields(), fields);
        let subs: Vec<Sub> = d.children(t.id).into_iter().map(|c| Sub { title: d.tasks[c].title.as_str().into(), done: d.tasks[c].done }).collect();
        ui.set_detail(TaskDetail {
            title: t.title.as_str().into(),
            done: t.done,
            priority: t.priority as i32,
            notes: t.notes.as_str().into(),
            meta: meta.into(),
            subs: ModelRc::new(VecModel::from(subs)),
        });
    }

    if s.view == "calendar" {
        let months = lang.get("date.months_full").cloned().unwrap_or_default();
        let month = months.split(" ").nth(s.cal_month.month0() as usize).unwrap_or_default();
        ui.set_cal_week(s.cal_week);
        if s.cal_week {
            let monday = s.cal_day - Days::new(s.cal_day.weekday().num_days_from_monday() as u64);
            let sunday = monday + Days::new(6);
            ui.set_cal_title(format!("{} – {}", fmt_day_month(monday, lang), fmt_day_month(sunday, lang)).into());
            ui.set_cal_days(ModelRc::new(VecModel::from(calendar_range(monday, 7, sunday, d, today, true))));
            let blocks: Vec<CalBlock> = monday
                .iter_days()
                .take(7)
                .enumerate()
                .flat_map(|(col, day)| views::day_blocks(d, day).into_iter().map(move |b| (col, b)))
                .map(|(col, b)| CalBlock {
                    id: b.index as i32,
                    title: d.tasks[b.index].title.as_str().into(),
                    time: d.tasks[b.index].time.clone().unwrap_or_default().into(),
                    done: d.tasks[b.index].done,
                    priority: d.tasks[b.index].priority as i32,
                    col: col as i32,
                    start: b.start as i32,
                    len: b.len as i32,
                    lane: b.lane as i32,
                    lanes: b.lanes as i32,
                })
                .collect();
            ui.set_cal_blocks(ModelRc::new(VecModel::from(blocks)));
        } else {
            ui.set_cal_title(format!("{month} {}", s.cal_month.year()).into());
            ui.set_cal_days(ModelRc::new(VecModel::from(calendar_days(s.cal_month, d, today))));
        }
    }

    if s.view == "reports" {
        let r = views::report(d, today, 14);
        let bars: Vec<ReportBar> = r
            .days
            .iter()
            .map(|(day, n)| ReportBar { label: format!("{:02}", day.day()).into(), count: *n as i32, today: *day == today })
            .collect();
        let recent: Vec<DoneItem> = d
            .log
            .iter()
            .rev()
            .take(50)
            .map(|l| {
                let when = l.day().map(|x| fmt_due(x, today, lang)).unwrap_or_default();
                let project = if l.project.is_empty() { String::new() } else { format!("# {}   ", l.project) };
                DoneItem { title: l.title.as_str().into(), meta: format!("{project}{when} {}", l.at.get(11..).unwrap_or_default()).into() }
            })
            .collect();
        let open = d.tasks.iter().filter(|t| !t.done && !d.is_hidden(t));
        ui.set_report(ReportData {
            today: r.today as i32,
            week: r.week as i32,
            streak: r.streak as i32,
            overdue: open.filter(|t| is_overdue(t, now)).count() as i32,
            max: r.days.iter().map(|(_, n)| *n).max().unwrap_or(0).max(1) as i32,
            bars: ModelRc::new(VecModel::from(bars)),
            recent: ModelRc::new(VecModel::from(recent)),
        });
    }
}
fn search(data: &Data, query: &str, no_project: &str) -> Vec<SearchGroup> {
    let q = query.trim().to_lowercase();
    let matches = |t: &Stored| {
        if q.is_empty() {
            return !t.done;
        }
        t.title.to_lowercase().contains(&q) || t.notes.to_lowercase().contains(&q)
    };
    let groups = std::iter::once(String::new()).chain(data.projects.iter().filter(|p| p.active()).map(|p| p.name.clone()));
    groups
        .filter_map(|project| {
            let hits: Vec<SearchHit> = data
                .tasks
                .iter()
                .enumerate()
                .filter(|(_, t)| t.project == project && !data.is_hidden(t) && matches(t))
                .map(|(i, t)| SearchHit { id: i as i32, title: t.title.as_str().into(), done: t.done })
                .collect();
            (!hits.is_empty()).then(|| SearchGroup {
                project: if project.is_empty() { no_project.into() } else { project.into() },
                tasks: ModelRc::new(VecModel::from(hits)),
            })
        })
        .collect()
}
fn calendar_days(month: NaiveDate, data: &Data, today: NaiveDate) -> Vec<CalDay> {
    let start = month - Days::new(month.weekday().num_days_from_monday() as u64);
    calendar_range(start, 42, month, data, today, false)
}

/// `untimed`: só as tarefas sem hora (na semana, as com hora viram blocos).
fn calendar_range(start: NaiveDate, count: u64, month: NaiveDate, data: &Data, today: NaiveDate, untimed: bool) -> Vec<CalDay> {
    const SHOWN: usize = 3;
    (0..count)
        .map(|i| {
            let d = start + Days::new(i);
            let tasks: Vec<CalTask> = data
                .tasks
                .iter()
                .filter(|t| t.due_date() == Some(d) && !data.is_hidden(t) && !(untimed && t.time.is_some()))
                .map(|t| CalTask { title: t.time.iter().map(String::as_str).chain([t.title.as_str()]).collect::<Vec<_>>().join(" ").into(), done: t.done })
                .collect();
            let more = tasks.len().saturating_sub(SHOWN) as i32;
            CalDay {
                day: d.day() as i32,
                iso: d.to_string().into(),
                weekday: d.weekday().num_days_from_monday() as i32,
                in_month: untimed || d.month() == month.month(),
                today: d == today,
                tasks: ModelRc::new(VecModel::from(tasks.into_iter().take(SHOWN).collect::<Vec<_>>())),
                more,
            }
        })
        .collect()
}
fn open_folder(path: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(path).spawn();
}

fn init_models(ui: &AppWindow) {
    ui.set_tasks(ModelRc::new(VecModel::<Task>::default()));
    ui.set_map_nodes(ModelRc::new(VecModel::<MapNode>::default()));
    ui.set_map_edges(ModelRc::new(VecModel::<MapEdge>::default()));
    ui.set_projects(ModelRc::new(VecModel::<ProjectItem>::default()));
    ui.set_recents(ModelRc::new(VecModel::<ProjectItem>::default()));
    ui.set_trash(ModelRc::new(VecModel::<ProjectItem>::default()));
    ui.set_templates(ModelRc::new(VecModel::<ProjectItem>::default()));
    ui.set_project_rows(ModelRc::new(VecModel::<SideRow>::default()));
    ui.set_saved_filters(ModelRc::new(VecModel::<SharedString>::default()));
    ui.set_labels(ModelRc::new(VecModel::<SharedString>::default()));
    ui.set_detail_fields(ModelRc::new(VecModel::<DetailField>::default()));
    ui.set_board_todo(ModelRc::new(VecModel::<Task>::default()));
    ui.set_board_doing(ModelRc::new(VecModel::<Task>::default()));
    ui.set_board_done(ModelRc::new(VecModel::<Task>::default()));
}

fn api_backend(c: &Config) -> Option<chat::Backend> {
    let key = |saved: &str, var: &str| Some(saved.to_string()).filter(|k| !k.is_empty()).or_else(|| env::var(var).ok());
    if c.provider == "openrouter" {
        key(&c.openrouter_key, "OPENROUTER_API_KEY").map(|key| chat::Backend::OpenRouter {
            key,
            model: if c.openrouter_model.is_empty() { chat::DEFAULT_OPENROUTER_MODEL.into() } else { c.openrouter_model.clone() },
        })
    } else {
        key(&c.api_key, "ANTHROPIC_API_KEY").map(|key| chat::Backend::Anthropic { key })
    }
}

fn append_to(ui: &slint::Weak<AppWindow>) -> impl Fn(String) + use<> {
    let ui = ui.clone();
    move |text| {
        let _ = ui.upgrade_in_event_loop(move |ui| chat::append(&ui, &text));
    }
}

/// Pergunta avulsa à IA configurada, fora da conversa e sem ferramentas. Bloqueia: rodar numa thread.
fn ask_ai(claude: bool, backend: Option<chat::Backend>, system: &str, prompt: &str) -> Result<String, String> {
    let out = RefCell::new(String::new());
    let collect = |t: String| out.borrow_mut().push_str(&t);
    let cancel = chat::Cancel::default();
    if claude {
        let exe = chat::find_claude().ok_or("chat.no_claude")?;
        let (mcp_config, system_file) = (data_dir().join("claude-empty-mcp.json"), data_dir().join("claude-lines-system.txt"));
        write_json(&mcp_config, &json!({ "mcpServers": {} }));
        fs::write(&system_file, system).map_err(|e| e.to_string())?;
        chat::claude_code(&exe, &mcp_config, &system_file, None, prompt, &collect, &cancel)?;
    } else {
        let backend = backend.ok_or("chat.no_key")?;
        chat::stream(&backend, system, vec![json!({ "role": "user", "content": prompt })], &collect, &cancel)?;
    }
    let text = out.into_inner();
    // Alguns modelos embrulham a resposta num bloco de código.
    Ok(text.lines().filter(|l| !l.trim_start().starts_with("```")).collect::<Vec<_>>().join("\n").trim_matches('\n').to_string())
}

fn show_capture(w: &QuickWindow) {
    let _ = w.show();
    // A janela nativa só nasce na volta do laço de eventos.
    let weak = w.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(w) = weak.upgrade() else { return };
        let Ok(win) = w.window().winit_window().await else { return };
        if let Some(m) = win.current_monitor().or_else(|| win.primary_monitor()) {
            let (area, origin, size) = (m.size(), m.position(), win.outer_size());
            let x = origin.x + (area.width as i32 - size.width as i32) / 2;
            win.set_outer_position(slint::winit_030::winit::dpi::PhysicalPosition::new(x, origin.y + area.height as i32 / 4));
        }
        win.focus_window();
    });
}

fn main() -> Result<(), slint::PlatformError> {
    let config = Rc::new(RefCell::new(load_config()));
    let port = if config.borrow().mcp_port == 0 { DEFAULT_MCP_PORT } else { config.borrow().mcp_port };
    if mcp::show_running_instance(port) {
        return Ok(());
    }

    let ui = AppWindow::new()?;
    let (lang_code, lang) = load_lang(&config.borrow());
    let lang = Arc::new(lang);
    let state = Rc::new(RefCell::new(State::new(Store::new(config.borrow().tasks_path()), lang_code == "en")));
    init_models(&ui);

    let l = lang.clone();
    ui.global::<Lang>().on_t(move |key| l.get(key.as_str()).map(|s| s.into()).unwrap_or(key));
    let update = {
        let (ui, state, lang) = (ui.as_weak(), state.clone(), lang.clone());
        move |persist: bool, f: &dyn Fn(&mut State)| {
            let mut s = state.borrow_mut();
            let before = persist.then(|| s.data.clone());
            f(&mut s);
            // O aviso com DESFAZER vale só para a última mudança.
            if before.is_some_and(|b| s.commit(b)) {
                if let Some(ui) = ui.upgrade() {
                    ui.set_snack("".into());
                }
            }
            if let Some(ui) = ui.upgrade() {
                refresh(&ui, &s, &lang);
            }
        }
    };
    let update = Rc::new(update);
    let create = |s: &mut State, text: &str, project: String| {
        let due = match s.view.as_str() {
            "today" => Some(today()),
            "upcoming" => today().succ_opt(),
            _ => current_day(s),
        };
        let q = s.parse(text);
        let project = q.project.clone().unwrap_or(project);
        let mut t = Stored { project: project.clone(), due: due.map(|d| d.to_string()), ..Default::default() };
        q.apply(&mut t);
        s.data.push_task(t);
        s.data.touch(&project);
    };
    let (st, l) = (state.clone(), lang.clone());
    ui.on_quick_preview(move |text| {
        let s = st.borrow();
        views::preview(&s.parse(&text), &l, s.mdy).into()
    });

    let snack = {
        let (weak, l) = (ui.as_weak(), lang.clone());
        move |key: &str| {
            if let Some(ui) = weak.upgrade() {
                ui.set_snack_undo(true);
                ui.set_snack(views::text(&l, key).into());
            }
        }
    };
    let snack = Rc::new(snack);
    let (u, weak) = (update.clone(), ui.as_weak());
    ui.on_undo(move |back| {
        u(false, &|s| s.step(back));
        if let Some(ui) = weak.upgrade() {
            ui.set_snack("".into());
        }
    });

    let u = update.clone();
    ui.on_add(move |title| {
        u(true, &|s| {
            let project = current_project_index(s).map(|i| s.data.projects[i].name.clone()).unwrap_or_default();
            create(s, &title, project);
        })
    });

    let u = update.clone();
    ui.on_create_task(move |title, idx| {
        u(true, &|s| {
            let project = usize::try_from(idx).ok().and_then(|i| s.data.projects.get(i)).map(|p| p.name.clone()).unwrap_or_default();
            create(s, &title, project);
        })
    });
    let edit_task = {
        let u = update.clone();
        move |id: usize, f: &dyn Fn(&mut Stored)| {
            u(true, &|s| {
                if let Some(t) = s.data.tasks.get_mut(id) {
                    f(t);
                    s.data.touch_task(id);
                }
            })
        }
    };
    let edit_task = Rc::new(edit_task);

    let toggle = {
        let u = update.clone();
        move |id: u64| {
            u(true, &|s| {
                if let Some(i) = s.data.task_index(id) {
                    let done = !s.data.tasks[i].done;
                    s.data.set_done(id, done);
                }
            })
        }
    };
    let toggle = Rc::new(toggle);

    let (tg, st) = (toggle.clone(), state.clone());
    ui.on_toggle(move |i| {
        let id = st.borrow().data.tasks.get(i as usize).map(|t| t.id);
        if let Some(id) = id {
            tg(id);
        }
    });

    let (u, sn) = (update.clone(), snack.clone());
    ui.on_remove(move |i| {
        u(true, &|s| {
            if let Some(id) = s.data.tasks.get(i as usize).map(|t| t.id) {
                s.data.touch_task(i as usize);
                s.data.delete_task(id);
            }
        });
        sn("snack.deleted");
    });
    let e = edit_task.clone();
    ui.on_toggle_collapse(move |i| e(i as usize, &|t| t.collapsed = !t.collapsed));

    let e = edit_task.clone();
    ui.on_set_due(move |id, d| {
        let Some(date) = NaiveDate::from_ymd_opt(d.year, d.month as u32, d.day as u32) else { return };
        e(id as usize, &|t| t.due = Some(date.to_string()))
    });

    let e = edit_task.clone();
    ui.on_clear_due(move |id| {
        e(id as usize, &|t| {
            t.due = None;
            t.time = None;
            t.repeat.clear();
        })
    });
    let (u, weak) = (update.clone(), ui.as_weak());
    ui.on_open_detail(move |i| {
        u(false, &|s| s.detail = s.data.tasks.get(i as usize).map(|t| t.id));
        if let Some(ui) = weak.upgrade() {
            ui.set_modal("detail".into());
        }
    });

    let edit_detail = {
        let (e, st) = (edit_task.clone(), state.clone());
        move |typing: bool, f: &dyn Fn(&mut Stored)| {
            let index = {
                let mut s = st.borrow_mut();
                let index = s.detail.and_then(|id| s.data.task_index(id));
                s.typing_now = typing && index.is_some();
                index
            };
            if let Some(i) = index {
                e(i, f);
            }
        }
    };
    let edit_detail = Rc::new(edit_detail);

    let (tg, st) = (toggle.clone(), state.clone());
    ui.on_detail_toggle(move || {
        let id = st.borrow().detail;
        if let Some(id) = id {
            tg(id);
        }
    });
    let ed = edit_detail.clone();
    ui.on_detail_title(move |title| {
        if !title.trim().is_empty() {
            ed(true, &|t| t.title = title.to_string());
        }
    });
    let ed = edit_detail.clone();
    ui.on_detail_priority(move |p| ed(false, &|t| t.priority = p.clamp(0, 3) as u8));
    let ed = edit_detail.clone();
    ui.on_detail_notes(move |notes| ed(true, &|t| t.notes = notes.to_string()));
    let (u, l) = (update.clone(), lang.clone());
    ui.on_detail_set(move |key, value| {
        let ok = Cell::new(false);
        u(true, &|s| {
            s.typing_now = true;
            if let Some(i) = s.detail.and_then(|id| s.data.task_index(id)) {
                ok.set(views::set_field(&mut s.data, i, &key, &value, now(), &l, s.mdy));
            }
        });
        ok.get()
    });
    let u = update.clone();
    ui.on_sub_add(move |title| {
        u(true, &|s| {
            if let Some(id) = s.detail {
                s.data.add_child(id, &title);
            }
        })
    });
    let u = update.clone();
    ui.on_sub_toggle(move |n| {
        u(true, &|s| {
            if let Some(c) = s.detail.and_then(|id| s.data.children(id).get(n as usize).copied()) {
                let (id, done) = (s.data.tasks[c].id, !s.data.tasks[c].done);
                s.data.set_done(id, done);
            }
        })
    });
    let u = update.clone();
    ui.on_sub_remove(move |n| {
        u(true, &|s| {
            if let Some(c) = s.detail.and_then(|id| s.data.children(id).get(n as usize).copied()) {
                let id = s.data.tasks[c].id;
                s.data.touch_task(c);
                s.data.delete_task(id);
            }
        })
    });
    let u = update.clone();
    ui.on_set_mode(move |mode| {
        u(true, &|s| match current_project_index(s) {
            Some(i) => {
                s.data.projects[i].map = mode == "map";
                s.data.projects[i].mode = if matches!(mode.as_str(), "board" | "table") { mode.to_string() } else { String::new() };
            }
            None => s.table = mode == "table",
        })
    });
    let u = update.clone();
    ui.on_board_move(move |i, col| {
        u(true, &|s| {
            let Some(id) = s.data.tasks.get(i as usize).map(|t| t.id) else { return };
            s.data.set_done(id, col == 2);
            // Uma recorrente concluída já voltou para a primeira coluna.
            s.data.tasks[i as usize].doing = col == 1;
        })
    });
    let map_create = {
        let u = update.clone();
        move |f: &dyn Fn(&mut State) -> Option<u64>| -> i32 {
            let new = Cell::new(0);
            u(true, &|s| new.set(f(s).unwrap_or(0)));
            new.get() as i32
        }
    };
    let map_create = Rc::new(map_create);
    let top_level = |s: &mut State| -> Option<u64> {
        let name = s.data.projects[current_project_index(s)?].name.clone();
        let id = s.data.push_task(Stored { project: name.clone(), ..Default::default() });
        s.data.touch(&name);
        Some(id)
    };
    let mc = map_create.clone();
    ui.on_map_add_child(move |id| {
        mc(&|s| if id == 0 { top_level(s) } else { s.data.add_child(id as u64, "") })
    });
    let mc = map_create.clone();
    ui.on_map_add_sibling(move |id| {
        mc(&|s| if id == 0 { top_level(s) } else { s.data.add_sibling(id as u64, "") })
    });
    let mc = map_create.clone();
    ui.on_map_add_at(move |x, y| {
        mc(&|s| {
            let id = top_level(s)?;
            let name = s.data.projects[current_project_index(s)?].name.clone();
            let node = map::layout(&s.data, &name).nodes.into_iter().find(|n| n.id == id)?;
            let i = s.data.task_index(id)?;
            s.data.tasks[i].offset = Some([x - node.x, y - (node.y + node.h / 2.0)]);
            Some(id)
        })
    });
    let u = update.clone();
    ui.on_map_rename(move |id, title| {
        u(true, &|s| {
            let title = title.trim();
            if id == 0 {
                if let Some(i) = current_project_index(s) {
                    s.data.rename_project(i, title);
                }
            } else if let Some(i) = s.data.task_index(id as u64) {
                s.data.tasks[i].title = title.to_string();
                s.data.touch_task(i);
            }
        })
    });
    let (u, sn) = (update.clone(), snack.clone());
    ui.on_map_delete(move |id| {
        u(true, &|s| {
            if let Some(i) = s.data.task_index(id as u64) {
                s.data.touch_task(i);
                s.data.delete_task(id as u64);
            }
        });
        sn("snack.deleted");
    });
    let tg = toggle.clone();
    ui.on_map_toggle(move |id| tg(id as u64));
    let u = update.clone();
    ui.on_map_collapse(move |id| {
        u(true, &|s| {
            if let Some(i) = s.data.task_index(id as u64) {
                s.data.tasks[i].collapsed = !s.data.tasks[i].collapsed;
            }
        })
    });
    let u = update.clone();
    ui.on_map_drag_start(move |id| u(false, &|s| s.map_drag = Some(id as u64)));
    let u = update.clone();
    ui.on_map_drop(move |id, dx, dy, px, py| {
        u(true, &|s| {
            s.map_drag = None;
            let Some(i) = s.data.task_index(id as u64) else { return };
            let Some(pi) = current_project_index(s) else { return };
            let name = s.data.projects[pi].name.clone();
            let target = map::layout(&s.data, &name).node_at(px, py).filter(|t| *t != id as u64);
            let moved = match target {
                Some(0) => s.data.set_parent(id as u64, None),
                Some(t) => s.data.set_parent(id as u64, Some(t)),
                None => false,
            };
            if !moved {
                let i = s.data.task_index(id as u64).unwrap_or(i);
                let [ox, oy] = s.data.tasks[i].offset.unwrap_or([0.0, 0.0]);
                s.data.tasks[i].offset = Some([ox + dx, oy + dy]);
            }
            s.data.touch(&name);
        })
    });
    let u = update.clone();
    ui.on_map_reset(move || {
        u(true, &|s| {
            if let Some(i) = current_project_index(s) {
                let name = s.data.projects[i].name.clone();
                for t in s.data.tasks.iter_mut().filter(|t| t.project == name) {
                    t.offset = None;
                }
            }
        })
    });
    let (u, weak) = (update.clone(), ui.as_weak());
    ui.on_map_open(move |id| {
        u(false, &|s| s.detail = Some(id as u64));
        if let Some(ui) = weak.upgrade() {
            ui.set_modal("detail".into());
        }
    });

    let (st, l, weak) = (state.clone(), lang.clone(), ui.as_weak());
    ui.on_search(move |q| {
        if let Some(ui) = weak.upgrade() {
            let no_project = l.get("search.no_project").cloned().unwrap_or_default();
            ui.set_search_results(ModelRc::new(VecModel::from(search(&st.borrow().data, &q, &no_project))));
        }
    });

    let u = update.clone();
    ui.on_select(move |view| u(false, &|s| s.view = view.to_string()));

    let u = update.clone();
    ui.on_set_status(move |st| u(false, &|s| s.status = st.to_string()));

    let u = update.clone();
    ui.on_cycle_sort(move || {
        u(false, &|s| {
            s.sort_desc = false;
            s.sort = match s.sort.as_str() {
                "created" => "date",
                "date" => "priority",
                "priority" => "alpha",
                _ => "created",
            }
            .into()
        })
    });
    let u = update.clone();
    ui.on_sort_by(move |key| {
        u(false, &|s| {
            s.sort_desc = s.sort == key.as_str() && !s.sort_desc;
            s.sort = key.to_string();
        })
    });

    let u = update.clone();
    ui.on_set_query(move |q| {
        u(true, &|s| {
            s.typing_now = true;
            match s.filter_index() {
                Some(i) => s.data.filters[i].query = q.to_string(),
                None => s.query = q.to_string(),
            }
        })
    });
    let u = update.clone();
    ui.on_save_filter(move |name| {
        u(true, &|s| {
            let name = name.trim();
            if name.is_empty() || s.query.trim().is_empty() {
                return;
            }
            s.data.filters.push(SavedFilter { name: name.into(), query: std::mem::take(&mut s.query) });
            s.view = format!("filter:{}", s.data.filters.len() - 1);
        })
    });
    let (u, sn) = (update.clone(), snack.clone());
    ui.on_delete_filter(move || {
        u(true, &|s| {
            if let Some(i) = s.filter_index() {
                s.data.filters.remove(i);
                s.view = "filters".into();
            }
        });
        sn("snack.deleted");
    });

    let u = update.clone();
    ui.on_toggle_folder(move |name| {
        u(false, &|s| match s.closed_folders.iter().position(|f| *f == name.as_str()) {
            Some(i) => {
                s.closed_folders.remove(i);
            }
            None => s.closed_folders.push(name.to_string()),
        })
    });
    let u = update.clone();
    ui.on_set_folder(move |idx, name| {
        u(true, &|s| {
            if let Some(p) = s.data.projects.get_mut(idx as usize) {
                p.folder = name.trim().to_string();
            }
        })
    });
    let u = update.clone();
    ui.on_use_template(move |idx, name| {
        u(true, &|s| {
            s.data.use_template(idx as usize, &name);
            s.view = format!("project:{}", s.data.projects.len() - 1);
        })
    });
    let u = update.clone();
    ui.on_set_auto(move |key, on| {
        u(true, &|s| match key.as_str() {
            "roll" => {
                s.data.auto.roll_overdue = on;
                if on {
                    s.data.roll_overdue(today());
                }
            }
            "children" => s.data.auto.finish_children = on,
            _ => s.data.auto.finish_parent = on,
        })
    });

    let u = update.clone();
    ui.on_cal_shift(move |n| {
        u(false, &|s| {
            let week = Days::new(7 * n.unsigned_abs() as u64);
            (s.cal_month, s.cal_day) = match n {
                0 => (today().with_day(1).unwrap(), today()),
                _ if s.cal_week => {
                    let day = if n > 0 { s.cal_day + week } else { s.cal_day - week };
                    (day.with_day(1).unwrap(), day)
                }
                n => {
                    let m = if n > 0 { s.cal_month + Months::new(n as u32) } else { s.cal_month - Months::new(n.unsigned_abs()) };
                    (m, m)
                }
            }
        })
    });
    let u = update.clone();
    ui.on_set_cal_week(move |on| u(false, &|s| s.cal_week = on));

    let u = update.clone();
    ui.on_cal_pick(move |iso| u(false, &|s| s.view = format!("day:{iso}")));

    let weekdays: Vec<SharedString> = lang
        .get("date.weekdays")
        .map(|w| w.split(" ").map(SharedString::from).collect())
        .unwrap_or_default();
    ui.set_cal_weekdays(ModelRc::new(VecModel::from(weekdays)));
    let u = update.clone();
    ui.on_add_project(move |name| u(true, &|s| s.data.add_project(&name)));

    let (u, st, l, weak, sn) = (update.clone(), state.clone(), lang.clone(), ui.as_weak(), snack.clone());
    ui.on_project_action(move |action, idx| {
        let i = idx as usize;
        if action == "rename" || action == "folder" {
            let value = st.borrow().data.projects.get(i).map(|p| if action == "folder" { p.folder.clone() } else { p.name.clone() }).unwrap_or_default();
            if let Some(ui) = weak.upgrade() {
                ui.set_rename_idx(idx);
                ui.set_rename_name(value.into());
                ui.set_modal(action);
            }
            return;
        }
        let model_suffix = views::text(&l, "project.template_suffix");
        let suffix = l.get("project.copy_suffix").cloned().unwrap_or_default();
        u(true, &|s| match action.as_str() {
            "duplicate" => s.data.duplicate_project(i, &suffix),
            "template" => s.data.save_template(i, &model_suffix),
            "unrecent" => {
                if let Some(p) = s.data.projects.get_mut(i) {
                    p.in_recents = false;
                }
            }
            "trash" => {
                s.data.set_trashed(i, true);
                if s.view == format!("project:{i}") {
                    s.view = "today".into();
                }
            }
            _ => {}
        });
        match action.as_str() {
            "template" => sn("snack.template"),
            "trash" => sn("snack.trashed"),
            _ => {}
        }
    });

    let u = update.clone();
    ui.on_project_rename(move |idx, name| u(true, &|s| s.data.rename_project(idx as usize, &name)));

    let u = update.clone();
    ui.on_trash_restore(move |idx| u(true, &|s| s.data.set_trashed(idx as usize, false)));

    let (u, sn) = (update.clone(), snack.clone());
    ui.on_trash_delete(move |idx| {
        u(true, &|s| {
            s.data.delete_project(idx as usize);
            if s.view.starts_with("project:") {
                s.view = "today".into();
            }
        });
        sn("snack.deleted");
    });
    {
        let c = config.borrow();
        ui.set_lang(lang_code.into());
        ui.set_api_key(c.api_key.as_str().into());
        ui.set_provider(if c.provider.is_empty() { "anthropic" } else { c.provider.as_str() }.into());
        ui.set_openrouter_key(c.openrouter_key.as_str().into());
        ui.set_openrouter_model(c.openrouter_model.as_str().into());
        ui.set_data_path(data_dir().display().to_string().into());
    }
    let save_config = {
        let cfg = config.clone();
        move |f: &dyn Fn(&mut Config)| {
            f(&mut cfg.borrow_mut());
            write_json(&data_dir().join("config.json"), &*cfg.borrow());
        }
    };
    let save_config = Rc::new(save_config);

    let (sc, weak) = (save_config.clone(), ui.as_weak());
    ui.on_set_lang(move |code| {
        sc(&|c| c.lang = code.to_string());
        if let Some(ui) = weak.upgrade() {
            ui.set_lang(code);
        }
    });
    let (sc, weak) = (save_config.clone(), ui.as_weak());
    ui.on_set_provider(move |p| {
        sc(&|c| c.provider = p.to_string());
        if let Some(ui) = weak.upgrade() {
            ui.set_provider(p);
        }
    });
    let sc = save_config.clone();
    ui.on_set_api_key(move |key| sc(&|c| c.api_key = key.trim().to_string()));
    let sc = save_config.clone();
    ui.on_set_openrouter_key(move |key| sc(&|c| c.openrouter_key = key.trim().to_string()));
    let sc = save_config.clone();
    ui.on_set_openrouter_model(move |m| sc(&|c| c.openrouter_model = m.trim().to_string()));

    ui.on_open_data_folder(|| open_folder(&data_dir()));
    {
        let c = config.borrow();
        ui.set_dark(c.theme != "light");
        let (color, hex) = parse_hex(&c.accent).unwrap_or_else(|| parse_hex(DEFAULT_ACCENT).unwrap());
        ui.set_accent(color);
        ui.set_accent_hex(hex.into());
        ui.set_ui_scale(if [90, 100, 120].contains(&(c.ui_scale as i32)) { c.ui_scale as i32 } else { 100 });
    }
    let (sc, weak) = (save_config.clone(), ui.as_weak());
    ui.on_set_dark(move |dark| {
        sc(&|c| c.theme = if dark { "dark" } else { "light" }.into());
        if let Some(ui) = weak.upgrade() {
            ui.set_dark(dark);
        }
    });
    let (sc, weak) = (save_config.clone(), ui.as_weak());
    ui.on_set_accent(move |text| {
        let Some((color, hex)) = parse_hex(&text) else { return };
        sc(&|c| c.accent = hex.clone());
        if let Some(ui) = weak.upgrade() {
            ui.set_accent(color);
            ui.set_accent_hex(hex.as_str().into());
        }
    });
    let (sc, weak) = (save_config.clone(), ui.as_weak());
    ui.on_set_scale(move |pct| {
        let pct = if [90, 100, 120].contains(&pct) { pct as u16 } else { 100 };
        sc(&|c| c.ui_scale = pct);
        if let Some(ui) = weak.upgrade() {
            ui.set_ui_scale(pct as i32);
        }
    });
    let refresh_quota: Rc<dyn Fn()> = {
        let (cfg, l, weak) = (config.clone(), lang.clone(), ui.as_weak());
        Rc::new(move || {
            let enabled: Vec<(&str, &str)> = PROVIDERS
                .iter()
                .filter(|p| cfg.borrow().quota.iter().any(|q| q == p.id))
                .map(|p| (p.id, p.name))
                .collect();
            let (l, weak) = (l.clone(), weak.clone());
            std::thread::spawn(move || {
                let home = home_dir().unwrap_or_default();
                let cache = data_dir().join("quota-cache.json");
                let results: Vec<_> = enabled.iter().map(|(id, name)| (*name, quota::fetch_cached(id, &home, &cache))).collect();
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    let rows: Vec<QuotaStatus> = results.into_iter().map(|(n, r)| quota_status(n, r, &l)).collect();
                    ui.set_quota_status(ModelRc::new(VecModel::from(rows)));
                });
            });
        })
    };
    refresh_quota();
    let quota_timer = slint::Timer::default();
    let rq = refresh_quota.clone();
    quota_timer.start(slint::TimerMode::Repeated, Duration::from_secs(300), move || rq());
    let detected: Rc<RefCell<Vec<&str>>> = Rc::default();
    ui.set_quota(ModelRc::new(VecModel::from(quota_rows(&config.borrow(), &[]))));

    let (cfg, sc, det, weak, rq) = (config.clone(), save_config.clone(), detected.clone(), ui.as_weak(), refresh_quota.clone());
    ui.on_toggle_quota(move |id| {
        sc(&|c| match c.quota.iter().position(|q| *q == id.as_str()) {
            Some(i) => {
                c.quota.remove(i);
            }
            None => c.quota.push(id.to_string()),
        });
        if let Some(ui) = weak.upgrade() {
            sync(&ui.get_quota(), quota_rows(&cfg.borrow(), &det.borrow()));
        }
        rq();
    });

    let (cfg, sc, det, l, weak, rq) = (config.clone(), save_config.clone(), detected.clone(), lang.clone(), ui.as_weak(), refresh_quota.clone());
    ui.on_detect_quota(move || {
        let home = home_dir().unwrap_or_default();
        let path = env::var_os("PATH").unwrap_or_default();
        let found: Vec<&str> = PROVIDERS.iter().filter(|p| detect(p, &home, &path)).map(|p| p.id).collect();
        sc(&|c| {
            for id in &found {
                if !c.quota.iter().any(|q| q == id) {
                    c.quota.push(id.to_string());
                }
            }
        });
        let count = found.len();
        *det.borrow_mut() = found;
        if let Some(ui) = weak.upgrade() {
            sync(&ui.get_quota(), quota_rows(&cfg.borrow(), &det.borrow()));
            let label = l.get("settings.detect_found").cloned().unwrap_or_default();
            ui.set_detect_status(format!("{count} {label}").into());
        }
        rq();
    });
    let pending_drag: Rc<Cell<Option<(f32, f32)>>> = Rc::default();
    let (weak, pending) = (ui.as_weak(), pending_drag.clone());
    ui.on_win_drag(move |x, y| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.window().is_maximized() {
            pending.set(Some((x, y)));
        } else {
            ui.window().with_winit_window(|w| w.drag_window());
        }
    });
    let (weak, pending) = (ui.as_weak(), pending_drag.clone());
    ui.on_win_drag_move(move |x, y| {
        let Some((sx, sy)) = pending.get() else { return };
        if (x - sx).abs() + (y - sy).abs() < 4.0 {
            return;
        }
        pending.set(None);
        let Some(ui) = weak.upgrade() else { return };
        let window = ui.window();
        let scale = window.scale_factor() as f64;
        let origin = window.position();
        let cursor = (origin.x as f64 + x as f64 * scale, origin.y as f64 + y as f64 * scale);
        let ratio = x as f64 * scale / window.size().width as f64;
        let grab_y = y as f64 * scale;
        window.set_maximized(false);
        let weak = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(60), move || {
            let Some(ui) = weak.upgrade() else { return };
            let width = ui.window().size().width as f64;
            let (left, top) = (cursor.0 - ratio * width, cursor.1 - grab_y);
            ui.window().set_position(slint::PhysicalPosition::new(left as i32, top as i32));
            ui.window().with_winit_window(|w| w.drag_window());
        });
    });
    let weak = ui.as_weak();
    ui.on_win_minimize(move || {
        if let Some(ui) = weak.upgrade() {
            ui.window().set_minimized(true);
        }
    });
    let weak = ui.as_weak();
    ui.on_win_maximize(move || {
        if let Some(ui) = weak.upgrade() {
            let w = ui.window();
            w.set_maximized(!w.is_maximized());
        }
    });
    let weak = ui.as_weak();
    ui.on_win_close(move || {
        if let Some(ui) = weak.upgrade() {
            let _ = ui.hide();
        }
    });
    let tray = Tray::new()?;
    let l = lang.clone();
    tray.global::<Lang>().on_t(move |key| l.get(key.as_str()).map(|s| s.into()).unwrap_or(key));
    let weak = ui.as_weak();
    tray.on_open(move || {
        if let Some(ui) = weak.upgrade() {
            show_window(&ui);
        }
    });
    tray.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
    let weak = ui.as_weak();
    ui.on_win_resize(move |dir| {
        let dir = match dir.as_str() {
            "n" => ResizeDirection::North,
            "s" => ResizeDirection::South,
            "e" => ResizeDirection::East,
            "w" => ResizeDirection::West,
            "ne" => ResizeDirection::NorthEast,
            "nw" => ResizeDirection::NorthWest,
            "se" => ResizeDirection::SouthEast,
            _ => ResizeDirection::SouthWest,
        };
        if let Some(ui) = weak.upgrade() {
            ui.window().with_winit_window(|w| w.drag_resize_window(dir));
        }
    });

    ui.set_chat(ModelRc::new(VecModel::<ChatMsg>::default()));
    let claude_session: Arc<std::sync::Mutex<Option<String>>> = Arc::default();
    let current_cancel: Rc<RefCell<Option<Arc<chat::Cancel>>>> = Rc::default();
    let cc = current_cancel.clone();
    ui.on_chat_stop(move || {
        if let Some(c) = cc.borrow().as_ref() {
            c.cancel();
        }
    });

    let (l, st, cfg, sess, cc) = (lang.clone(), state.clone(), config.clone(), claude_session.clone(), current_cancel.clone());
    let weak = ui.as_weak();
    ui.on_chat_send(move |text| {
        let Some(ui) = weak.upgrade() else { return };
        let chat = ui.get_chat();
        let model = chat.as_any().downcast_ref::<VecModel<ChatMsg>>().unwrap();
        let mut history = chat::history(model);
        model.push(ChatMsg { user: true, text: text.clone(), error: false });
        model.push(ChatMsg { user: false, text: "".into(), error: false });
        let prompt = format!("<tarefas>\n{}</tarefas>\n\n{}", chat::tasks_snapshot(&st.borrow().data), text);
        let t = |k: &str| l.get(k).cloned().unwrap_or_default();
        let cancel = Arc::new(chat::Cancel::default());
        *cc.borrow_mut() = Some(cancel.clone());
        let cancelled_note = t("chat.cancelled");
        if cfg.borrow().provider == "claude-code" {
            let Some(exe) = chat::find_claude() else {
                return chat::fail(&ui, &l, "chat.no_claude".into());
            };
            let dir = data_dir();
            let mcp_config = dir.join("claude-mcp.json");
            let url = ui.get_mcp_url().to_string();
            let servers = if url.is_empty() { json!({}) } else { json!({ "to-dolis": { "type": "http", "url": url } }) };
            write_json(&mcp_config, &json!({ "mcpServers": servers }));
            let system_file = dir.join("claude-system.txt");
            let _ = fs::write(&system_file, format!("{}\n\n{}\n\n{}", t("chat.system"), t("chat.system_tools"), t("chat.rule")));
            let session = sess.lock().unwrap().clone();

            ui.set_chat_busy(true);
            let (weak, l, sess) = (ui.as_weak(), l.clone(), sess.clone());
            std::thread::spawn(move || {
                let result = chat::claude_code(&exe, &mcp_config, &system_file, session.as_deref(), &prompt, &append_to(&weak), &cancel);
                if let Ok(Some(id)) = &result {
                    *sess.lock().unwrap() = Some(id.clone());
                }
                let stopped = cancel.is_cancelled();
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if let Err(e) = result {
                        chat::fail(&ui, &l, e);
                    } else if stopped {
                        chat::mark_cancelled(&ui, &cancelled_note);
                    }
                    ui.set_chat_busy(false);
                });
            });
            return;
        }
        let backend = api_backend(&cfg.borrow());
        let Some(backend) = backend else {
            return chat::fail(&ui, &l, "chat.no_key".into());
        };
        history.push(json!({ "role": "user", "content": prompt }));
        let system = format!("{}\n\n{}", t("chat.system"), t("chat.rule"));

        ui.set_chat_busy(true);
        let (weak, l) = (ui.as_weak(), l.clone());
        std::thread::spawn(move || {
            let result = chat::stream(&backend, &system, history, &append_to(&weak), &cancel);
            let stopped = cancel.is_cancelled();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if let Err(e) = result {
                    chat::fail(&ui, &l, e);
                } else if stopped {
                    chat::mark_cancelled(&ui, &cancelled_note);
                }
                ui.set_chat_busy(false);
            });
        });
    });

    let (weak, sess) = (ui.as_weak(), claude_session.clone());
    ui.on_chat_clear(move || {
        if let Some(ui) = weak.upgrade() {
            if !ui.get_chat_busy() {
                ui.set_chat(ModelRc::new(VecModel::<ChatMsg>::default()));
                *sess.lock().unwrap() = None;
            }
        }
    });
    let (cfg, st, l, weak) = (config.clone(), state.clone(), lang.clone(), ui.as_weak());
    ui.on_ai_lines(move |text, break_down| {
        let Some(ui) = weak.upgrade() else { return };
        let s = st.borrow();
        let task = s.detail.filter(|_| break_down).and_then(|id| s.data.task_index(id)).map(|i| &s.data.tasks[i]);
        let prompt = match task {
            Some(t) => {
                let subs: Vec<&str> = s.data.children(t.id).into_iter().map(|c| s.data.tasks[c].title.as_str()).collect();
                format!("<tarefa>{}</tarefa>\n<notas>{}</notas>\n<ja_existem>{}</ja_existem>", t.title, t.notes, subs.join("; "))
            }
            None if text.trim().is_empty() => return,
            None => format!("<texto>\n{text}\n</texto>"),
        };
        let projects: Vec<&str> = s.data.projects.iter().filter(|p| p.active()).map(|p| p.name.as_str()).collect();
        let system = format!(
            "{}\n\n{}\n\nHoje / today: {}. Projetos / projects: {}",
            views::text(&l, if break_down { "ai.break_system" } else { "ai.extract_system" }),
            views::text(&l, "ai.format"),
            now().format("%Y-%m-%d (%A)"),
            projects.join(", "),
        );
        let (claude, backend) = (cfg.borrow().provider == "claude-code", api_backend(&cfg.borrow()));
        ui.set_ai_error("".into());
        ui.set_ai_busy(true);
        let (weak, l) = (weak.clone(), l.clone());
        std::thread::spawn(move || {
            let result = ask_ai(claude, backend, &system, &prompt);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_ai_busy(false);
                match result {
                    Ok(lines) if !lines.trim().is_empty() => ui.set_ai_result(lines.into()),
                    Ok(_) => ui.set_ai_error(views::text(&l, "ai.nothing").into()),
                    Err(e) => ui.set_ai_error(l.get(&e).cloned().unwrap_or(e).into()),
                }
            });
        });
    });
    let (u, sn) = (update.clone(), snack.clone());
    ui.on_create_lines(move |lines, as_children| {
        u(true, &|s| {
            let parent = s.detail.filter(|_| as_children);
            let project = current_project_index(s).map(|i| s.data.projects[i].name.clone()).unwrap_or_default();
            views::create_lines(&mut s.data, &lines, &project, parent, now(), s.mdy);
        });
        sn("snack.created");
    });

    let capture = QuickWindow::new()?;
    let l = lang.clone();
    capture.global::<Lang>().on_t(move |key| l.get(key.as_str()).map(|s| s.into()).unwrap_or(key));
    let (st, l) = (state.clone(), lang.clone());
    capture.on_preview(move |text| {
        let s = st.borrow();
        views::preview(&s.parse(&text), &l, s.mdy).into()
    });
    let (u, weak) = (update.clone(), capture.as_weak());
    capture.on_add(move |text| {
        u(true, &|s| {
            let q = s.parse(&text);
            let mut t = Stored { project: q.project.clone().unwrap_or_default(), ..Default::default() };
            q.apply(&mut t);
            let project = t.project.clone();
            s.data.push_task(t);
            s.data.touch(&project);
        });
        if let Some(w) = weak.upgrade() {
            let _ = w.hide();
        }
    });
    let weak = capture.as_weak();
    capture.on_dismiss(move || {
        if let Some(w) = weak.upgrade() {
            let _ = w.hide();
        }
    });
    let (main_ui, weak) = (ui.as_weak(), capture.as_weak());
    capture.on_open(move || {
        let (Some(ui), Some(w)) = (main_ui.upgrade(), weak.upgrade()) else { return };
        if w.window().is_visible() {
            let _ = w.hide();
            return;
        }
        w.set_dark(ui.get_dark());
        w.set_accent(ui.get_accent());
        w.set_ui_scale(ui.get_ui_scale());
        w.set_text("".into());
        show_capture(&w);
        w.invoke_start();
    });
    let weak = capture.as_weak();
    global_hotkey::GlobalHotKeyEvent::set_event_handler(Some(move |e: global_hotkey::GlobalHotKeyEvent| {
        if e.state() == global_hotkey::HotKeyState::Pressed {
            let _ = weak.upgrade_in_event_loop(|w| w.invoke_open());
        }
    }));
    let hotkeys = global_hotkey::GlobalHotKeyManager::new().ok();
    let registered: RefCell<Option<global_hotkey::hotkey::HotKey>> = RefCell::default();
    let bind_hotkey = {
        let (weak, l) = (ui.as_weak(), lang.clone());
        move |keys: &str| {
            let old = registered.take();
            if let (Some(m), Some(old)) = (&hotkeys, old) {
                let _ = m.unregister(old);
            }
            let error = if keys == "off" {
                String::new()
            } else {
                match (&hotkeys, keys.parse::<global_hotkey::hotkey::HotKey>()) {
                    (Some(m), Ok(k)) if m.register(k).is_ok() => {
                        registered.replace(Some(k));
                        String::new()
                    }
                    (_, Err(_)) => views::text(&l, "settings.hotkey_invalid"),
                    _ => views::text(&l, "settings.hotkey_busy"),
                }
            };
            if let Some(ui) = weak.upgrade() {
                ui.set_hotkey(if keys == "off" { "" } else { keys }.into());
                ui.set_hotkey_error(error.into());
            }
        }
    };
    bind_hotkey(config.borrow().hotkey());
    let sc = save_config.clone();
    ui.on_set_hotkey(move |keys| {
        let keys = if keys.trim().is_empty() { "off" } else { keys.trim() };
        sc(&|c| c.hotkey = keys.to_string());
        bind_hotkey(keys);
    });

    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let on = autostart::refresh();
        let _ = weak.upgrade_in_event_loop(move |ui| ui.set_autostart(on));
    });
    let (l, weak) = (lang.clone(), ui.as_weak());
    ui.on_set_autostart(move |on| {
        let Some(ui) = weak.upgrade() else { return };
        let error = autostart::set(on).err().map(|e| format!("{} ({e})", views::text(&l, "settings.autostart_error")));
        ui.set_autostart_error(error.unwrap_or_default().into());
        ui.set_autostart(autostart::enabled());
    });

    ui.set_tasks_folder(config.borrow().tasks_folder.as_str().into());
    let (sc, st, u, l, weak) = (save_config.clone(), state.clone(), update.clone(), lang.clone(), ui.as_weak());
    ui.on_set_tasks_folder(move |folder| {
        let Some(ui) = weak.upgrade() else { return };
        let folder = folder.trim().trim_matches('"').to_string();
        if !folder.is_empty() && !Path::new(&folder).is_dir() {
            ui.set_folder_status(views::text(&l, "settings.folder_missing").into());
            return;
        }
        sc(&|c| c.tasks_folder = folder.clone());
        {
            let mut s = st.borrow_mut();
            let path = if folder.is_empty() { data_dir() } else { PathBuf::from(&folder) }.join("tasks.json");
            // Já tem tarefas lá (outro computador): usa as de lá. Senão, leva as daqui.
            let found = path.is_file();
            s.store = Store::new(path);
            if found {
                s.data = s.store.load();
                s.undo.clear();
                s.redo.clear();
            } else {
                s.save();
            }
            ui.set_folder_status(views::text(&l, if found { "settings.folder_loaded" } else { "settings.folder_moved" }).into());
        }
        ui.set_tasks_folder(folder.as_str().into());
        u(false, &|_| {});
    });

    let (st, l, weak) = (state.clone(), lang.clone(), ui.as_weak());
    ui.on_ics_export(move || {
        let Some(ui) = weak.upgrade() else { return };
        let path = data_dir().join("to-dolis.ics");
        match fs::write(&path, ics::export(&st.borrow().data)) {
            Ok(()) => {
                ui.set_ics_status(views::text(&l, "settings.ics_exported").replace("{path}", &path.display().to_string()).into());
                open_folder(&data_dir());
            }
            Err(e) => ui.set_ics_status(e.to_string().into()),
        }
    });
    let (u, l, weak) = (update.clone(), lang.clone(), ui.as_weak());
    ui.on_ics_import(move |path| {
        let Some(ui) = weak.upgrade() else { return };
        let path = PathBuf::from(path.trim().trim_matches('"'));
        match fs::read(&path) {
            Ok(raw) => {
                let project = path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let found = ics::import(&String::from_utf8_lossy(&raw), &project, today());
                let count = Cell::new(0);
                u(true, &|s| {
                    // Reimportar o mesmo arquivo só acrescenta o que ainda não existe.
                    for t in &found {
                        if !s.data.tasks.iter().any(|x| x.project == project && x.title == t.title && (x.due == t.due || !t.repeat.is_empty())) {
                            s.data.add_project(&project);
                            s.data.push_task(t.clone());
                            count.set(count.get() + 1);
                        }
                    }
                });
                ui.set_ics_status(views::text(&l, "settings.ics_imported").replace("{n}", &count.get().to_string()).into());
            }
            Err(e) => ui.set_ics_status(e.to_string().into()),
        }
    });

    notify::setup(&data_dir());
    let tick = {
        let (st, u, l, weak, main_ui) = (state.clone(), update.clone(), lang.clone(), ui.as_weak(), ui.as_weak());
        let last_day = Cell::new(None);
        let last_minute = Cell::new(String::new());
        move || {
            let now = now();
            let mut redraw = false;
            let mut alerts = Vec::new();
            {
                let mut s = st.borrow_mut();
                if let Some(data) = s.store.changed() {
                    let old = std::mem::replace(&mut s.data, data);
                    s.undo.push(old);
                    s.redo.clear();
                    s.typing = None;
                    s.fix_view();
                    redraw = true;
                }
                let mut dirty = s.save_failed;
                if last_day.replace(Some(now.date())) != Some(now.date()) {
                    redraw = true;
                    dirty |= s.data.auto.roll_overdue && s.data.roll_overdue(now.date());
                }
                for i in 0..s.data.tasks.len() {
                    let t = &s.data.tasks[i];
                    let Some(key) = t.pending_reminder(now).filter(|_| !s.data.is_hidden(t)) else { continue };
                    alerts.push((t.id, t.title.clone(), due_label(t, now.date(), &l)));
                    s.data.tasks[i].reminded = key;
                    dirty = true;
                }
                if dirty {
                    s.save();
                }
                redraw |= dirty;
            }
            // De minuto em minuto as tarefas com hora podem passar a atrasadas.
            let minute = now.format("%H:%M").to_string();
            redraw |= last_minute.replace(minute.clone()) != minute;
            // Muitos de uma vez (app ficou fechado): um aviso só.
            if alerts.len() > 3 {
                alerts = vec![(0, views::text(&l, "remind.many").replace("{n}", &alerts.len().to_string()), String::new())];
            }
            for (id, title, when) in alerts {
                let weak = weak.clone();
                let open = move || {
                    let _ = weak.upgrade_in_event_loop(move |ui| {
                        show_window(&ui);
                        if id > 0 {
                            ui.invoke_map_open(id as i32);
                        }
                    });
                };
                if let Err(e) = notify::show(&title, &when, open) {
                    eprintln!("notificação: {e}");
                    if let Some(ui) = main_ui.upgrade() {
                        ui.set_snack_undo(false);
                        ui.set_snack(format!("{title}  {when}").into());
                    }
                }
            }
            if redraw {
                u(false, &|_| {});
            }
        }
    };
    tick();
    let tick_timer = slint::Timer::default();
    tick_timer.start(slint::TimerMode::Repeated, Duration::from_secs(5), tick);

    let (st, u, weak) = (state.clone(), update.clone(), ui.as_weak());
    MCP_HANDLER.with(|h| {
        *h.borrow_mut() = Some(Box::new(move |msg: &serde_json::Value| {
            let resp = {
                let mut s = st.borrow_mut();
                let before = s.data.clone();
                let (resp, changed) = mcp::handle(msg, &mut s.data);
                if changed && s.commit(before) {
                    if let Some(ui) = weak.upgrade() {
                        ui.set_snack("".into());
                    }
                }
                resp
            };
            u(false, &|_| {});
            resp
        }))
    });
    let url = format!("http://127.0.0.1:{port}/mcp");
    let weak = ui.as_weak();
    let show = move || {
        let _ = weak.upgrade_in_event_loop(|ui| show_window(&ui));
    };
    match mcp::serve(port, Box::new(dispatch_on_ui_thread), Box::new(show)) {
        Ok(()) => {
            ui.set_mcp_url(url.as_str().into());
            ui.set_mcp_clients(ModelRc::new(VecModel::from(mcp_clients(&url, &lang))));
        }
        Err(e) => ui.set_mcp_error(format!("{url}: {e}").into()),
    }

    update(false, &|_| {});
    ui.window().set_maximized(true);
    if !env::args().any(|a| a == autostart::TRAY_ARG) {
        ui.show()?;
    }
    slint::run_event_loop()?;
    drop((tray, tick_timer, capture));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_langs_have_same_keys() {
        let keys = |src: &str| {
            let mut k: Vec<String> = serde_json::from_str::<HashMap<String, String>>(src).unwrap().into_keys().collect();
            k.sort();
            k
        };
        let base = keys(LANGS[0].1);
        for (code, src) in &LANGS[1..] {
            assert_eq!(keys(src), base, "chaves de {code} diferem de {}", LANGS[0].0);
        }
    }

    #[test]
    fn detects_by_dir_bin_and_extension() {
        let root = env::temp_dir().join(format!("to-dolis-detect-{}", std::process::id()));
        let (home, bin) = (root.join("home"), root.join("bin"));
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::create_dir_all(home.join(".gemini/antigravity-cli")).unwrap();
        fs::create_dir_all(home.join(".vscode/extensions/github.copilot-1.2.3")).unwrap();
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("codex.cmd"), "").unwrap();
        let path = env::join_paths([&bin]).unwrap();

        let found: Vec<&str> = PROVIDERS.iter().filter(|p| detect(p, &home, &path)).map(|p| p.id).collect();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(found, ["claude", "codex", "antigravity", "copilot"]);
    }

    fn task(title: &str, project: &str, due: Option<&str>) -> Stored {
        Stored { title: title.into(), project: project.into(), due: due.map(String::from), ..Default::default() }
    }

    #[test]
    fn calendar_grid() {
        let d = "2026-12-21";
        let data = Data { tasks: vec![task("a", "", Some(d)), task("b", "", Some(d)), task("c", "", Some(d)), task("d", "", Some(d))], ..Default::default() };
        let month = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let days = calendar_days(month, &data, today);
        assert_eq!(days.len(), 42);
        assert_eq!((days[0].day, days[0].in_month), (30, false));
        assert_eq!((days[1].day, days[1].in_month), (1, true));
        let d21 = days.iter().find(|d| d.iso == "2026-12-21").unwrap();
        assert!(d21.today);
        assert_eq!((d21.tasks.row_count(), d21.more), (3, 1));
    }

    #[test]
    fn search_groups_by_project_and_skips_trash() {
        let mut data = Data {
            tasks: vec![task("Comprar pão", "", None), task("Pão de queijo", "Casa", None), task("Pão velho", "Lixo", None)],
            ..Default::default()
        };
        data.add_project("Casa");
        data.add_project("Lixo");
        data.set_trashed(1, true);

        let groups = search(&data, "PÃO", "Sem projeto");
        let names: Vec<String> = groups.iter().map(|g| g.project.to_string()).collect();
        assert_eq!(names, ["Sem projeto", "Casa"]);
        assert_eq!(groups[1].tasks.row_data(0).unwrap().id, 1);
    }

    #[test]
    fn meta_line() {
        let lang: HashMap<String, String> = serde_json::from_str(LANGS[0].1).unwrap();
        let mut t = task("x", "Casa", None);
        t.id = 99;
        t.notes = "algo".into();
        let mut data = Data { tasks: vec![t], ..Default::default() };
        let a = data.add_child(99, "a").unwrap();
        data.add_child(99, "b").unwrap();
        let ai = data.task_index(a).unwrap();
        data.tasks[ai].done = true;
        assert_eq!(task_meta(&data, &data.tasks[0], true, today(), &lang), "# Casa   □ 1/2   ≡");
        assert_eq!(task_meta(&data, &data.tasks[0], false, today(), &lang), "□ 1/2   ≡");
    }

    #[test]
    fn undo_and_redo() {
        let dir = env::temp_dir().join(format!("to-dolis-undo-{}", std::process::id()));
        let mut s = State::new(Store::new(dir.join("tasks.json")), false);
        let edit = |s: &mut State, title: &str, typing: bool| {
            let before = s.data.clone();
            s.typing_now = typing;
            s.data.tasks[0].title = title.into();
            s.commit(before);
        };
        let before = s.data.clone();
        s.data.push_task(task("a", "", None));
        s.commit(before);
        // Letras seguidas são um passo só.
        for t in ["ab", "abc", "abcd"] {
            edit(&mut s, t, true);
        }
        edit(&mut s, "outro", false);
        s.step(true);
        assert_eq!(s.data.tasks[0].title, "abcd");
        s.step(true);
        assert_eq!(s.data.tasks[0].title, "a");
        s.step(false);
        assert_eq!(s.data.tasks[0].title, "abcd");

        // Letras que ainda não mudam nada não colam no passo anterior.
        edit(&mut s, "x", false);
        for t in ["x", "x", "xy"] {
            edit(&mut s, t, true);
        }
        s.step(true);
        assert_eq!(s.data.tasks[0].title, "x");
        // Digitar, outra ação, digitar: três passos.
        edit(&mut s, "x1", true);
        edit(&mut s, "x2", false);
        edit(&mut s, "x3", true);
        for want in ["x2", "x1", "x", "abcd"] {
            s.step(true);
            assert_eq!(s.data.tasks[0].title, want);
        }

        let before = s.data.clone();
        s.data.add_project("novo");
        s.view = "project:0".into();
        s.commit(before);
        s.step(true);
        assert_eq!(s.view, "today");
        let saved = data::load(&dir.join("tasks.json"));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(saved.tasks[0].title, "abcd");
    }

    /// Desenha as telas em arquivos, sem abrir janela:
    /// `TODOLIS_SHOTS=pasta cargo test screens -- --ignored`
    #[test]
    #[ignore]
    fn screens() {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        struct Headless(Rc<MinimalSoftwareWindow>);
        impl slint::platform::Platform for Headless {
            fn create_window_adapter(&self) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
                Ok(self.0.clone())
            }
        }
        let out = PathBuf::from(env::var("TODOLIS_SHOTS").expect("defina TODOLIS_SHOTS"));
        fs::create_dir_all(&out).unwrap();
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
        let ui = AppWindow::new().unwrap();
        let lang: HashMap<String, String> = serde_json::from_str(LANGS[0].1).unwrap();
        let l = lang.clone();
        ui.global::<Lang>().on_t(move |k| l.get(k.as_str()).map(|s| s.into()).unwrap_or(k));
        init_models(&ui);
        ui.set_cal_weekdays(ModelRc::new(VecModel::from(lang["date.weekdays"].split(' ').map(SharedString::from).collect::<Vec<_>>())));

        let mut s = State::new(Store::new(out.join("nada.json")), false);
        for (p, folder) in [("Casa", "Pessoal"), ("Viagem", "Pessoal"), ("Site novo", "Trabalho"), ("Leituras", "")] {
            s.data.add_project(p);
            s.data.projects.last_mut().unwrap().folder = folder.into();
        }
        let at = today().and_hms_opt(0, 1, 0).unwrap();
        let lines = "Revisar proposta hoje 9h por 1h30 #site novo !alta @cliente
Publicar página de preços hoje 14h por 1h até sexta #site novo !media
  escrever textos
  revisar no celular
Escolher ícones #site novo !baixa
Pagar luz hoje #casa !alta @contas
Regar plantas a cada 3 dias #casa
Treinar todo dia útil 7h por 45min @saude
Ligar para a Ana hoje 14h30 por 30min @cliente
Reservar hotel amanhã 10h por 1h #viagem
Comprar mala até sexta #viagem";
        views::create_lines(&mut s.data, lines, "", None, at, false);
        for (n, title) in ["Lavar o carro", "Enviar contrato", "Ler capítulo 3", "Backup", "Comprar café"].iter().enumerate() {
            for d in 0..=(n as u64) {
                let id = s.data.push_task(Stored { title: title.to_string(), project: "Leituras".into(), ..Default::default() });
                s.data.set_done_at(id, true, at - Days::new(d));
            }
        }
        let doing = s.data.tasks.iter().position(|t| t.title == "Publicar página de preços").unwrap();
        s.data.tasks[doing].doing = true;
        s.data.filters.push(SavedFilter { name: "Urgente".into(), query: "!alta hoje".into() });

        let shot = |name: &str| {
            let (w, h) = (1500u32, if name == "config" { 2300 } else { 900u32 });
            window.set_size(slint::PhysicalSize::new(w, h));
            for _ in 0..12 {
                slint::platform::update_timers_and_animations();
                std::thread::sleep(Duration::from_millis(30));
            }
            window.request_redraw();
            let mut buf = vec![slint::Rgb8Pixel::default(); (w * h) as usize];
            window.draw_if_needed(|r| {
                r.render(&mut buf, w as usize);
            });
            let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
            ppm.extend(buf.iter().flat_map(|p| [p.r, p.g, p.b]));
            fs::write(out.join(format!("{name}.ppm")), ppm).unwrap();
        };
        ui.show().unwrap();
        let project = "project:2";
        for (name, view, mode, modal) in [
            ("hoje", "today", "", ""),
            ("tabela", "today", "table", ""),
            ("quadro", project, "board", ""),
            ("lista", project, "", ""),
            ("mapa", project, "map", ""),
            ("semana", "calendar", "", ""),
            ("relatorios", "reports", "", ""),
            ("filtro", "filter:0", "", ""),
            ("filtros", "filters", "", ""),
            ("config", "settings", "", ""),
            ("detalhe", "today", "", "detail"),

            ("nova", "today", "", "new"),
            ("texto", "today", "", "lines"),
        ] {
            s.view = view.into();
            s.table = mode == "table";
            s.cal_week = true;
            s.data.projects[2].map = mode == "map";
            s.data.projects[2].mode = if mode == "board" { mode.into() } else { String::new() };
            s.detail = Some(s.data.tasks[doing].id);
            refresh(&ui, &s, &lang);
            ui.set_modal(modal.into());
            ui.set_snack(if name == "hoje" { "Excluído.".into() } else { "".into() });
            shot(name);
        }
    }

    #[test]
    fn hex_colors() {
        let (c, hex) = parse_hex("2f7cf6").unwrap();
        assert_eq!(hex, "#2F7CF6");
        assert_eq!((c.red(), c.green(), c.blue()), (0x2f, 0x7c, 0xf6));
        assert!(parse_hex("#12345").is_none() && parse_hex("#GGGGGG").is_none());
    }

    #[test]
    fn due_labels() {
        let lang: HashMap<String, String> = serde_json::from_str(LANGS[0].1).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd).unwrap();
        assert_eq!(fmt_due(today, today, &lang), "HOJE");
        assert_eq!(fmt_due(d(2026, 12, 22), today, &lang), "AMANHÃ");
        assert_eq!(fmt_due(d(2026, 12, 20), today, &lang), "ONTEM");
        assert_eq!(fmt_due(d(2026, 3, 5), today, &lang), "5 MAR");
        assert_eq!(fmt_due(d(2027, 1, 2), today, &lang), "2 JAN 2027");
    }
}
