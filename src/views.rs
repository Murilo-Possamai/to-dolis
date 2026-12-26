use crate::data::{Data, Stored};
use crate::quick;
use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, Timelike};
use std::{cmp::Ordering, collections::HashMap};

pub type Texts = HashMap<String, String>;

pub fn text(lang: &Texts, key: &str) -> String {
    lang.get(key).cloned().unwrap_or_default()
}

pub fn fmt_minutes(m: u32) -> String {
    match (m / 60, m % 60) {
        (0, m) => format!("{m}min"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m:02}"),
    }
}

pub fn fmt_repeat(rule: &str, lang: &Texts) -> String {
    let Some((unit, rest)) = rule.split_once(':') else { return text(lang, &format!("repeat.{rule}")) };
    match rest.split_once('@') {
        Some((_, day)) => text(lang, "repeat.month_day").replace("{n}", day),
        None if rest == "1" => text(lang, &format!("repeat.{unit}")),
        None => text(lang, &format!("repeat.{unit}s")).replace("{n}", rest),
    }
}

fn fmt_date(d: NaiveDate, mdy: bool) -> String {
    d.format(if mdy { "%m/%d/%Y" } else { "%d/%m/%Y" }).to_string()
}

/// Texto de um campo do detalhe, no formato que `set_field` entende de volta.
pub fn field_value(t: &Stored, key: &str, lang: &Texts, mdy: bool) -> String {
    match key {
        "when" => {
            let date = t.due_date().map(|d| fmt_date(d, mdy)).unwrap_or_default();
            [date, t.time.clone().unwrap_or_default()].join(" ").trim().into()
        }
        "deadline" => t.deadline_date().map(|d| fmt_date(d, mdy)).unwrap_or_default(),
        "duration" if t.duration > 0 => fmt_minutes(t.duration),
        "repeat" if !t.repeat.is_empty() => fmt_repeat(&t.repeat, lang),
        "remind" => match t.remind {
            Some(0) => text(lang, "remind.now"),
            Some(m) => fmt_minutes(m),
            None => String::new(),
        },
        "labels" => t.labels.iter().map(|l| format!("@{l}")).collect::<Vec<_>>().join(" "),
        "project" => t.project.clone(),
        "then" => t.then.clone(),
        _ => String::new(),
    }
}

/// Aplica o que foi digitado num campo do detalhe. `false` = não entendi, nada mudou.
pub fn set_field(data: &mut Data, i: usize, key: &str, value: &str, now: NaiveDateTime, lang: &Texts, mdy: bool) -> bool {
    let v = value.trim();
    let today = now.date();
    if key == "project" {
        let name = if v.is_empty() {
            String::new()
        } else {
            match data.projects.iter().find(|p| p.active() && quick::fold(&p.name) == quick::fold(v.trim_start_matches('#'))) {
                Some(p) => p.name.clone(),
                None => return false,
            }
        };
        if data.tasks[i].project != name {
            data.move_to_project(i, &name);
        }
        return true;
    }
    let t = &mut data.tasks[i];
    match key {
        "when" if v.is_empty() => {
            t.due = None;
            t.time = None;
            t.repeat.clear();
        }
        "when" => {
            let q = quick::parse(&format!("x {v}"), now, mdy, &[]);
            let Some(due) = q.due.filter(|_| q.title == "x") else { return false };
            t.due = Some(due.to_string());
            t.time = q.time.map(|x| x.format("%H:%M").to_string());
            if t.time.is_some() {
                t.remind = t.remind.or(Some(0));
            }
            if !q.repeat.is_empty() {
                t.repeat = q.repeat;
            }
        }
        "deadline" if v.is_empty() => t.deadline = None,
        "deadline" => match quick::parse_date(v, today, mdy) {
            Some(d) => t.deadline = Some(d.to_string()),
            None => return false,
        },
        "duration" if v.is_empty() => t.duration = 0,
        "duration" => match quick::parse_minutes(v).or_else(|| quick::parse_minutes(&format!("{v}min"))) {
            Some(m) => t.duration = m,
            None => return false,
        },
        "repeat" if v.is_empty() => t.repeat.clear(),
        "repeat" => match quick::parse_repeat(v, today) {
            Some((rule, date)) => {
                t.repeat = rule;
                if t.due.is_none() {
                    t.due = Some(date.unwrap_or(today).to_string());
                }
            }
            None => return false,
        },
        "remind" if v.is_empty() => t.remind = None,
        "remind" if v == "0" || quick::fold(v) == quick::fold(&text(lang, "remind.now")) => t.remind = Some(0),
        "remind" => match quick::parse_minutes(v).or_else(|| quick::parse_minutes(&format!("{v}min"))) {
            Some(m) => t.remind = Some(m),
            None => return false,
        },
        "labels" => {
            t.labels = v.split([' ', ',']).map(|l| l.trim_start_matches('@').to_lowercase()).filter(|l| !l.is_empty()).collect();
            t.labels.dedup();
        }
        "then" => t.then = v.into(),
        _ => return false,
    }
    data.touch_task(i);
    true
}

pub fn preview(q: &quick::Quick, lang: &Texts, mdy: bool) -> String {
    let mut t = Stored::default();
    q.apply(&mut t);
    let mut parts = Vec::new();
    if let Some(p) = &q.project {
        parts.push(format!("# {p}"));
    }
    for key in ["when", "duration", "repeat"] {
        parts.push(field_value(&t, key, lang, mdy));
    }
    if q.deadline.is_some() {
        parts.push(format!("{} {}", text(lang, "meta.until"), field_value(&t, "deadline", lang, mdy)));
    }
    if q.priority > 0 {
        parts.push(format!("! {}", text(lang, &format!("priority.{}", q.priority))));
    }
    if let Some(m) = q.remind.filter(|m| *m > 0) {
        parts.push(text(lang, "meta.remind").replace("{n}", &fmt_minutes(m)));
    }
    parts.push(field_value(&t, "labels", lang, mdy));
    parts.retain(|p| !p.is_empty());
    parts.join("   ")
}

/// Ordem entre duas tarefas; quem não tem o campo fica sempre no fim.
pub fn compare(a: &Stored, b: &Stored, sort: &str, desc: bool) -> Ordering {
    fn opt<T: Ord>(a: Option<T>, b: Option<T>, desc: bool) -> Ordering {
        match (a, b) {
            (Some(a), Some(b)) if desc => b.cmp(&a),
            (Some(a), Some(b)) => a.cmp(&b),
            (a, b) => a.is_none().cmp(&b.is_none()),
        }
    }
    let some = |s: &str| (!s.is_empty()).then(|| s.to_lowercase());
    match sort {
        "date" => opt(a.due_date().map(|d| (d, a.time.clone())), b.due_date().map(|d| (d, b.time.clone())), desc),
        "alpha" => opt(some(&a.title), some(&b.title), desc),
        "priority" => opt((a.priority > 0).then_some(a.priority), (b.priority > 0).then_some(b.priority), desc),
        "deadline" => opt(a.deadline_date(), b.deadline_date(), desc),
        "duration" => opt((a.duration > 0).then_some(a.duration), (b.duration > 0).then_some(b.duration), desc),
        "project" => opt(some(&a.project), some(&b.project), desc),
        _ if desc => b.id.cmp(&a.id),
        _ => Ordering::Equal,
    }
}

pub struct Report {
    pub today: usize,
    pub week: usize,
    pub streak: usize,
    /// Conclusões por dia, do mais antigo para hoje.
    pub days: Vec<(NaiveDate, usize)>,
}

pub fn report(data: &Data, today: NaiveDate, span: u64) -> Report {
    let mut per_day: HashMap<NaiveDate, usize> = HashMap::new();
    for d in data.log.iter().filter_map(|l| l.day()) {
        *per_day.entry(d).or_default() += 1;
    }
    let count = |d: NaiveDate| per_day.get(&d).copied().unwrap_or(0);
    let days: Vec<(NaiveDate, usize)> = (0..span).rev().map(|n| today - Days::new(n)).map(|d| (d, count(d))).collect();
    let monday = today - Days::new(today.weekday().num_days_from_monday() as u64);
    // Hoje ainda sem conclusão não quebra a sequência.
    let start = if count(today) > 0 { today } else { today - Days::new(1) };
    let streak = (0..).take_while(|n| count(start - Days::new(*n)) > 0).count();
    Report { today: count(today), week: monday.iter_days().take(7).map(count).sum(), streak, days }
}

#[derive(Debug, PartialEq)]
pub struct Block {
    pub index: usize,
    pub start: u32,
    pub len: u32,
    pub lane: usize,
    pub lanes: usize,
}

/// Tarefas com hora de um dia; as que se sobrepõem dividem a largura em faixas.
pub fn day_blocks(data: &Data, day: NaiveDate) -> Vec<Block> {
    const DEFAULT: u32 = 30;
    let mut items: Vec<Block> = data
        .tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| !data.is_hidden(t))
        .filter_map(|(index, t)| {
            let at = t.due_at().filter(|a| a.date() == day)?;
            let start = at.hour() * 60 + at.minute();
            let len = if t.duration > 0 { t.duration.max(DEFAULT) } else { DEFAULT }.min(24 * 60 - start);
            Some(Block { index, start, len, lane: 0, lanes: 1 })
        })
        .collect();
    items.sort_by_key(|b| (b.start, std::cmp::Reverse(b.len)));
    let mut group = 0;
    let mut ends: Vec<u32> = Vec::new();
    for i in 0..=items.len() {
        let new_group = i == items.len() || ends.iter().all(|e| *e <= items[i].start);
        if new_group {
            for b in &mut items[group..i] {
                b.lanes = ends.len();
            }
            (group, ends) = (i, Vec::new());
        }
        let Some(b) = items.get_mut(i) else { break };
        let end = b.start + b.len;
        b.lane = ends.iter().position(|e| *e <= b.start).unwrap_or(ends.len());
        match ends.get_mut(b.lane) {
            Some(e) => *e = end,
            None => ends.push(end),
        }
    }
    items
}

/// Cria tarefas a partir de linhas em linguagem natural; o recuo define as subtarefas.
pub fn create_lines(data: &mut Data, lines: &str, project: &str, parent: Option<u64>, now: NaiveDateTime, mdy: bool) -> usize {
    let names: Vec<String> = data.projects.iter().filter(|p| p.active()).map(|p| p.name.clone()).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut stack: Vec<(usize, u64)> = Vec::new();
    let mut created = 0;
    for line in lines.lines().filter(|l| !l.trim().is_empty()) {
        let indent = line.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum();
        let body = line.trim().trim_start_matches(['-', '*', '•']).trim();
        let body = body.strip_prefix("[ ]").unwrap_or(body).trim();
        if body.is_empty() {
            continue;
        }
        let q = quick::parse(body, now, mdy, &names);
        stack.retain(|(ind, _)| *ind < indent);
        let id = match stack.last().map(|(_, id)| *id).or(parent) {
            Some(p) => data.add_child(p, &q.title),
            None => {
                let project = q.project.clone().unwrap_or_else(|| project.into());
                data.touch(&project);
                Some(data.push_task(Stored { project, ..Default::default() }))
            }
        };
        let Some(i) = id.and_then(|id| data.task_index(id)) else { continue };
        q.apply(&mut data.tasks[i]);
        stack.push((indent, data.tasks[i].id));
        created += 1;
    }
    created
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 21).unwrap().and_hms_opt(10, 0, 0).unwrap()
    }

    fn lang(i: usize) -> Texts {
        serde_json::from_str(crate::LANGS[i].1).unwrap()
    }

    #[test]
    fn fields_round_trip() {
        for (l, mdy) in [(lang(0), false), (lang(1), true)] {
            let mut d = Data::default();
            d.add_project("Casa");
            d.push_task(Stored { title: "a".into(), ..Default::default() });
            for (key, typed) in [("when", "amanhã 15h"), ("deadline", "20/01/2027"), ("duration", "1h30"), ("repeat", "a cada 3 dias"), ("remind", "10"), ("labels", "x, @Y"), ("project", "casa"), ("then", "outra coisa")] {
                let typed = if mdy && key == "deadline" { "01/20/2027" } else { typed };
                assert!(set_field(&mut d, 0, key, typed, now(), &l, mdy), "{key}");
                // O texto mostrado, se reenviado, não muda nada.
                let (shown, before) = (field_value(&d.tasks[0], key, &l, mdy), d.tasks[0].clone());
                assert!(set_field(&mut d, 0, key, &shown, now(), &l, mdy), "{key}: {shown}");
                assert_eq!(d.tasks[0], before, "{key}: {shown}");
            }
            let t = &d.tasks[0];
            assert_eq!((t.duration, t.remind, t.repeat.as_str(), t.labels.join(" ")), (90, Some(10), "day:3", "x y".into()));
            assert!(!set_field(&mut d, 0, "when", "sei lá", now(), &l, mdy));
            assert!(!set_field(&mut d, 0, "project", "nenhum desses", now(), &l, mdy));
            for rule in ["day:1", "week:1", "week:2", "month:1", "year:1", "year:2", "month:3", "weekday"] {
                let shown = fmt_repeat(rule, &l);
                assert_eq!(quick::parse_repeat(&shown, now().date()).map(|r| r.0).as_deref(), Some(rule), "{shown}");
            }
        }
    }

    #[test]
    fn sorting_keeps_missing_last() {
        let t = |p: u8| Stored { priority: p, ..Default::default() };
        let mut v = [t(0), t(3), t(1)];
        v.sort_by(|a, b| compare(a, b, "priority", false));
        assert_eq!(v.each_ref().map(|t| t.priority), [1, 3, 0]);
        v.sort_by(|a, b| compare(a, b, "priority", true));
        assert_eq!(v.each_ref().map(|t| t.priority), [3, 1, 0]);
    }

    #[test]
    fn report_counts_streak() {
        let mut d = Data::default();
        for day in ["2026-12-17", "2026-12-19", "2026-12-20", "2026-12-20"] {
            d.log.push(crate::data::Done { id: 1, title: "x".into(), project: String::new(), at: format!("{day}T10:00") });
        }
        let r = report(&d, now().date(), 14);
        assert_eq!((r.today, r.week, r.streak, r.days.len()), (0, 0, 2, 14));
        assert_eq!(r.days[12].1, 2);
    }

    #[test]
    fn overlapping_blocks_share_width() {
        let mut d = Data::default();
        for (time, len) in [("09:00", 60), ("09:30", 60), ("11:00", 0), ("23:50", 120)] {
            d.push_task(Stored { due: Some("2026-12-21".into()), time: Some(time.into()), duration: len, ..Default::default() });
        }
        let b: Vec<_> = day_blocks(&d, now().date()).iter().map(|b| (b.start, b.len, b.lane, b.lanes)).collect();
        assert_eq!(b, [(540, 60, 0, 2), (570, 60, 1, 2), (660, 30, 0, 1), (1430, 10, 0, 1)]);
    }

    #[test]
    fn indented_lines_become_subtasks() {
        let mut d = Data::default();
        d.add_project("Casa");
        let n = create_lines(&mut d, "- Pintar sala amanhã #casa\n  - comprar tinta\n  - lixar por 1h\n\n* Outra !alta", "", None, now(), false);
        assert_eq!(n, 4);
        let root = &d.tasks[0];
        assert_eq!((root.title.as_str(), root.project.as_str(), root.due.as_deref()), ("Pintar sala", "Casa", Some("2026-12-22")));
        assert_eq!(d.children(root.id).len(), 2);
        assert_eq!(d.tasks.iter().find(|t| t.title == "lixar").unwrap().duration, 60);
        assert_eq!(d.tasks.last().unwrap().priority, 1);
    }
}
