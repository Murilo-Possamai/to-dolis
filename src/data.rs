
use crate::quick;
use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, env, fs, path::Path, path::PathBuf, time::SystemTime};
const RECENTS: usize = 4;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Sub {
    pub title: String,
    pub done: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Stored {
    #[serde(default)]
    pub id: u64,
    pub title: String,
    pub done: bool,
    #[serde(default)]
    pub project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub priority: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtasks: Vec<Sub>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub collapsed: bool,
    /// Hora "HH:MM"; só vale junto com `due`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    /// Duração em minutos.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub duration: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<String>,
    /// Regra de repetição (ver `quick::next_due`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repeat: String,
    /// Avisar quantos minutos antes da hora.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remind: Option<u32>,
    /// Horário do último lembrete mostrado: mudou a data, avisa de novo.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reminded: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// Coluna "fazendo" do quadro.
    #[serde(default, skip_serializing_if = "is_false")]
    pub doing: bool,
    /// Tarefa criada (em linguagem natural) quando esta é concluída.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub then: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero<T: Default + PartialEq>(n: &T) -> bool {
    *n == T::default()
}

impl Stored {
    pub fn due_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(self.due.as_deref()?, "%Y-%m-%d").ok()
    }

    pub fn deadline_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(self.deadline.as_deref()?, "%Y-%m-%d").ok()
    }

    pub fn due_at(&self) -> Option<NaiveDateTime> {
        let time = NaiveTime::parse_from_str(self.time.as_deref()?, "%H:%M").ok()?;
        Some(self.due_date()?.and_time(time))
    }

    /// Chave do lembrete que já deveria ter sido mostrado e ainda não foi.
    pub fn pending_reminder(&self, now: NaiveDateTime) -> Option<String> {
        let at = self.due_at()?;
        let before = self.remind?;
        let key = format!("{}-{before}", at.format("%Y-%m-%dT%H:%M"));
        (!self.done && self.reminded != key && now >= at - TimeDelta::minutes(before as i64)).then_some(key)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Done {
    pub id: u64,
    pub title: String,
    #[serde(default)]
    pub project: String,
    /// "AAAA-MM-DDTHH:MM"
    pub at: String,
}

impl Done {
    pub fn day(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(self.at.get(..10)?, "%Y-%m-%d").ok()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct SavedFilter {
    pub name: String,
    pub query: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Automations {
    /// Passa as atrasadas para hoje na virada do dia.
    #[serde(default)]
    pub roll_overdue: bool,
    /// Concluir a mãe conclui as filhas.
    #[serde(default)]
    pub finish_children: bool,
    /// Concluir a última filha conclui a mãe.
    #[serde(default)]
    pub finish_parent: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(from = "ProjectRepr")]
pub struct Project {
    pub name: String,
    pub updated: i64,
    pub in_recents: bool,
    pub trashed: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub map: bool,
    /// "", "board" ou "table"; o mapa continua em `map`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mode: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub template: bool,
}

impl Project {
    pub fn new(name: &str) -> Project {
        Project { name: name.into(), updated: 0, in_recents: true, trashed: false, map: false, mode: String::new(), folder: String::new(), template: false }
    }

    pub fn active(&self) -> bool {
        !self.trashed && !self.template
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ProjectRepr {
    Name(String),
    Full {
        name: String,
        #[serde(default)]
        updated: i64,
        #[serde(default = "yes")]
        in_recents: bool,
        #[serde(default)]
        trashed: bool,
        #[serde(default)]
        map: bool,
        #[serde(default)]
        mode: String,
        #[serde(default)]
        folder: String,
        #[serde(default)]
        template: bool,
    },
}

fn yes() -> bool {
    true
}

impl From<ProjectRepr> for Project {
    fn from(r: ProjectRepr) -> Self {
        match r {
            ProjectRepr::Name(name) => Project::new(&name),
            ProjectRepr::Full { name, updated, in_recents, trashed, map, mode, folder, template } => {
                Project { name, updated, in_recents, trashed, map, mode, folder, template }
            }
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
pub struct Data {
    #[serde(default)]
    pub tasks: Vec<Stored>,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<SavedFilter>,
    /// Conclusões, para os relatórios (sobrevive a tarefas apagadas e recorrentes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<Done>,
    #[serde(default)]
    pub auto: Automations,
}
pub fn data_dir() -> PathBuf {
    let base = env::var_os("APPDATA")
        .or_else(|| env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("to-dolis");
    let old = base.join("to-dolist");
    if !dir.exists() && old.exists() {
        let _ = fs::rename(&old, &dir);
    }
    dir
}

pub fn write_json(path: &Path, value: &impl Serialize) -> bool {
    let _ = fs::create_dir_all(path.parent().unwrap());
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(value).unwrap()).is_ok() && fs::rename(tmp, path).is_ok()
}

/// Arquivo de tarefas, que pode estar numa pasta sincronizada e mudar por fora.
pub struct Store {
    pub path: PathBuf,
    seen: Option<SystemTime>,
}

impl Store {
    pub fn new(path: PathBuf) -> Store {
        Store { path, seen: None }
    }

    fn stamp(&self) -> Option<SystemTime> {
        fs::metadata(&self.path).and_then(|m| m.modified()).ok()
    }

    pub fn load(&mut self) -> Data {
        self.seen = self.stamp();
        load(&self.path)
    }

    pub fn save(&mut self, data: &Data) -> bool {
        // Outro computador gravou desde a última leitura: a versão dele fica guardada ao lado.
        if self.stamp().is_some_and(|s| Some(s) != self.seen) {
            let _ = fs::copy(&self.path, self.path.with_extension(format!("conflito-{}.json", now())));
        }
        let ok = write_json(&self.path, data);
        self.seen = self.stamp();
        ok
    }

    /// Conteúdo novo, se o arquivo mudou por fora e está legível.
    pub fn changed(&mut self) -> Option<Data> {
        let stamp = self.stamp()?;
        if Some(stamp) == self.seen {
            return None;
        }
        // Ilegível = sincronização no meio da escrita: tenta de novo na próxima.
        let mut data = parse(&fs::read_to_string(&self.path).ok()?)?;
        data.ensure_ids();
        data.migrate_subtasks();
        self.seen = Some(stamp);
        Some(data)
    }
}

fn parse(s: &str) -> Option<Data> {
    serde_json::from_str(s).or_else(|_| serde_json::from_str(s).map(|tasks| Data { tasks, ..Default::default() })).ok()
}

pub fn load(path: &Path) -> Data {
    let Ok(s) = fs::read_to_string(path) else { return Data::default() };
    let mut data = parse(&s).unwrap_or_else(|| {
        // Arquivo ilegível: guarda uma cópia antes que o próximo salvamento passe por cima.
        let _ = fs::copy(path, path.with_extension(format!("ilegivel-{}.json", now())));
        Data::default()
    });
    data.ensure_ids();
    data.migrate_subtasks();
    data
}

fn now() -> i64 {
    Local::now().timestamp()
}

impl Data {
    /// Único caminho para concluir ou reabrir: cuida de recorrência, histórico e automações.
    pub fn set_done(&mut self, id: u64, done: bool) {
        self.set_done_at(id, done, Local::now().naive_local());
    }

    pub fn set_done_at(&mut self, id: u64, done: bool, at: NaiveDateTime) {
        let Some(i) = self.task_index(id).filter(|&i| self.tasks[i].done != done) else { return };
        self.touch_task(i);
        if !done {
            self.tasks[i].done = false;
            if let Some(k) = self.log.iter().rposition(|l| l.id == id) {
                self.log.remove(k);
            }
            return;
        }
        let t = self.tasks[i].clone();
        self.log.push(Done { id, title: t.title.clone(), project: t.project.clone(), at: at.format("%Y-%m-%dT%H:%M").to_string() });
        self.tasks[i].doing = false;

        let today = at.date();
        let from = t.due_date().unwrap_or(today);
        let next = (!t.repeat.is_empty()).then(|| quick::next_due(&t.repeat, from, today)).flatten();
        if let Some(next) = next {
            self.tasks[i].due = Some(next.to_string());
            self.tasks[i].deadline = t.deadline_date().map(|d| (d + (next - from)).to_string());
            for c in self.subtree(id).into_iter().skip(1) {
                if let Some(k) = self.task_index(c) {
                    self.tasks[k].done = false;
                }
            }
        } else {
            self.tasks[i].done = true;
            if self.auto.finish_children {
                for c in self.subtree(id).into_iter().skip(1) {
                    if let Some(k) = self.task_index(c) {
                        self.tasks[k].done = true;
                    }
                }
            }
        }
        if !t.then.trim().is_empty() {
            self.create_followup(&t, at);
        }
        if self.auto.finish_parent && next.is_none() {
            if let Some(p) = self.parent_of(&t).filter(|p| self.children(*p).iter().all(|&c| self.tasks[c].done)) {
                self.set_done_at(p, true, at);
            }
        }
    }

    fn create_followup(&mut self, from: &Stored, at: NaiveDateTime) {
        let names: Vec<&str> = self.projects.iter().filter(|p| p.active()).map(|p| p.name.as_str()).collect();
        let q = quick::parse(&from.then, at, false, &names);
        let project = q.project.clone().unwrap_or_else(|| from.project.clone());
        // Reabrir e concluir de novo não pode criar a mesma tarefa duas vezes.
        if self.tasks.iter().any(|t| !t.done && t.title == q.title && t.project == project) {
            return;
        }
        let mut new = Stored { project, ..Default::default() };
        q.apply(&mut new);
        self.push_task(new);
    }

    /// Automação: passa as atrasadas para hoje. Devolve se mudou algo.
    pub fn roll_overdue(&mut self, today: NaiveDate) -> bool {
        let mut changed = false;
        for t in self.tasks.iter_mut().filter(|t| !t.done) {
            if t.due_date().is_some_and(|d| d < today) {
                t.due = Some(today.to_string());
                changed = true;
            }
        }
        changed
    }

    pub fn all_labels(&self) -> Vec<String> {
        let mut l: Vec<String> = self.tasks.iter().filter(|t| !self.is_hidden(t)).flat_map(|t| t.labels.clone()).collect();
        l.sort();
        l.dedup();
        l
    }

    pub fn ensure_ids(&mut self) {
        let mut next = self.tasks.iter().map(|t| t.id).max().unwrap_or(0);
        for t in self.tasks.iter_mut().filter(|t| t.id == 0) {
            next += 1;
            t.id = next;
        }
    }
    pub fn push_task(&mut self, mut t: Stored) -> u64 {
        t.id = self.tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        let id = t.id;
        self.tasks.push(t);
        id
    }

    pub fn task_index(&self, id: u64) -> Option<usize> {
        self.tasks.iter().position(|t| t.id == id)
    }
    pub fn migrate_subtasks(&mut self) {
        let mut i = 0;
        while i < self.tasks.len() {
            let subs = std::mem::take(&mut self.tasks[i].subtasks);
            let (parent, project) = (self.tasks[i].id, self.tasks[i].project.clone());
            for (n, sub) in subs.into_iter().enumerate() {
                let child = Stored { title: sub.title, done: sub.done, project: project.clone(), parent: Some(parent), ..Default::default() };
                self.insert_task(i + 1 + n, child);
            }
            i += 1;
        }
    }
    pub fn insert_task(&mut self, index: usize, mut t: Stored) -> u64 {
        t.id = self.tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        let id = t.id;
        self.tasks.insert(index.min(self.tasks.len()), t);
        id
    }
    pub fn children(&self, id: u64) -> Vec<usize> {
        (0..self.tasks.len()).filter(|&i| self.tasks[i].parent == Some(id)).collect()
    }
    pub fn subtree(&self, id: u64) -> Vec<u64> {
        let mut out = vec![id];
        let mut k = 0;
        while k < out.len() {
            let cur = out[k];
            out.extend(self.tasks.iter().filter(|t| t.parent == Some(cur)).map(|t| t.id));
            k += 1;
        }
        out
    }
    pub fn parent_of(&self, t: &Stored) -> Option<u64> {
        t.parent.filter(|p| self.task_index(*p).is_some())
    }
    pub fn delete_task(&mut self, id: u64) {
        let gone = self.subtree(id);
        self.tasks.retain(|t| !gone.contains(&t.id));
    }
    pub fn add_child(&mut self, parent: u64, title: &str) -> Option<u64> {
        let pi = self.task_index(parent)?;
        let project = self.tasks[pi].project.clone();
        let after = self.subtree(parent).iter().filter_map(|id| self.task_index(*id)).max().unwrap_or(pi);
        let t = Stored { title: title.trim().into(), project: project.clone(), parent: Some(parent), ..Default::default() };
        let id = self.insert_task(after + 1, t);
        self.tasks[pi].collapsed = false;
        self.touch(&project);
        Some(id)
    }
    pub fn add_sibling(&mut self, sibling: u64, title: &str) -> Option<u64> {
        let si = self.task_index(sibling)?;
        let (project, parent) = (self.tasks[si].project.clone(), self.parent_of(&self.tasks[si]));
        let after = self.subtree(sibling).iter().filter_map(|id| self.task_index(*id)).max().unwrap_or(si);
        let t = Stored { title: title.trim().into(), project: project.clone(), parent, ..Default::default() };
        let id = self.insert_task(after + 1, t);
        self.touch(&project);
        Some(id)
    }
    pub fn set_parent(&mut self, id: u64, parent: Option<u64>) -> bool {
        let tree = self.subtree(id);
        if parent.is_some_and(|p| tree.contains(&p) || self.task_index(p).is_none()) {
            return false;
        }
        let Some(i) = self.task_index(id) else { return false };
        let project = match parent {
            Some(p) => self.tasks[self.task_index(p).unwrap()].project.clone(),
            None => self.tasks[i].project.clone(),
        };
        self.tasks[i].parent = parent;
        self.tasks[i].offset = None;
        for t in self.tasks.iter_mut().filter(|t| tree.contains(&t.id)) {
            t.project = project.clone();
        }
        self.touch(&project);
        true
    }
    pub fn tree_order(&self, roots: &[usize], skip_collapsed: bool) -> Vec<(usize, usize)> {
        self.tree_order_by(roots, skip_collapsed, &|_, _| Ordering::Equal)
    }

    /// Árvore em ordem de exibição, com as irmãs ordenadas por `cmp`.
    pub fn tree_order_by(&self, roots: &[usize], skip_collapsed: bool, cmp: &dyn Fn(&Stored, &Stored) -> Ordering) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        fn walk(d: &Data, mut level: Vec<usize>, depth: usize, skip: bool, cmp: &dyn Fn(&Stored, &Stored) -> Ordering, out: &mut Vec<(usize, usize)>) {
            level.sort_by(|a, b| cmp(&d.tasks[*a], &d.tasks[*b]));
            for i in level {
                out.push((i, depth));
                if !(skip && d.tasks[i].collapsed || depth > d.tasks.len()) {
                    walk(d, d.children(d.tasks[i].id), depth + 1, skip, cmp, out);
                }
            }
        }
        walk(self, roots.to_vec(), 0, skip_collapsed, cmp, &mut out);
        out
    }

    /// Leva a tarefa (com as filhas) para outro projeto, no primeiro nível.
    pub fn move_to_project(&mut self, i: usize, name: &str) {
        let tree = self.subtree(self.tasks[i].id);
        self.tasks[i].parent = None;
        self.tasks[i].offset = None;
        for t in self.tasks.iter_mut().filter(|t| tree.contains(&t.id)) {
            t.project = name.into();
        }
        self.touch(name);
    }

    pub fn project_index(&self, name: &str) -> Option<usize> {
        self.projects.iter().position(|p| p.name == name)
    }
    pub fn is_hidden(&self, t: &Stored) -> bool {
        !t.project.is_empty() && self.project_index(&t.project).is_some_and(|i| !self.projects[i].active())
    }
    pub fn touch(&mut self, name: &str) {
        if let Some(i) = self.project_index(name) {
            self.projects[i].updated = now();
            self.projects[i].in_recents = true;
        }
    }

    pub fn touch_task(&mut self, id: usize) {
        if let Some(project) = self.tasks.get(id).map(|t| t.project.clone()) {
            self.touch(&project);
        }
    }

    pub fn add_project(&mut self, name: &str) {
        let name = name.trim();
        if !name.is_empty() && self.project_index(name).is_none() {
            self.projects.push(Project { updated: now(), ..Project::new(name) });
        }
    }
    pub fn recents(&self) -> Vec<usize> {
        let mut idx: Vec<usize> = (0..self.projects.len())
            .filter(|&i| {
                let p = &self.projects[i];
                p.active() && p.in_recents && p.updated > 0
            })
            .collect();
        idx.sort_by_key(|&i| std::cmp::Reverse(self.projects[i].updated));
        idx.truncate(RECENTS);
        idx
    }
    pub fn rename_project(&mut self, i: usize, new_name: &str) {
        let new_name = new_name.trim();
        if new_name.is_empty() || i >= self.projects.len() || self.project_index(new_name).is_some_and(|j| j != i) {
            return;
        }
        let old = std::mem::replace(&mut self.projects[i].name, new_name.to_string());
        for t in self.tasks.iter_mut().filter(|t| t.project == old) {
            t.project = new_name.to_string();
        }
        self.touch(new_name);
    }
    pub fn duplicate_project(&mut self, i: usize, suffix: &str) {
        let Some(original) = self.projects.get(i).map(|p| p.name.clone()) else { return };
        let name = self.free_name(&format!("{original}{suffix}"));
        self.copy_project(&original, &name);
    }

    /// Guarda uma cópia do projeto como modelo, com tudo em aberto e sem datas.
    pub fn save_template(&mut self, i: usize, suffix: &str) {
        let Some(original) = self.projects.get(i).map(|p| p.name.clone()) else { return };
        let name = self.free_name(&format!("{original}{suffix}"));
        self.copy_project(&original, &name);
        self.projects.last_mut().unwrap().template = true;
        for t in self.tasks.iter_mut().filter(|t| t.project == name) {
            *t = Stored { done: false, doing: false, due: None, deadline: None, reminded: String::new(), ..t.clone() };
        }
    }

    pub fn use_template(&mut self, i: usize, new_name: &str) {
        let Some(original) = self.projects.get(i).map(|p| p.name.clone()) else { return };
        let name = self.free_name(new_name.trim());
        self.copy_project(&original, &name);
    }

    fn free_name(&self, base: &str) -> String {
        (1..)
            .map(|n| if n == 1 { base.to_string() } else { format!("{base} {n}") })
            .find(|n| self.project_index(n).is_none())
            .unwrap()
    }

    fn copy_project(&mut self, original: &str, name: &str) {
        let (original, name) = (original.to_string(), name.to_string());
        let source = self.project_index(&original).map(|i| self.projects[i].clone());
        let copies: Vec<Stored> = self
            .tasks
            .iter()
            .filter(|t| t.project == original)
            .map(|t| Stored { project: name.clone(), ..t.clone() })
            .collect();
        let mut new_ids = std::collections::HashMap::new();
        for t in copies {
            let old = t.id;
            new_ids.insert(old, self.push_task(t));
        }
        for t in self.tasks.iter_mut().filter(|t| t.project == name) {
            t.parent = t.parent.and_then(|p| new_ids.get(&p).copied());
        }
        self.add_project(&name);
        if let (Some(src), Some(new)) = (source, self.projects.last_mut()) {
            (new.map, new.mode, new.folder) = (src.map, src.mode, src.folder);
        }
    }

    pub fn set_trashed(&mut self, i: usize, trashed: bool) {
        if let Some(p) = self.projects.get_mut(i) {
            p.trashed = trashed;
            if !trashed {
                p.updated = now();
                p.in_recents = true;
            }
        }
    }
    pub fn delete_project(&mut self, i: usize) {
        if i < self.projects.len() {
            let name = self.projects.remove(i).name;
            self.tasks.retain(|t| t.project != name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(title: &str, project: &str) -> Stored {
        Stored { title: title.into(), project: project.into(), ..Default::default() }
    }

    #[test]
    fn ids_are_assigned_and_stay_unique() {
        let mut d = Data { tasks: vec![task("a", ""), Stored { id: 7, ..task("b", "") }, task("c", "")], ..Default::default() };
        d.ensure_ids();
        assert_eq!(d.tasks.iter().map(|t| t.id).collect::<Vec<_>>(), [8, 7, 9]);
        assert_eq!(d.push_task(task("d", "")), 10);
        d.add_project("P");
        d.tasks[0].project = "P".into();
        d.duplicate_project(0, " (c)");
        assert_eq!(d.tasks.last().unwrap().id, 11);
        assert_eq!(d.task_index(7), Some(1));
    }

    #[test]
    fn old_subtasks_become_children() {
        let raw = r#"{"tasks": [
            {"id": 1, "title": "mãe", "done": false, "project": "P", "subtasks": [{"title": "a", "done": true}, {"title": "b", "done": false}]},
            {"id": 2, "title": "outra", "done": false}
        ]}"#;
        let mut d: Data = serde_json::from_str(raw).unwrap();
        d.ensure_ids();
        d.migrate_subtasks();
        let titles: Vec<&str> = d.tasks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["mãe", "a", "b", "outra"]);
        assert!(d.tasks.iter().all(|t| t.subtasks.is_empty()));
        assert_eq!((d.tasks[1].parent, d.tasks[1].done, d.tasks[1].project.as_str()), (Some(1), true, "P"));
        assert_eq!((d.tasks[0].id, d.tasks[3].id), (1, 2));
        assert!(d.tasks[1].id > 2 && d.tasks[2].id > 2);
    }

    #[test]
    fn tree_add_move_delete() {
        let mut d = Data::default();
        d.add_project("P");
        let root = d.push_task(Stored { project: "P".into(), ..task("raiz", "P") });
        let a = d.add_child(root, "a").unwrap();
        let b = d.add_sibling(a, "b").unwrap();
        let a1 = d.add_child(a, "a1").unwrap();
        let order: Vec<(&str, usize)> = d.tree_order(&[0], false).into_iter().map(|(i, dep)| (d.tasks[i].title.as_str(), dep)).collect();
        assert_eq!(order, [("raiz", 0), ("a", 1), ("a1", 2), ("b", 1)]);
        assert!(!d.set_parent(a, Some(a1)));
        d.add_project("Q");
        let q = d.push_task(task("q", "Q"));
        assert!(d.set_parent(a, Some(q)));
        assert_eq!(d.tasks[d.task_index(a1).unwrap()].project, "Q");
        let qi = d.task_index(q).unwrap();
        d.tasks[qi].collapsed = true;
        assert_eq!(d.tree_order(&[qi], true).len(), 1);

        d.delete_task(q);
        assert!(d.task_index(a).is_none() && d.task_index(a1).is_none() && d.task_index(b).is_some());
    }

    #[test]
    fn duplicate_keeps_tree() {
        let mut d = Data::default();
        d.add_project("P");
        let root = d.push_task(task("raiz", "P"));
        d.add_child(root, "filha").unwrap();
        d.duplicate_project(0, " (c)");
        let copy_root = d.tasks.iter().find(|t| t.project == "P (c)" && t.title == "raiz").unwrap().id;
        let copy_child = d.tasks.iter().find(|t| t.project == "P (c)" && t.title == "filha").unwrap();
        assert_eq!(copy_child.parent, Some(copy_root));
    }

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }

    #[test]
    fn done_repeats_logs_and_chains() {
        let mut d = Data::default();
        let id = d.push_task(Stored { due: Some("2026-12-14".into()), deadline: Some("2026-12-15".into()), repeat: "week:1".into(), then: "guardar roupa amanhã".into(), ..task("lavar", "") });
        let sub = d.add_child(id, "separar").unwrap();
        d.set_done_at(sub, true, at("2026-12-21T09:00"));
        d.set_done_at(id, true, at("2026-12-21T10:00"));
        let t = d.tasks[d.task_index(id).unwrap()].clone();
        // Atrasada uma semana: pula a ocorrência de hoje, que acabou de ser feita.
        assert_eq!((t.done, t.due.as_deref(), t.deadline.as_deref()), (false, Some("2026-12-28"), Some("2026-12-29")));
        assert!(!d.tasks[d.task_index(sub).unwrap()].done);
        assert_eq!(d.log.len(), 2);
        let next = d.tasks.iter().find(|t| t.title == "guardar roupa").unwrap();
        assert_eq!(next.due.as_deref(), Some("2026-12-22"));

        let one = d.push_task(task("simples", ""));
        d.set_done_at(one, true, at("2026-12-21T10:00"));
        d.set_done_at(one, true, at("2026-12-21T10:01"));
        assert_eq!(d.log.len(), 3);
        d.set_done_at(one, false, at("2026-12-21T10:02"));
        assert_eq!(d.log.len(), 2);
    }

    #[test]
    fn automations() {
        let mut d = Data::default();
        d.auto = Automations { finish_children: true, finish_parent: true, roll_overdue: true };
        let root = d.push_task(task("raiz", ""));
        let (a, b) = (d.add_child(root, "a").unwrap(), d.add_child(root, "b").unwrap());
        let done = |d: &Data, id| d.tasks[d.task_index(id).unwrap()].done;
        d.set_done(a, true);
        assert!(!done(&d, root));
        d.set_done(b, true);
        assert!(done(&d, root));
        let other = d.push_task(Stored { due: Some("2026-01-01".into()), ..task("x", "") });
        let today = at("2026-12-21T10:00").date();
        assert!(d.roll_overdue(today) && !d.roll_overdue(today));
        assert_eq!(d.tasks[d.task_index(other).unwrap()].due.as_deref(), Some("2026-12-21"));
    }

    #[test]
    fn reminders_fire_once_per_date() {
        let mut t = Stored { due: Some("2026-12-21".into()), time: Some("15:00".into()), remind: Some(10), ..task("x", "") };
        assert_eq!(t.pending_reminder(at("2026-12-21T14:49")), None);
        t.reminded = t.pending_reminder(at("2026-12-21T14:50")).unwrap();
        assert_eq!(t.pending_reminder(at("2026-12-21T15:00")), None);
        t.due = Some("2026-12-22".into());
        assert_eq!(t.pending_reminder(at("2026-12-21T15:00")), None);
        assert!(t.pending_reminder(at("2026-12-22T15:00")).is_some());
    }

    #[test]
    fn templates_are_hidden_and_reusable() {
        let mut d = Data::default();
        d.add_project("Viagem");
        let id = d.push_task(Stored { due: Some("2026-12-21".into()), done: true, ..task("mala", "Viagem") });
        d.add_child(id, "meias").unwrap();
        d.save_template(0, " (modelo)");
        assert!(d.projects[1].template && d.is_hidden(d.tasks.last().unwrap()));
        assert_eq!(d.recents(), [0]);
        d.use_template(1, "Praia");
        let t = d.tasks.iter().find(|t| t.project == "Praia" && t.title == "mala").unwrap();
        assert!(!t.done && t.due.is_none() && d.children(t.id).len() == 1);
        assert!(d.projects[2].active());
    }

    #[test]
    fn old_file_is_unchanged_and_broken_file_is_kept() {
        let dir = env::temp_dir().join(format!("to-dolis-load-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tasks.json");
        fs::write(&path, r#"{"tasks":[{"id":3,"title":"a","done":true,"project":"P","due":"2026-12-21","priority":2,"notes":"n"}],"projects":[]}"#).unwrap();
        let d = load(&path);
        assert_eq!((d.tasks[0].id, d.tasks[0].priority, d.tasks[0].duration), (3, 2, 0));
        fs::write(&path, "{ quebrado").unwrap();
        assert!(load(&path).tasks.is_empty());
        let kept = fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains("ilegivel"));
        let _ = fs::remove_dir_all(&dir);
        assert!(kept);
    }

    #[test]
    fn store_notices_outside_changes_and_keeps_conflicts() {
        let dir = env::temp_dir().join(format!("to-dolis-store-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut store = Store::new(dir.join("tasks.json"));
        let mut d = store.load();
        d.push_task(task("a", ""));
        assert!(store.save(&d) && store.changed().is_none());
        let outside = |title: &str, age: u64| {
            fs::write(dir.join("tasks.json"), format!(r#"{{"tasks":[{{"id":1,"title":"{title}","done":false}}]}}"#)).unwrap();
            let f = fs::File::options().write(true).open(dir.join("tasks.json")).unwrap();
            f.set_modified(SystemTime::now() - std::time::Duration::from_secs(age)).unwrap();
        };
        outside("de fora", 50);
        assert_eq!(store.changed().unwrap().tasks[0].title, "de fora");
        assert!(store.changed().is_none());
        outside("outra", 90);
        assert!(store.save(&d));
        let conflicts = fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("conflito")).count();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(conflicts, 1);
    }

    #[test]
    fn reads_old_project_names() {
        let d: Data = serde_json::from_str(r#"{"tasks": [], "projects": ["Casa", {"name": "Trabalho", "trashed": true}]}"#).unwrap();
        assert_eq!(d.projects[0], Project::new("Casa"));
        assert!(d.projects[1].trashed && d.projects[1].in_recents);
    }

    #[test]
    fn rename_duplicate_trash_delete() {
        let mut d = Data { tasks: vec![task("a", "Casa"), task("b", "Casa"), task("c", "")], ..Default::default() };
        d.add_project("Casa");
        d.add_project("Trabalho");
        d.rename_project(0, "Trabalho");
        assert_eq!(d.projects[0].name, "Casa");
        d.rename_project(0, "Lar");
        assert_eq!(d.tasks.iter().filter(|t| t.project == "Lar").count(), 2);

        d.duplicate_project(0, " (cópia)");
        d.duplicate_project(0, " (cópia)");
        assert_eq!(d.projects[2].name, "Lar (cópia)");
        assert_eq!(d.projects[3].name, "Lar (cópia) 2");
        assert_eq!(d.tasks.iter().filter(|t| t.project == "Lar (cópia)").count(), 2);

        d.set_trashed(0, true);
        assert!(d.is_hidden(&d.tasks[0]) && !d.is_hidden(&d.tasks[2]));
        assert!(!d.recents().contains(&0));

        d.delete_project(0);
        assert!(d.tasks.iter().all(|t| t.project != "Lar"));
        assert_eq!(d.tasks.len(), 5);
    }

    #[test]
    fn recents_are_newest_four_and_respect_removal() {
        let mut d = Data::default();
        for (i, name) in ["a", "b", "c", "d", "e"].iter().enumerate() {
            d.add_project(name);
            d.projects[i].updated = 100 + i as i64;
        }
        assert_eq!(d.recents(), [4, 3, 2, 1]);
        d.projects[4].in_recents = false;
        assert_eq!(d.recents(), [3, 2, 1, 0]);
        d.touch("e");
        assert_eq!(d.recents()[0], 4);
    }
}
