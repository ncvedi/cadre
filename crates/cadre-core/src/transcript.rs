//! Speaker-attributed transcript parsing (earnings calls, expert calls).
//!
//! Recognises the common shapes: a participants list ("Corporate
//! Participants" / "Conference Call Participants" / "Executives" /
//! "Analysts") with `Name -- Title` or `Name - Company - Analyst` lines;
//! section markers ("Prepared Remarks", "Presentation", "Question-and-Answer
//! Session"); and speaker turns introduced by a line holding just a name
//! (optionally with `-- Title`), or `Name: text` on one line. Each turn is a
//! layout segment of kind `turn` whose attrs carry the speaker, their role
//! (executive, analyst, operator, expert, interviewer, unknown), title and the
//! section, so claims quoting a transcript know who said it and whether it was
//! scripted or in Q&A.

use std::collections::HashMap;

use serde::Serialize;

use crate::layout::{Document, Segment, SegmentKind};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Turn {
    pub speaker: String,
    pub role: String,
    pub title: Option<String>,
    pub section: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Transcript {
    pub document: Document,
    pub turns: Vec<Turn>,
    pub participants: HashMap<String, (String, Option<String>)>,
}

fn section_of(line: &str) -> Option<&'static str> {
    let l = line
        .trim()
        .trim_matches(|c: char| c == '=' || c == '-' || c == '*' || c == '#')
        .trim()
        .to_lowercase();
    match l.as_str() {
        "prepared remarks" | "presentation" | "prepared remarks:" | "management remarks"
        | "opening remarks" => Some("prepared_remarks"),
        "question-and-answer session"
        | "questions and answers"
        | "question and answer session"
        | "q&a"
        | "questions & answers"
        | "question-and-answer"
        | "q&a session"
        | "questions and answers:" => Some("qa"),
        _ => None,
    }
}

fn participants_header(line: &str) -> Option<&'static str> {
    let l = line
        .trim()
        .trim_matches(|c: char| c == '=' || c == '-' || c == '*' || c == ':')
        .trim()
        .to_lowercase();
    match l.as_str() {
        "corporate participants"
        | "company participants"
        | "executives"
        | "company representatives" => Some("executive"),
        "conference call participants" | "analysts" | "other participants" => Some("analyst"),
        "call participants" | "participants" => Some("unknown"),
        _ => None,
    }
}

/// Role from a title or label.
pub fn infer_role(name: &str, title: Option<&str>) -> String {
    let n = name.to_lowercase();
    if n == "operator" || n.starts_with("operator") {
        return "operator".into();
    }
    if n == "expert" || n.starts_with("expert") || n.starts_with("former ") {
        return "expert".into();
    }
    if n == "interviewer"
        || n == "client"
        || n.starts_with("analyst") && title.is_none()
        || n == "moderator"
        || n == "host"
    {
        return if n == "analyst" {
            "analyst".into()
        } else {
            "interviewer".into()
        };
    }
    let t = title.unwrap_or("").to_lowercase();
    if t.contains("analyst") || t.contains("research") && !t.contains("investor") {
        return "analyst".into();
    }
    if [
        "chief",
        "ceo",
        "cfo",
        "coo",
        "cto",
        "president",
        "officer",
        "vice president",
        "vp",
        "director",
        "head of",
        "investor relations",
        "treasurer",
        "chairman",
        "founder",
        "general manager",
        "svp",
        "evp",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return "executive".into();
    }
    if t.contains("expert") || t.contains("former") {
        return "expert".into();
    }
    "unknown".into()
}

/// Split "Name -- Title", "Name - Company - Analyst", "Name, Title" into parts.
fn split_name_title(s: &str) -> (String, Option<String>) {
    for sep in [" -- ", " — ", " – ", " - "] {
        if let Some(i) = s.find(sep) {
            let name = s[..i].trim().to_string();
            let title = s[i + sep.len()..].trim().to_string();
            return (name, (!title.is_empty()).then_some(title));
        }
    }
    if let Some(i) = s.find(", ") {
        return (
            s[..i].trim().to_string(),
            Some(s[i + 2..].trim().to_string()),
        );
    }
    if let (Some(a), Some(b)) = (s.find('('), s.rfind(')')) {
        if a < b {
            return (
                s[..a].trim().to_string(),
                Some(s[a + 1..b].trim().to_string()),
            );
        }
    }
    (s.trim().to_string(), None)
}

fn looks_like_name(s: &str) -> bool {
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.is_empty() || words.len() > 5 || s.len() > 60 {
        return false;
    }
    if s.ends_with('.') || s.ends_with('?') || s.ends_with(',') {
        return false;
    }
    let lower = s.to_lowercase();
    if [
        "operator",
        "expert",
        "interviewer",
        "client",
        "moderator",
        "analyst",
        "host",
        "unidentified analyst",
        "unidentified participant",
    ]
    .contains(&lower.as_str())
    {
        return true;
    }
    words.iter().all(|w| {
        let c = w.chars().next().unwrap_or('a');
        c.is_uppercase()
            || w.len() <= 3 && w.chars().all(|c| c.is_lowercase())
            || w.starts_with('(')
    }) && words
        .iter()
        .filter(|w| w.chars().next().is_some_and(char::is_uppercase))
        .count()
        >= 1
}

/// Parse a transcript into a layout document with one `turn` segment per
/// speaker turn (and heading segments for speaker and section lines).
pub fn parse(text: &str) -> Transcript {
    let lines: Vec<&str> = text.lines().collect();
    let mut participants: HashMap<String, (String, Option<String>)> = HashMap::new();

    // Pass 1: participants lists.
    let mut role_block: Option<&str> = None;
    for l in &lines {
        let t = l.trim();
        if let Some(r) = participants_header(t) {
            role_block = Some(r);
            continue;
        }
        if t.is_empty() {
            continue;
        }
        if section_of(t).is_some() {
            role_block = None;
            continue;
        }
        if let Some(r) = role_block {
            let item = t.trim_start_matches(['*', '-', '•', ' ']);
            let (name, title) = split_name_title(item);
            if looks_like_name(&name) && (title.is_some() || r != "unknown") {
                let role = match r {
                    "unknown" => infer_role(&name, title.as_deref()),
                    r => {
                        let inferred = infer_role(&name, title.as_deref());
                        if inferred == "unknown" {
                            r.to_string()
                        } else {
                            inferred
                        }
                    }
                };
                participants.insert(name.to_lowercase(), (role, title));
            } else {
                role_block = None;
            }
        }
    }

    // Pass 2: turns.
    let mut turns: Vec<Turn> = vec![];
    let mut section = "prepared_remarks".to_string();
    let mut current: Option<Turn> = None;
    let mut in_participants = false;
    let push = |turns: &mut Vec<Turn>, cur: &mut Option<Turn>| {
        if let Some(t) = cur.take() {
            if !t.text.trim().is_empty() {
                turns.push(t);
            }
        }
    };
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        if participants_header(t).is_some() {
            in_participants = true;
            continue;
        }
        if let Some(s) = section_of(t) {
            push(&mut turns, &mut current);
            section = s.to_string();
            in_participants = false;
            continue;
        }
        if t.is_empty() {
            if let Some(c) = current.as_mut() {
                if !c.text.ends_with("\n\n") && !c.text.is_empty() {
                    c.text.push('\n');
                }
            }
            continue;
        }
        if in_participants {
            let (name, _) = split_name_title(t.trim_start_matches(['*', '-', '•', ' ']));
            if participants.contains_key(&name.to_lowercase()) {
                continue;
            }
            in_participants = false;
        }
        // "Name: text" on one line.
        if let Some(c) = t.find(':') {
            let head = &t[..c];
            let (name, title) = split_name_title(head);
            if c < 60
                && looks_like_name(&name)
                && (participants.contains_key(&name.to_lowercase())
                    || title.is_some()
                    || infer_role(&name, None) != "unknown")
            {
                push(&mut turns, &mut current);
                let (role, ptitle) = participants
                    .get(&name.to_lowercase())
                    .cloned()
                    .unwrap_or_else(|| (infer_role(&name, title.as_deref()), None));
                current = Some(Turn {
                    speaker: name,
                    role,
                    title: title.or(ptitle),
                    section: section.clone(),
                    text: t[c + 1..].trim().to_string(),
                });
                continue;
            }
        }
        // A speaker line: a name (optionally -- title) on its own, followed by text.
        let (name, title) = split_name_title(t);
        let known = participants.contains_key(&name.to_lowercase());
        let next_is_text = lines
            .get(i + 1)
            .map(|n| !n.trim().is_empty())
            .unwrap_or(false)
            || lines.get(i + 2).is_some();
        if looks_like_name(&name)
            && next_is_text
            && (known || title.is_some() || infer_role(&name, None) != "unknown")
            && t.len() < 120
        {
            push(&mut turns, &mut current);
            let (role, ptitle) = participants
                .get(&name.to_lowercase())
                .cloned()
                .unwrap_or_else(|| (infer_role(&name, title.as_deref()), None));
            current = Some(Turn {
                speaker: name,
                role,
                title: title.or(ptitle),
                section: section.clone(),
                text: String::new(),
            });
            continue;
        }
        match current.as_mut() {
            Some(c) => {
                if !c.text.is_empty() && !c.text.ends_with('\n') {
                    c.text.push(' ');
                }
                c.text.push_str(t);
            }
            None => {
                current = Some(Turn {
                    speaker: "Unattributed".into(),
                    role: "unknown".into(),
                    title: None,
                    section: section.clone(),
                    text: t.to_string(),
                });
            }
        }
    }
    push(&mut turns, &mut current);

    // Build the document: "Speaker — Title (role, section)" heading, then the turn text.
    let mut text_out = String::new();
    let mut chars = 0usize;
    let mut segments = vec![];
    let add = |s: &str, text_out: &mut String, chars: &mut usize| -> (usize, usize) {
        let start = *chars;
        text_out.push_str(s);
        *chars += s.chars().count();
        (start, *chars)
    };
    let mut last_section = String::new();
    for t in &mut turns {
        t.text = t
            .text
            .split('\n')
            .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if t.section != last_section {
            let label = if t.section == "qa" {
                "Question-and-Answer Session"
            } else {
                "Prepared Remarks"
            };
            let (a, b) = add(label, &mut text_out, &mut chars);
            segments.push(Segment {
                kind: SegmentKind::Heading,
                page: 1,
                char_start: a,
                char_end: b,
                cell: None,
                bbox: None,
                attrs: serde_json::json!({"section": t.section}),
            });
            add("\n", &mut text_out, &mut chars);
            last_section = t.section.clone();
        }
        let header = match &t.title {
            Some(ti) => format!("{} — {}", t.speaker, ti),
            None => t.speaker.clone(),
        };
        let (a, b) = add(&header, &mut text_out, &mut chars);
        segments.push(Segment {
            kind: SegmentKind::Heading,
            page: 1,
            char_start: a,
            char_end: b,
            cell: None,
            bbox: None,
            attrs: serde_json::json!({"speaker": t.speaker}),
        });
        add("\n", &mut text_out, &mut chars);
        let (a, b) = add(&t.text, &mut text_out, &mut chars);
        segments.push(Segment {
            kind: SegmentKind::Turn,
            page: 1,
            char_start: a,
            char_end: b,
            cell: None,
            bbox: None,
            attrs: serde_json::json!({"speaker": t.speaker, "role": t.role, "title": t.title, "section": t.section}),
        });
        add("\n\n", &mut text_out, &mut chars);
    }
    Transcript {
        document: Document {
            text: text_out,
            segments,
            pages: 1,
        },
        turns,
        participants,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CALL: &str = "Acme Robotics Q3 2026 Earnings Call\n\
\n\
Corporate Participants\n\
Jane Smith -- Chief Executive Officer\n\
Raj Patel -- Chief Financial Officer\n\
\n\
Conference Call Participants\n\
Tom Lee -- Morgan Stanley -- Analyst\n\
\n\
Prepared Remarks\n\
Operator\n\
Good day and welcome to the Acme Robotics third quarter call.\n\
\n\
Jane Smith -- Chief Executive Officer\n\
Thank you. Data center robotics bookings grew 40% year over year.\n\
We expect continued strength.\n\
\n\
Raj Patel\n\
Revenue was $1,250 million and gross margin was 56%.\n\
\n\
Question-and-Answer Session\n\
Tom Lee -- Morgan Stanley -- Analyst\n\
How durable is hyperscaler demand into next year?\n\
\n\
Jane Smith\n\
Our backlog covers most of next year.\n";

    #[test]
    fn earnings_call_turns_roles_and_sections() {
        let t = parse(CALL);
        let who: Vec<(&str, &str, &str)> = t
            .turns
            .iter()
            .map(|x| (x.speaker.as_str(), x.role.as_str(), x.section.as_str()))
            .collect();
        assert_eq!(
            who,
            vec![
                ("Unattributed", "unknown", "prepared_remarks"),
                ("Operator", "operator", "prepared_remarks"),
                ("Jane Smith", "executive", "prepared_remarks"),
                ("Raj Patel", "executive", "prepared_remarks"),
                ("Tom Lee", "analyst", "qa"),
                ("Jane Smith", "executive", "qa"),
            ],
            "{:#?}",
            t.turns
        );
        assert_eq!(t.turns[3].title.as_deref(), Some("Chief Financial Officer"));
        let d = &t.document;
        assert!(d
            .text
            .contains("Revenue was $1,250 million and gross margin was 56%."));
        let at = d.text.find("$1,250").unwrap();
        let start = d.text[..at].chars().count();
        let seg = crate::layout::locate(&d.segments, start, start + 6).unwrap();
        assert_eq!(seg.kind, SegmentKind::Turn);
        assert_eq!(seg.attrs["speaker"], "Raj Patel");
        assert_eq!(seg.attrs["section"], "prepared_remarks");
    }

    #[test]
    fn expert_call_colon_style() {
        let t = parse("Interviewer: What lead times are you seeing on transformers?\nExpert: Roughly 120 weeks for large units.\nInterviewer: Has that improved?\nExpert: Not yet.");
        assert_eq!(t.turns.len(), 4);
        assert_eq!(t.turns[1].role, "expert");
        assert_eq!(t.turns[0].role, "interviewer");
        assert!(t.turns[1].text.contains("120 weeks"));
    }
}
