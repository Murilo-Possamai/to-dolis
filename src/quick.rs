use crate::data::{Data, Stored};
use chrono::{Datelike, Days, Months, NaiveDate, NaiveDateTime, NaiveTime, Weekday};

/// Limites para nenhuma conta de data ou de minutos estourar com texto absurdo.
const MAX_MINUTES: u32 = 60 * 24 * 7;
const MAX_STEP: u32 = 1000;

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Quick {
    pub title: String,
    pub project: Option<String>,
    pub due: Option<NaiveDate>,
    pub time: Option<NaiveTime>,
    pub duration: u32,
    pub deadline: Option<NaiveDate>,
    pub repeat: String,
    pub priority: u8,
    pub labels: Vec<String>,
    pub remind: Option<u32>,
}

impl Quick {
    pub fn apply(&self, t: &mut Stored) {
        t.title = self.title.clone();
        if let Some(d) = self.due {
            t.due = Some(d.to_string());
        }
        if let Some(time) = self.time {
            t.time = Some(time.format("%H:%M").to_string());
        }
        if let Some(d) = self.deadline {
            t.deadline = Some(d.to_string());
        }
        if self.duration > 0 {
            t.duration = self.duration;
        }
        if !self.repeat.is_empty() {
            t.repeat = self.repeat.clone();
        }
        if self.priority > 0 {
            t.priority = self.priority;
        }
        if self.remind.is_some() {
            t.remind = self.remind;
        }
        for l in &self.labels {
            if !t.labels.contains(l) {
                t.labels.push(l.clone());
            }
        }
    }
}

pub fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'ê' | 'è' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ô' | 'õ' | 'ò' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

fn words(text: &str) -> (Vec<&str>, Vec<String>) {
    let raw: Vec<&str> = text.split_whitespace().collect();
    let mut quoted = false;
    let folded = raw
        .iter()
        .map(|w| {
            let marks = w.matches('"').count();
            let protected = quoted || marks > 0;
            if marks % 2 == 1 {
                quoted = !quoted;
            }
            // Entre aspas nada é interpretado: vira uma palavra que nenhuma regra reconhece.
            if protected { "\"".into() } else { fold(w).trim_end_matches([',', ';', '.']).to_string() }
        })
        .collect();
    (raw, folded)
}

fn at<'a>(w: &'a [String], i: usize) -> &'a str {
    w.get(i).map_or("", String::as_str)
}

fn weekday(s: &str) -> Option<Weekday> {
    Some(match s.trim_end_matches("-feira") {
        "segunda" | "segundas" | "monday" | "mondays" => Weekday::Mon,
        "terca" | "tercas" | "tuesday" | "tuesdays" => Weekday::Tue,
        "quarta" | "quartas" | "wednesday" | "wednesdays" => Weekday::Wed,
        "quinta" | "quintas" | "thursday" | "thursdays" => Weekday::Thu,
        "sexta" | "sextas" | "friday" | "fridays" => Weekday::Fri,
        "sabado" | "sabados" | "saturday" | "saturdays" => Weekday::Sat,
        "domingo" | "domingos" | "sunday" | "sundays" => Weekday::Sun,
        _ => return None,
    })
}

fn month(s: &str) -> Option<u32> {
    const PT: [&str; 12] = ["janeiro", "fevereiro", "marco", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
    const EN: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    [PT, EN].iter().find_map(|names| names.iter().position(|n| *n == s || (s.len() == 3 && n.starts_with(s)))).map(|i| i as u32 + 1)
}

fn next_weekday(from: NaiveDate, wd: Weekday) -> NaiveDate {
    let ahead = (7 + wd.num_days_from_monday() - from.weekday().num_days_from_monday()) % 7;
    from + Days::new(if ahead == 0 { 7 } else { ahead as u64 })
}

fn next_month_day(today: NaiveDate, day: u32) -> Option<NaiveDate> {
    if !(1..=31).contains(&day) {
        return None;
    }
    (0..12).filter_map(|m| (today.with_day(1)? + Months::new(m)).with_day(day)).find(|d| *d >= today)
}

fn day_month(today: NaiveDate, d: u32, m: u32) -> Option<NaiveDate> {
    // 29/02 pode levar alguns anos até existir de novo.
    (0..8).filter_map(|y| NaiveDate::from_ymd_opt(today.year() + y, m, d)).find(|x| *x >= today)
}

fn unit(s: &str) -> Option<&'static str> {
    Some(match s {
        "dia" | "dias" | "day" | "days" => "day",
        "semana" | "semanas" | "week" | "weeks" => "week",
        "mes" | "meses" | "month" | "months" => "month",
        "ano" | "anos" | "year" | "years" => "year",
        _ => return None,
    })
}

fn add_units(d: NaiveDate, n: u32, unit: &str) -> NaiveDate {
    match unit {
        "day" => d + Days::new(n as u64),
        "week" => d + Days::new(n as u64 * 7),
        "month" => d + Months::new(n),
        _ => d + Months::new(n * 12),
    }
}

fn step(s: &str) -> Option<u32> {
    s.parse().ok().filter(|n| (1..=MAX_STEP).contains(n))
}

fn numeric_date(s: &str, today: NaiveDate, mdy: bool) -> Option<NaiveDate> {
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return (1900..=9000).contains(&d.year()).then_some(d);
    }
    if s == "24/7" {
        return None;
    }
    let parts: Vec<u32> = s.split('/').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let (a, b) = (*parts.first()?, *parts.get(1)?);
    let (d, m) = if mdy { (b, a) } else { (a, b) };
    match parts.len() {
        2 => day_month(today, d, m),
        3 if parts[2] < 100 => NaiveDate::from_ymd_opt(2000 + parts[2] as i32, m, d),
        3 if (1900..=9000).contains(&parts[2]) => NaiveDate::from_ymd_opt(parts[2] as i32, m, d),
        _ => None,
    }
}

fn date_at(w: &[String], i: usize, today: NaiveDate, mdy: bool) -> Option<(NaiveDate, usize)> {
    let (a, b, c) = (at(w, i), at(w, i + 1), at(w, i + 2));
    match (a, b, c) {
        ("hoje" | "today", _, _) => return Some((today, 1)),
        ("amanha" | "tomorrow", _, _) => return Some((today + Days::new(1), 1)),
        ("depois", "de", "amanha") => return Some((today + Days::new(2), 3)),
        ("semana", "que", "vem") => return Some((next_weekday(today, Weekday::Mon), 3)),
        ("mes", "que", "vem") => return Some((today + Months::new(1), 3)),
        ("proxima" | "next", "semana" | "week", _) => return Some((next_weekday(today, Weekday::Mon), 2)),
        ("proximo" | "next", "mes" | "month", _) => return Some((today + Months::new(1), 2)),
        ("proxima" | "proximo" | "next" | "this", _, _) if weekday(b).is_some() => return Some((next_weekday(today, weekday(b)?), 2)),
        ("dia", _, _) => {
            let n: u32 = b.parse().ok()?;
            if c == "de" && month(at(w, i + 3)).is_some() {
                return Some((day_month(today, n, month(at(w, i + 3))?)?, 4));
            }
            return Some((next_month_day(today, n)?, 2));
        }
        ("em" | "in", _, _) if unit(c).is_some() => return Some((add_units(today, step(b)?, unit(c)?), 3)),
        ("daqui", "a", _) if unit(at(w, i + 3)).is_some() => return Some((add_units(today, step(c)?, unit(at(w, i + 3))?), 4)),
        _ => {}
    }
    if let Some(wd) = weekday(a) {
        return Some((next_weekday(today, wd), if b == "feira" { 2 } else { 1 }));
    }
    if let Some(d) = numeric_date(a, today, mdy) {
        return Some((d, 1));
    }
    if let Ok(n) = a.parse::<u32>() {
        if b == "de" && month(c).is_some() {
            return Some((day_month(today, n, month(c)?)?, 3));
        }
        return Some((day_month(today, n, month(b)?)?, 2));
    }
    Some((day_month(today, b.parse().ok()?, month(a)?)?, 2))
}

fn time_of(s: &str) -> Option<NaiveTime> {
    if matches!(s, "meio-dia" | "noon") {
        return NaiveTime::from_hms_opt(12, 0, 0);
    }
    let (body, shift) = match (s.strip_suffix("pm"), s.strip_suffix("am")) {
        (Some(b), _) => (b, Some(12)),
        (_, Some(b)) => (b, Some(0)),
        _ => (s, None),
    };
    let (h, m) = match body.split_once([':', 'h']) {
        Some((h, "")) if body.ends_with('h') => (h, 0),
        Some((h, m)) if m.len() == 2 => (h, m.parse().ok()?),
        None if shift.is_some() => (body, 0),
        _ => return None,
    };
    let h: u32 = h.parse().ok()?;
    match shift {
        Some(_) if !(1..=12).contains(&h) => None,
        Some(s) => NaiveTime::from_hms_opt(h % 12 + s, m, 0),
        None => NaiveTime::from_hms_opt(h, m, 0),
    }
}

/// "45min", "2h", "1h30", "1h30min" em minutos.
fn compact_minutes(s: &str) -> Option<u32> {
    let s = ["minutos", "minutes", "mins", "min"].iter().find_map(|u| s.strip_suffix(u).map(|b| (b, true))).unwrap_or((s, false));
    let n = match s.0.split_once('h') {
        Some((h, m)) => {
            let m = if m.is_empty() { 0 } else { m.parse().ok()? };
            h.parse::<u32>().ok()?.checked_mul(60)?.checked_add(m)?
        }
        None if s.1 => s.0.parse().ok()?,
        None => return None,
    };
    (1..=MAX_MINUTES).contains(&n).then_some(n)
}

fn minutes_at(w: &[String], i: usize) -> Option<(u32, usize)> {
    if let Some(n) = compact_minutes(at(w, i)) {
        return Some((n, 1));
    }
    let n: u32 = at(w, i).parse().ok().filter(|n| *n > 0)?;
    let total = match at(w, i + 1) {
        "min" | "mins" | "minuto" | "minutos" | "minute" | "minutes" => n,
        "h" | "hora" | "horas" | "hour" | "hours" => n.checked_mul(60)?,
        _ => return None,
    };
    (total <= MAX_MINUTES).then_some((total, 2))
}

pub fn parse_minutes(s: &str) -> Option<u32> {
    let w: Vec<String> = fold(s).split_whitespace().map(String::from).collect();
    minutes_at(&w, 0).filter(|(_, n)| *n == w.len()).map(|(m, _)| m)
}

pub fn parse_time(s: &str) -> Option<NaiveTime> {
    time_of(&fold(s.trim()))
}

pub fn parse_date(s: &str, today: NaiveDate, mdy: bool) -> Option<NaiveDate> {
    let w: Vec<String> = fold(s).split_whitespace().map(String::from).collect();
    date_at(&w, 0, today, mdy).filter(|(_, n)| *n == w.len()).map(|(d, _)| d)
}

fn repeat_at(w: &[String], i: usize, today: NaiveDate) -> Option<(String, Option<NaiveDate>, usize)> {
    let simple = |r: &str| Some((r.to_string(), None, 1));
    match at(w, i) {
        "diariamente" | "daily" => return simple("day:1"),
        "semanalmente" | "weekly" => return simple("week:1"),
        "mensalmente" | "monthly" => return simple("month:1"),
        "anualmente" | "yearly" => return simple("year:1"),
        _ => {}
    }
    let mut k = match at(w, i) {
        "todo" | "toda" | "todos" | "todas" | "every" | "each" => i + 1,
        "a" if at(w, i + 1) == "cada" => i + 2,
        _ => return None,
    };
    if matches!(at(w, k), "o" | "a" | "os" | "as") {
        k += 1;
    }
    if let Some(wd) = weekday(at(w, k)) {
        let feira = (at(w, k + 1) == "feira") as usize;
        return Some(("week:1".into(), Some(next_weekday(today, wd)), k + 1 + feira - i));
    }
    if matches!(at(w, k), "weekday" | "weekdays") {
        return Some(("weekday".into(), None, k + 1 - i));
    }
    if matches!((at(w, k), at(w, k + 1)), ("dia", "util") | ("dias", "uteis")) {
        return Some(("weekday".into(), None, k + 2 - i));
    }
    if at(w, k) == "dia" {
        if let Some((n, d)) = at(w, k + 1).parse::<u32>().ok().and_then(|n| Some((n, next_month_day(today, n)?))) {
            return Some((format!("month:1@{n}"), Some(d), k + 2 - i));
        }
    }
    if let Some(u) = unit(at(w, k)) {
        return Some((format!("{u}:1"), None, k + 1 - i));
    }
    let n = step(at(w, k))?;
    Some((format!("{}:{n}", unit(at(w, k + 1))?), None, k + 2 - i))
}

pub fn parse_repeat(s: &str, today: NaiveDate) -> Option<(String, Option<NaiveDate>)> {
    let w: Vec<String> = fold(s).split_whitespace().map(String::from).collect();
    if let Some((r, d, n)) = repeat_at(&w, 0, today) {
        return (n == w.len()).then_some((r, d));
    }
    valid_repeat(s.trim()).then(|| (s.trim().to_string(), None))
}

fn split_rule(rule: &str) -> Option<(&str, u32, Option<u32>)> {
    let (u, rest) = rule.split_once(':')?;
    let (n, day) = match rest.split_once('@') {
        Some((n, d)) => (n, Some(d.parse().ok().filter(|d| (1..=31).contains(d))?)),
        None => (rest, None),
    };
    unit(u).filter(|x| *x == u)?;
    Some((u, step(n)?, day))
}

pub fn valid_repeat(rule: &str) -> bool {
    rule == "weekday" || split_rule(rule).is_some()
}

fn advance(rule: &str, from: NaiveDate) -> Option<NaiveDate> {
    if rule == "weekday" {
        return Some(from + Days::new(match from.weekday() {
            Weekday::Fri => 3,
            Weekday::Sat => 2,
            _ => 1,
        }));
    }
    let (u, n, day) = split_rule(rule)?;
    let next = add_units(from, n, u);
    // Dia 31 cai no último dia dos meses curtos e volta para 31 depois.
    Some(day.map_or(next, |day| (1..=day).rev().find_map(|d| next.with_day(d)).unwrap_or(next)))
}

/// Próxima ocorrência depois de `today`, pulando as que passaram.
pub fn next_due(rule: &str, from: NaiveDate, today: NaiveDate) -> Option<NaiveDate> {
    let mut d = advance(rule, from)?;
    while d <= today {
        d = advance(rule, d)?;
    }
    Some(d)
}

fn priority_of(s: &str) -> Option<u8> {
    Some(match s {
        "!1" | "p1" | "!alta" | "!high" => 1,
        "!2" | "p2" | "!media" | "!medium" => 2,
        "!3" | "p3" | "!baixa" | "!low" => 3,
        _ => return None,
    })
}

fn project_at<'a>(w: &[String], i: usize, projects: &[&'a str]) -> Option<(&'a str, usize)> {
    let first = at(w, i).strip_prefix('#')?;
    projects
        .iter()
        .filter_map(|p| {
            let parts: Vec<String> = fold(p).split_whitespace().map(String::from).collect();
            let ok = parts.first().is_some_and(|f| f == first) && (1..parts.len()).all(|k| at(w, i + k) == parts[k]);
            ok.then_some((*p, parts.len()))
        })
        .max_by_key(|(_, n)| *n)
}

fn label_of(raw: &str) -> Option<String> {
    let l = raw.strip_prefix('@')?.trim_end_matches([',', ';', '.']);
    l.chars().next().filter(|c| c.is_alphanumeric()).map(|_| l.to_lowercase())
}

pub fn parse(text: &str, now: NaiveDateTime, mdy: bool, projects: &[&str]) -> Quick {
    let today = now.date();
    let (raw, w) = words(text);
    let mut q = Quick::default();
    let mut keep = vec![true; raw.len()];
    let mut i = 0;
    while i < raw.len() {
        let word = w[i].as_str();
        let mut used = 0;
        let mut dated = false;
        if let Some((p, n)) = project_at(&w, i, projects).filter(|_| q.project.is_none()) {
            q.project = Some(p.to_string());
            used = n;
        } else if let Some(l) = label_of(raw[i]).filter(|_| word != "\"") {
            if !q.labels.contains(&l) {
                q.labels.push(l);
            }
            used = 1;
        } else if let Some(p) = priority_of(word) {
            q.priority = p;
            used = 1;
        } else if let Some((m, n)) = minutes_at(&w, i + 1)
            .filter(|(_, n)| matches!(word, "lembrar" | "lembrete" | "avisar" | "remind") && matches!(at(&w, i + 1 + n), "antes" | "before"))
        {
            q.remind = Some(m);
            used = n + 2;
        } else if let Some((m, n)) = minutes_at(&w, i + 1).filter(|_| matches!(word, "por" | "durante" | "for")) {
            q.duration = m;
            used = n + 1;
        } else if let Some((r, d, n)) = repeat_at(&w, i, today).filter(|_| q.repeat.is_empty()) {
            q.repeat = r;
            q.due = d.or(q.due);
            used = n;
        } else if let Some((d, n)) = matches!(word, "ate" | "by" | "until")
            .then(|| {
                let skip = matches!(at(&w, i + 1), "o" | "a") as usize;
                date_at(&w, i + 1 + skip, today, mdy).map(|(d, n)| (d, n + 1 + skip))
            })
            .flatten()
        {
            q.deadline = Some(d);
            used = n;
        } else if let Some((d, n)) = date_at(&w, i, today, mdy).filter(|_| q.due.is_none()) {
            q.due = Some(d);
            used = n;
            dated = true;
        } else if let Some(t) = time_of(word).filter(|_| q.time.is_none()) {
            q.time = Some(t);
            used = 1;
            dated = true;
        } else if let Some((m, n)) = minutes_at(&w, i).filter(|_| q.duration == 0 && !word.contains('h') && !at(&w, i + 1).starts_with('h')) {
            q.duration = m;
            used = n;
        }
        for k in keep.iter_mut().skip(i).take(used) {
            *k = false;
        }
        if dated && i > 0 && keep[i - 1] && matches!(w[i - 1].as_str(), "na" | "no" | "as" | "on" | "at" | "para" | "pra") {
            keep[i - 1] = false;
        }
        i += used.max(1);
    }
    q.title = raw.iter().zip(&keep).filter(|(_, k)| **k).map(|(r, _)| *r).collect::<Vec<_>>().join(" ");
    let quotes = q.title.matches('"').count();
    if quotes >= 2 && quotes % 2 == 0 {
        q.title = q.title.replace('"', "");
    }
    if q.title.trim().is_empty() {
        return Quick { title: text.trim().into(), ..Default::default() };
    }
    if q.due.is_none() && q.time.is_some() {
        q.due = Some(if q.time.unwrap() > now.time() { today } else { today + Days::new(1) });
    }
    if q.due.is_none() && !q.repeat.is_empty() {
        let weekend = matches!(today.weekday(), Weekday::Sat | Weekday::Sun);
        q.due = Some(if q.repeat == "weekday" && weekend { next_weekday(today, Weekday::Mon) } else { today });
    }
    if q.time.is_some() && q.remind.is_none() {
        q.remind = Some(0);
    }
    q
}

/// Filtro: termos separados por espaço (E), grupos por "|" (OU), "-" na frente nega.
pub fn matches(query: &str, data: &Data, t: &Stored, today: NaiveDate) -> bool {
    query.split('|').any(|group| !group.trim().is_empty() && group_matches(group, data, t, today))
}

fn group_matches(group: &str, data: &Data, t: &Stored, today: NaiveDate) -> bool {
    let (raw, w) = words(group);
    let names: Vec<&str> = data.projects.iter().map(|p| p.name.as_str()).collect();
    let due = t.due_date();
    let text = fold(&format!("{} {}", t.title, t.notes));
    let mut asked_status = false;
    let mut ok = true;
    let mut i = 0;
    while i < w.len() {
        let negate = w[i].len() > 1 && w[i].starts_with('-');
        let mut rest = w[i..].to_vec();
        if negate {
            rest[0].remove(0);
        }
        let word = rest[0].clone();
        let mut n = 1;
        let hit = if word.starts_with('#') {
            match project_at(&rest, 0, &names) {
                Some((p, k)) => {
                    n = k;
                    t.project == p
                }
                None => false,
            }
        } else if let Some(l) = label_of(raw[i].trim_start_matches('-')) {
            t.labels.iter().any(|x| fold(x) == fold(&l))
        } else if let Some(p) = priority_of(&word) {
            t.priority == p
        } else if word == "sem" && at(&rest, 1) == "data" || word == "no" && at(&rest, 1) == "date" {
            n = 2;
            due.is_none()
        } else {
            match word.as_str() {
                "hoje" | "today" => due.is_some_and(|d| d <= today),
                "amanha" | "tomorrow" => due == Some(today + Days::new(1)),
                "semana" | "week" => due.is_some_and(|d| d <= today + Days::new(7)),
                "atrasadas" | "atrasada" | "overdue" => due.is_some_and(|d| d < today) || t.deadline_date().is_some_and(|d| d < today),
                "recorrentes" | "recorrente" | "recurring" => !t.repeat.is_empty(),
                "feitas" | "feita" | "done" => {
                    asked_status = true;
                    t.done
                }
                "todas" | "all" => {
                    asked_status = true;
                    true
                }
                "\"" => text.contains(&fold(&raw[i].replace('"', ""))),
                other => text.contains(other),
            }
        };
        ok &= hit != negate;
        i += n;
    }
    ok && (asked_status || !t.done)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Segunda-feira, 21/12/2026, 10:00.
    fn now() -> NaiveDateTime {
        day(2026, 12, 21).and_hms_opt(10, 0, 0).unwrap()
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn pt(s: &str) -> Quick {
        parse(s, now(), false, &["Casa", "Casa Nova", "Trabalho"])
    }

    #[test]
    fn full_sentence() {
        let q = pt("Pagar luz amanhã às 15h #casa !alta @contas");
        assert_eq!((q.title.as_str(), q.project.as_deref(), q.priority), ("Pagar luz", Some("Casa"), 1));
        assert_eq!((q.due, q.time.unwrap().to_string()), (Some(day(2026, 12, 22)), "15:00:00".into()));
        assert_eq!((q.labels, q.remind), (vec!["contas".to_string()], Some(0)));
    }

    #[test]
    fn dates() {
        for (text, title, want) in [
            ("reunião sexta", "reunião", day(2026, 12, 25)),
            ("reunião na sexta-feira", "reunião", day(2026, 12, 25)),
            ("reunião segunda", "reunião", day(2026, 12, 28)),
            ("aluguel dia 5", "aluguel", day(2027, 1, 5)),
            ("prova 20/01", "prova", day(2027, 1, 20)),
            ("prova 20/01/2028", "prova", day(2028, 1, 20)),
            ("viagem 5 de março", "viagem", day(2027, 3, 5)),
            ("voltar em 3 dias", "voltar", day(2026, 12, 24)),
            ("ver depois de amanhã", "ver", day(2026, 12, 23)),
            ("ver semana que vem", "ver", day(2026, 12, 28)),
        ] {
            let q = pt(text);
            assert_eq!((q.title.as_str(), q.due), (title, Some(want)), "{text}");
        }
        let en = |s| parse(s, now(), true, &[]);
        assert_eq!(en("call mom next friday at 3:30pm").due, Some(day(2026, 12, 25)));
        assert_eq!(en("call mom next friday at 3:30pm").title, "call mom");
        assert_eq!(en("exam 1/20").due, Some(day(2027, 1, 20)));
        assert_eq!(en("exam jan 20").due, Some(day(2027, 1, 20)));
    }

    #[test]
    fn duration_deadline_reminder() {
        let q = pt("escrever relatório amanhã 14h30 por 1h30 até sexta lembrar 10 min antes #trabalho");
        assert_eq!(q.title, "escrever relatório");
        assert_eq!((q.duration, q.deadline, q.remind), (90, Some(day(2026, 12, 25)), Some(10)));
        assert_eq!(pt("correr 45min").duration, 45);
        assert_eq!(pt("correr 45min").title, "correr");
        // Hora que já passou hoje vai para amanhã.
        assert_eq!(pt("ligar 9h").due, Some(day(2026, 12, 22)));
        assert_eq!(pt("ligar 11h").due, Some(day(2026, 12, 21)));
    }

    #[test]
    fn repeats() {
        for (text, rule, due) in [
            ("treinar todo dia", "day:1", day(2026, 12, 21)),
            ("lixo toda quinta", "week:1", day(2026, 12, 24)),
            ("aluguel todo dia 31", "month:1@31", day(2026, 12, 31)),
            ("regar a cada 3 dias", "day:3", day(2026, 12, 21)),
            ("standup every weekday", "weekday", day(2026, 12, 21)),
            ("ponto todos os dias úteis", "weekday", day(2026, 12, 21)),
        ] {
            let q = pt(text);
            assert_eq!((q.repeat.as_str(), q.due), (rule, Some(due)), "{text}");
            assert_eq!(q.title.split(' ').count(), 1, "{text}");
        }
        let mut d = day(2027, 1, 31);
        let seq: Vec<NaiveDate> = (0..2)
            .map(|_| {
                d = next_due("month:1@31", d, d).unwrap();
                d
            })
            .collect();
        assert_eq!(seq, [day(2027, 2, 28), day(2027, 3, 31)]);
        assert_eq!(next_due("day:1", day(2026, 12, 1), day(2026, 12, 21)), Some(day(2026, 12, 22)));
        assert_eq!(next_due("weekday", day(2026, 12, 25), day(2026, 12, 25)), Some(day(2026, 12, 28)));
        assert!(!valid_repeat("day:0") && !valid_repeat("x:1") && !valid_repeat("day:99999999"));
    }

    #[test]
    fn plain_text_is_left_alone() {
        for text in ["corrigir bug #1234", "ler \"Segunda Guerra\"", "falar com ana@x.com", "todo o código", "suporte 24/7", "hoje", "comprar 3 pães", "#inexistente ver"] {
            let q = pt(text);
            assert_eq!((q.due, q.time, q.project, q.duration), (None, None, None, 0), "{text}");
        }
        assert_eq!(pt("ler \"Segunda Guerra\" amanhã").title, "ler Segunda Guerra");
        assert_eq!(pt("arrumar #casa nova").project.as_deref(), Some("Casa Nova"));
        assert_eq!(pt("hoje").title, "hoje");
    }

    #[test]
    fn absurd_numbers_do_not_panic() {
        for text in ["x em 4000000000 dias", "x por 99999999h", "x a cada 999999 anos", "x 99/99", "x dia 0", "x 01/01/4000000000", "x 25h", "x \u{130}h", "x +5 jan", "!", "@", "#", "-"] {
            pt(text);
        }
        assert_eq!(parse_minutes("1h30"), Some(90));
        assert_eq!(parse_minutes("90"), None);
        assert_eq!(parse_time("9:05").unwrap().to_string(), "09:05:00");
        assert!(parse_time("24h").is_none());
    }

    #[test]
    fn filters() {
        let mut d = Data::default();
        d.add_project("Casa Nova");
        let t = Stored {
            title: "Pintar parede".into(),
            project: "Casa Nova".into(),
            due: Some("2026-12-20".into()),
            priority: 1,
            labels: vec!["obra".into()],
            ..Default::default()
        };
        let m = |q: &str| matches(q, &d, &t, now().date());
        for yes in ["#casa nova", "@obra !alta", "atrasadas", "hoje parede", "@x | @obra", "-@x", "#casa nova pintar", "todas"] {
            assert!(m(yes), "{yes}");
        }
        for no in ["", "@x", "-@obra", "sem data", "#outro", "feitas", "!baixa", "teto", "|"] {
            assert!(!m(no), "{no}");
        }
    }
}
