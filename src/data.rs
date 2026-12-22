
use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};
use std::{env, fs, path::Path, path::PathBuf};
const RECENTS: usize = 4;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Sub {
    pub title: String,
    pub done: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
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
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

impl Stored {
    pub fn due_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(self.due.as_deref()?, "%Y-%m-%d").ok()
    }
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
    },
}

fn yes() -> bool {
    true
}

impl From<ProjectRepr> for Project {
    fn from(r: ProjectRepr) -> Self {
        match r {
            ProjectRepr::Name(name) => Project { name, updated: 0, in_recents: true, trashed: false, map: false },
            ProjectRepr::Full { name, updated, in_recents, trashed, map } => Project { name, updated, in_recents, trashed, map },
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
pub struct Data {
    #[serde(default)]
    pub tasks: Vec<Stored>,
    #[serde(default)]
    pub projects: Vec<Project>,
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

pub fn tasks_path() -> PathBuf {
    data_dir().join("tasks.json")
}
pub fn write_json(path: &Path, value: &impl Serialize) {
    let _ = fs::create_dir_all(path.parent().unwrap());
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, serde_json::to_string_pretty(value).unwrap()).is_ok() {
        let _ = fs::rename(tmp, path);
    }
}

pub fn load(path: &Path) -> Data {
    let Ok(s) = fs::read_to_string(path) else { return Data::default() };
    let mut data = serde_json::from_str(&s)
        .or_else(|_| serde_json::from_str(&s).map(|tasks| Data { tasks, projects: vec![] }))
        .unwrap_or_default();
    data.ensure_ids();
    data.migrate_subtasks();
    data
}

fn now() -> i64 {
    Local::now().timestamp()
}

impl Data {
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
        let mut out = Vec::new();
        fn walk(d: &Data, i: usize, depth: usize, skip: bool, out: &mut Vec<(usize, usize)>) {
            out.push((i, depth));
            if skip && d.tasks[i].collapsed || depth > d.tasks.len() {
                return;
            }
            for c in d.children(d.tasks[i].id) {
                walk(d, c, depth + 1, skip, out);
            }
        }
        for &r in roots {
            walk(self, r, 0, skip_collapsed, &mut out);
        }
        out
    }

    pub fn project_index(&self, name: &str) -> Option<usize> {
        self.projects.iter().position(|p| p.name == name)
    }
    pub fn is_hidden(&self, t: &Stored) -> bool {
        !t.project.is_empty() && self.project_index(&t.project).is_some_and(|i| self.projects[i].trashed)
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
            self.projects.push(Project { name: name.into(), updated: now(), in_recents: true, trashed: false, map: false });
        }
    }
    pub fn recents(&self) -> Vec<usize> {
        let mut idx: Vec<usize> = (0..self.projects.len())
            .filter(|&i| {
                let p = &self.projects[i];
                !p.trashed && p.in_recents && p.updated > 0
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
        let base = format!("{original}{suffix}");
        let name = (1..)
            .map(|n| if n == 1 { base.clone() } else { format!("{base} {n}") })
            .find(|n| self.project_index(n).is_none())
            .unwrap();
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
        let mut d = Data { tasks: vec![task("a", ""), Stored { id: 7, ..task("b", "") }, task("c", "")], projects: vec![] };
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

    #[test]
    fn reads_old_project_names() {
        let d: Data = serde_json::from_str(r#"{"tasks": [], "projects": ["Casa", {"name": "Trabalho", "trashed": true}]}"#).unwrap();
        assert_eq!(d.projects[0], Project { name: "Casa".into(), updated: 0, in_recents: true, trashed: false, map: false });
        assert!(d.projects[1].trashed && d.projects[1].in_recents);
    }

    #[test]
    fn rename_duplicate_trash_delete() {
        let mut d = Data { tasks: vec![task("a", "Casa"), task("b", "Casa"), task("c", "")], projects: vec![] };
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
