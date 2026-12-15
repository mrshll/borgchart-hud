//! The Needs you page, with status and keys on their own lines.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use crate::brg::Status;

pub fn draw(frame: &mut Frame, status: &Status, color: bool) {
    let area = frame.area();
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(u16::from(area.height > 1)),
    ])
    .areas(area);

    let mut title = Line::from("Needs you".bold());
    let mut content = Vec::new();
    match status {
        Status::Loading => title.push_span(separated("Reading status")),
        Status::Complete { trees } => {
            title.push_span(separated(&tree_count(*trees)));
            if *trees == 0 {
                content.push(Line::raw("No local trees found."));
            }
        }
        Status::Partial {
            trees,
            unreadable_teams,
        } => {
            title.push_span(separated(&tree_count(*trees)));
            status_mark(&mut title, color, Color::Yellow, "Partial status");
            content.push(Line::raw("Some team status could not be read."));
            if *unreadable_teams == 1 {
                content.push(Line::raw("brg reported 1 unreadable team."));
            } else if *unreadable_teams > 1 {
                content.push(Line::raw(format!(
                    "brg reported {unreadable_teams} unreadable teams."
                )));
            }
        }
        Status::Failed(reason) => {
            status_mark(&mut title, color, Color::Red, "Status unavailable");
            content.push(Line::raw(*reason));
        }
    }
    if !content.is_empty() {
        content.push(Line::default());
    }
    content.push(Line::raw(
        "Messages, blocked members and reviews are not checked yet.",
    ));

    frame.render_widget(Paragraph::new(title), header);
    frame.render_widget(Paragraph::new(content).wrap(Wrap { trim: true }), body);
    frame.render_widget(Paragraph::new("q / Ctrl-C  Quit"), footer);
}

fn tree_count(trees: usize) -> String {
    let noun = if trees == 1 { "tree" } else { "trees" };
    format!("{trees} {noun} found")
}

fn status_mark(title: &mut Line<'_>, color: bool, ink: Color, label: &'static str) {
    title.push_span("  ·  ");
    let style = if color {
        Style::new().fg(ink)
    } else {
        Style::new()
    };
    title.push_span(Span::styled("!", style));
    title.push_span(format!(" {label}"));
}

fn separated(label: &str) -> String {
    format!("  ·  {label}")
}
