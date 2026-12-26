use crate::data::{Data, Stored};
use chrono::{Local, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Utc};

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\r', "").replace('\n', "\\n")
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(c) => out.push(c),
                None => {}
            },
            c => out.push(c),
        }
    }
    out
}

/// Linhas de até 75 bytes, como pede a RFC 5545.
fn fold_line(line: &str) -> String {
    let mut out = String::new();
    let mut used = 0;
    for c in line.chars() {
        if used + c.len_utf8() > 73 {
            out.push_str("\r\n ");
            used = 1;
        }
        out.push(c);
        used += c.len_utf8();
    }
    out + "\r\n"
}

fn rrule(rule: &str) -> Option<String> {
    if rule == "weekday" {
        return Some("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR".into());
    }
    let (unit, rest) = rule.split_once(':')?;
    let (n, day) = rest.split_once('@').map_or((rest, None), |(n, d)| (n, Some(d)));
    let freq = match unit {
        "day" => "DAILY",
        "week" => "WEEKLY",
        "month" => "MONTHLY",
        _ => "YEARLY",
    };
    Some(format!("FREQ={freq};INTERVAL={n}{}", day.map(|d| format!(";BYMONTHDAY={d}")).unwrap_or_default()))
}

fn repeat_from(rrule: &str) -> String {
    let get = |k: &str| rrule.split(';').find_map(|p| p.split_once('=').filter(|(key, _)| *key == k)).map(|(_, v)| v);
    // Repetição com fim definido não tem equivalente aqui: entra só a primeira ocorrência.
    if get("UNTIL").is_some() || get("COUNT").is_some() {
        return String::new();
    }
    let unit = match get("FREQ") {
        Some("DAILY") => "day",
        Some("WEEKLY") if get("BYDAY") == Some("MO,TU,WE,TH,FR") => return "weekday".into(),
        Some("WEEKLY") => "week",
        Some("MONTHLY") => "month",
        Some("YEARLY") => "year",
        _ => return String::new(),
    };
    let day = get("BYMONTHDAY").filter(|_| unit == "month").map(|d| format!("@{d}")).unwrap_or_default();
    let rule = format!("{unit}:{}{day}", get("INTERVAL").unwrap_or("1"));
    if crate::quick::valid_repeat(&rule) { rule } else { String::new() }
}

pub fn export(data: &Data) -> String {
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut out = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//to-dolis//PT\r\n");
    for t in data.tasks.iter().filter(|t| !t.done && !data.is_hidden(t)) {
        let Some(due) = t.due_date() else { continue };
        let mut lines = vec!["BEGIN:VEVENT".to_string(), format!("UID:{}@to-dolis", t.id), format!("DTSTAMP:{stamp}")];
        match t.due_at() {
            Some(at) => {
                lines.push(format!("DTSTART:{}", at.format("%Y%m%dT%H%M%S")));
                let end = at + TimeDelta::minutes(if t.duration > 0 { t.duration as i64 } else { 30 });
                lines.push(format!("DTEND:{}", end.format("%Y%m%dT%H%M%S")));
            }
            None => lines.push(format!("DTSTART;VALUE=DATE:{}", due.format("%Y%m%d"))),
        }
        lines.push(format!("SUMMARY:{}", escape(&t.title)));
        if !t.notes.is_empty() {
            lines.push(format!("DESCRIPTION:{}", escape(&t.notes)));
        }
        lines.extend(rrule(&t.repeat).filter(|_| !t.repeat.is_empty()).map(|r| format!("RRULE:{r}")));
        lines.push("END:VEVENT".into());
        lines.iter().for_each(|l| out.push_str(&fold_line(l)));
    }
    out + "END:VCALENDAR\r\n"
}

/// (data, hora) no fuso local. `TZID` é lido como hora local.
fn moment(value: &str) -> Option<(NaiveDate, Option<NaiveDateTime>)> {
    if let Some(utc) = value.strip_suffix('Z') {
        let at = NaiveDateTime::parse_from_str(utc, "%Y%m%dT%H%M%S").ok()?;
        let local = Utc.from_utc_datetime(&at).with_timezone(&Local).naive_local();
        return Some((local.date(), Some(local)));
    }
    if let Ok(at) = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S") {
        return Some((at.date(), Some(at)));
    }
    NaiveDate::parse_from_str(value, "%Y%m%d").ok().map(|d| (d, None))
}

/// Eventos do arquivo como tarefas. Os que já passaram e não se repetem ficam de fora.
pub fn import(text: &str, project: &str, today: NaiveDate) -> Vec<Stored> {
    let text = text.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
    let mut out = Vec::new();
    let mut current: Option<(Stored, Option<NaiveDateTime>)> = None;
    let mut alarm = false;
    for line in text.lines() {
        let Some((head, value)) = line.split_once(':') else { continue };
        match (head.split(';').next().unwrap_or_default(), current.as_mut()) {
            ("BEGIN", _) if value == "VEVENT" => current = Some((Stored { project: project.into(), ..Default::default() }, None)),
            ("BEGIN", _) if value == "VALARM" => alarm = true,
            ("END", _) if value == "VALARM" => alarm = false,
            ("END", Some(_)) if value == "VEVENT" => {
                let (mut t, _) = current.take().unwrap();
                let Some(due) = t.due_date().filter(|_| !t.title.trim().is_empty()) else { continue };
                if due < today {
                    match crate::quick::next_due(&t.repeat, due, today - chrono::Days::new(1)) {
                        Some(next) => t.due = Some(next.to_string()),
                        None => continue,
                    }
                }
                out.push(t);
            }
            _ if alarm => {}
            ("SUMMARY", Some((t, _))) => t.title = unescape(value).replace('\n', " ").trim().into(),
            ("DESCRIPTION", Some((t, _))) => t.notes = unescape(value),
            ("RRULE", Some((t, _))) => t.repeat = repeat_from(value),
            ("DTSTART", Some((t, start))) => {
                if let Some((d, at)) = moment(value) {
                    t.due = Some(d.to_string());
                    t.time = at.map(|a| a.format("%H:%M").to_string());
                    t.remind = at.map(|_| 0);
                    *start = at;
                }
            }
            ("DTEND", Some((t, Some(start)))) => {
                if let Some((_, Some(end))) = moment(value) {
                    t.duration = (end - *start).num_minutes().clamp(0, 24 * 60) as u32;
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut d = Data::default();
        d.push_task(Stored {
            title: format!("Reunião, com vírgula; e {}", "ç".repeat(80)),
            notes: "linha 1\nlinha 2".into(),
            due: Some("2026-12-21".into()),
            time: Some("15:00".into()),
            duration: 90,
            repeat: "month:1@21".into(),
            remind: Some(0),
            ..Default::default()
        });
        d.push_task(Stored { title: "sem hora".into(), due: Some("2026-12-22".into()), ..Default::default() });
        d.push_task(Stored { title: "sem data".into(), ..Default::default() });
        let text = export(&d);
        assert!(text.lines().all(|l| l.len() <= 75));
        let back = import(&text, "", NaiveDate::from_ymd_opt(2026, 12, 1).unwrap());
        assert_eq!(back.len(), 2);
        for (a, b) in back.iter().zip(&d.tasks) {
            assert_eq!(*a, Stored { id: 0, ..b.clone() });
        }
    }

    #[test]
    fn past_events_are_skipped_or_advanced() {
        let ev = |rule: &str| format!("BEGIN:VEVENT\nSUMMARY:x\nDTSTART;TZID=America/Sao_Paulo:20260105T090000\n{rule}BEGIN:VALARM\nDESCRIPTION:lixo\nEND:VALARM\nEND:VEVENT\n");
        let today = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        assert!(import(&ev(""), "", today).is_empty());
        let t = import(&ev("RRULE:FREQ=WEEKLY;BYDAY=MO\n"), "P", today);
        assert_eq!((t[0].due.as_deref(), t[0].time.as_deref(), t[0].notes.as_str()), (Some("2026-12-21"), Some("09:00"), ""));
    }
}
