// TODO: real static files
use std::fmt::Write;

use super::summary::{BattlesCount, CommentRow, Summary};

const STYLE: &str = "
body { font-family: system-ui, sans-serif; margin: 2rem auto; max-width: 70rem; padding: 0 1rem;
       color: #222; background: #fafafa; }
h1 { margin-bottom: 0.2rem; }
h2 { margin-top: 2.5rem; border-bottom: 1px solid #ddd; padding-bottom: 0.3rem; }
.tiles { display: flex; flex-wrap: wrap; gap: 1rem; margin-top: 1.5rem; }
.tile { background: #fff; border: 1px solid #ddd; border-radius: 6px; padding: 0.8rem 1.2rem;
        min-width: 8rem; }
.tile .value { font-size: 1.8rem; font-weight: bold; }
.tile .name, .weak { color: #777; font-size: 0.9rem; }
table { border-collapse: collapse; width: 100%; background: #fff; }
th, td { text-align: left; padding: 0.35rem 0.6rem; border-bottom: 1px solid #eee;
         vertical-align: top; }
td.n, th.n { text-align: right; font-variant-numeric: tabular-nums; }
.comment { background: #fff; border: 1px solid #ddd; border-radius: 6px; padding: 0.8rem 1rem;
           margin-bottom: 0.8rem; }
.comment p { white-space: pre-wrap; margin: 0.5rem 0 0; }
.finished { color: #2a7a2a; } .aborted { color: #a66a00; } .failed { color: #b22; }
";

pub fn render(summary: &Summary) -> String {
    let mut html = String::new();
    let _ = write_page(&mut html, summary);
    html
}

fn write_page(html: &mut String, summary: &Summary) -> std::fmt::Result {
    write!(
        html,
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>Open Combat players feedback</title><style>{STYLE}</style></head><body>\
         <h1>Open Combat players feedback</h1>\
         <div class=\"weak\">Anonymous usage reports and comments sent by players</div>"
    )?;

    html.push_str("<div class=\"tiles\">");
    let battles = &summary.battles;
    for (name, value) in [
        ("Game runs", summary.reports),
        ("Crashed runs", summary.crashes),
        ("Battles", battles.started),
        ("Finished", battles.finished),
        ("Left before end", battles.aborted),
        ("Battle crashes", battles.failed),
        ("Comments", summary.comments),
    ] {
        write!(
            html,
            "<div class=\"tile\"><div class=\"value\">{value}</div>\
             <div class=\"name\">{name}</div></div>"
        )?;
    }
    html.push_str("</div>");

    write_comments(html, &summary.last_comments)?;

    html.push_str("<h2>Scenarios</h2>");
    table(
        html,
        &[
            "Mod",
            "Battle",
            "Scenario",
            "#Played",
            "#Finished",
            "#Left",
            "#Crashed",
            "#Comments",
        ],
        summary.scenarios.iter().map(|s| {
            let mut cells = vec![escape(&s.mod_name), escape(&s.battle), escape(&s.scenario)];
            cells.extend(count_cells(&s.count));
            cells.push(s.comments.to_string());
            cells
        }),
    )?;

    html.push_str("<h2>Game modes</h2>");
    table(
        html,
        &["Mode", "#Played", "#Finished", "#Left", "#Crashed"],
        summary.modes.iter().map(|(mode, count)| {
            let mut cells = vec![escape(mode)];
            cells.extend(count_cells(count));
            cells
        }),
    )?;

    html.push_str("<h2>Versions</h2>");
    table(
        html,
        &["Version", "#Runs", "#Crashed", "#Comments"],
        summary.versions.iter().map(|v| {
            vec![
                escape(&v.version),
                v.reports.to_string(),
                v.crashes.to_string(),
                v.comments.to_string(),
            ]
        }),
    )?;

    html.push_str("<h2>Platforms</h2>");
    table(
        html,
        &["Platform", "#Runs"],
        summary
            .platforms
            .iter()
            .map(|(platform, count)| vec![escape(platform), count.to_string()]),
    )?;

    html.push_str("<h2>Most frequent errors</h2>");
    table(
        html,
        &["Message", "#Seen"],
        summary
            .errors
            .iter()
            .map(|(message, count)| vec![escape(message), count.to_string()]),
    )?;

    html.push_str("</body></html>");
    Ok(())
}

fn write_comments(html: &mut String, comments: &[CommentRow]) -> std::fmt::Result {
    html.push_str("<h2>Last comments</h2>");
    if comments.is_empty() {
        html.push_str("<p class=\"weak\">No comment yet</p>");
    }
    for comment in comments {
        html.push_str("<div class=\"comment\"><div class=\"weak\">");
        // Date and time, without seconds fraction and offset (always UTC)
        let date = comment
            .received_at
            .get(..16)
            .unwrap_or(&comment.received_at);
        write!(
            html,
            "{} UTC · v{} · {}",
            escape(&date.replace('T', " ")),
            escape(&comment.version),
            escape(&comment.os)
        )?;
        if let (Some(battle), Some(scenario)) = (&comment.battle, &comment.scenario) {
            write!(html, " · <b>{}</b> / {}", escape(battle), escape(scenario))?;
            for detail in [&comment.mod_name, &comment.map, &comment.mode]
                .into_iter()
                .flatten()
            {
                write!(html, " · {}", escape(detail))?;
            }
            if let Some(outcome) = &comment.outcome {
                // Outcome is a known word (finished, aborted, failed): a class name
                let outcome = escape(outcome);
                write!(html, " · <span class=\"{outcome}\">{outcome}</span>")?;
            }
        }
        let cut = if comment.cut { "…" } else { "" };
        write!(html, "</div><p>{}{cut}</p></div>", escape(&comment.text))?;
    }
    Ok(())
}

fn count_cells(count: &BattlesCount) -> [String; 4] {
    [count.started, count.finished, count.aborted, count.failed].map(|n| n.to_string())
}

/// Table with `headers` (numeric columns start with `#`) and `rows` (already escaped cells)
fn table(
    html: &mut String,
    headers: &[&str],
    rows: impl Iterator<Item = Vec<String>>,
) -> std::fmt::Result {
    let numeric: Vec<bool> = headers.iter().map(|h| h.starts_with('#')).collect();
    let class = |i: usize| if numeric[i] { " class=\"n\"" } else { "" };

    html.push_str("<table><tr>");
    for (i, header) in headers.iter().enumerate() {
        write!(
            html,
            "<th{}>{}</th>",
            class(i),
            header.trim_start_matches('#')
        )?;
    }
    html.push_str("</tr>");
    let mut empty = true;
    for row in rows {
        empty = false;
        html.push_str("<tr>");
        for (i, cell) in row.iter().enumerate() {
            write!(html, "<td{}>{cell}</td>", class(i))?;
        }
        html.push_str("</tr>");
    }
    if empty {
        write!(
            html,
            "<tr><td colspan=\"{}\" class=\"weak\">Nothing yet</td></tr>",
            headers.len()
        )?;
    }
    html.push_str("</table>");
    Ok(())
}

/// `text` safe in HTML content and attribute values. Control characters (but line feeds and
/// tabulations) and bidirectional text controls are removed: they could hide or reorder the
/// text shown.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\t' => escaped.push(c),
            c if c.is_control() => {}
            '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => {}
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            c => escaped.push(c),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::summary::{ScenarioStats, VersionStats};

    #[test]
    fn texts_are_escaped() {
        let summary = Summary {
            last_comments: vec![CommentRow {
                received_at: "2026-12-28T10:00:00+00:00".into(),
                text: "<script>alert('x')</script>".into(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let html = render(&summary);

        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt;"));
        assert!(html.contains("2026-12-28 10:00 UTC"));
    }

    #[test]
    fn every_player_text_is_escaped() {
        let evil = "<img src=x onerror=alert(1)>\"'";
        let summary = Summary {
            versions: vec![VersionStats {
                version: evil.into(),
                ..Default::default()
            }],
            platforms: vec![(evil.into(), 1)],
            modes: vec![(evil.into(), BattlesCount::default())],
            scenarios: vec![ScenarioStats {
                mod_name: evil.into(),
                battle: evil.into(),
                scenario: evil.into(),
                ..Default::default()
            }],
            errors: vec![(evil.into(), 1)],
            last_comments: vec![CommentRow {
                received_at: evil.into(),
                version: evil.into(),
                os: evil.into(),
                text: evil.into(),
                mode: Some(evil.into()),
                mod_name: Some(evil.into()),
                battle: Some(evil.into()),
                scenario: Some(evil.into()),
                map: Some(evil.into()),
                outcome: Some(evil.into()),
                ..Default::default()
            }],
            ..Default::default()
        };

        let html = render(&summary);

        assert!(!html.contains("<img"), "{html}");
        assert!(!html.contains("\"'"), "{html}");
    }

    #[test]
    fn control_and_bidi_characters_are_removed() {
        assert_eq!(escape("a\u{202E}b\u{0}c\u{1b}[31m\nd\te"), "abc[31m\nd\te");
    }

    #[test]
    fn cut_comment_is_marked() {
        let summary = Summary {
            last_comments: vec![CommentRow {
                text: "start".into(),
                cut: true,
                ..Default::default()
            }],
            ..Default::default()
        };

        assert!(render(&summary).contains("<p>start…</p>"));
    }
}
