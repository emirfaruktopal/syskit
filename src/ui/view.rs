//! Draws the [`App`] state.

use std::collections::VecDeque;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Cell, Clear, Paragraph, Row, Sparkline, Table, Wrap};

use super::app::{self, App, Tab};
use super::page::{Page, Tone, bar, load_tone};
use crate::format;
use crate::metrics::Sample;
use crate::processes::{self, Sort};

const MIN_WIDTH: u16 = 60;
const MIN_HEIGHT: u16 = 16;
/// Wider columns are cut, so one long value does not push the others out.
const MAX_COLUMN: usize = 44;

const HELP: &[(&str, &str)] = &[
    ("Everywhere", ""),
    ("←/→  Tab  1-8", "switch tab"),
    ("↑/↓  j/k", "move, or scroll a detail view"),
    ("PgUp/PgDn  g/G", "move by a page, to the top or bottom"),
    ("r", "reload now"),
    ("p", "pause or resume live updates"),
    ("q  Ctrl-C", "quit"),
    ("", ""),
    ("Tables", ""),
    ("/", "filter; Enter keeps it, Esc clears it"),
    ("o  O", "sort by the next column, reverse the order"),
    ("Enter", "show all details of the row"),
    ("a", "Services, Logs, Disk: show everything"),
    ("", ""),
    ("Actions (ask for confirmation)", ""),
    ("s  t  R", "Services: start, stop, restart (root)"),
    ("x", "Processes: terminate (SIGTERM)"),
    ("l", "Services: show the unit's journal"),
];

// 256-color palette entries: unlike RGB they also work over SSH and in older terminals.
fn color(tone: Tone) -> Style {
    match tone {
        Tone::Normal => Style::new(),
        Tone::Dim => Style::new().fg(Color::Indexed(245)),
        Tone::Accent => Style::new().fg(ACCENT),
        Tone::Good => Style::new().fg(Color::Indexed(114)),
        Tone::Warn => Style::new().fg(Color::Indexed(221)),
        Tone::Bad => Style::new().fg(Color::Indexed(203)),
    }
}

const ACCENT: Color = Color::Indexed(214);
const SELECTED: Style = Style::new().fg(Color::Indexed(16)).bg(ACCENT);

fn panel<'a>(title: impl Into<String>) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(color(Tone::Dim))
        .title(Span::styled(
            format!(" {} ", title.into()),
            color(Tone::Accent).add_modifier(Modifier::BOLD),
        ))
}

pub fn render(app: &mut App, frame: &mut Frame) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let text = format!("The terminal is too small\n(needs {MIN_WIDTH}x{MIN_HEIGHT}), q quits");
        frame.render_widget(Paragraph::new(text), area);
        return;
    }
    let [header, tabs, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(area);

    render_header(app, frame, header);
    render_tabs(app, frame, tabs);
    app.areas.rows = Rect::default();
    if app.tab() == Tab::Overview {
        render_overview(app, frame, body);
    } else {
        render_table(app, frame, body);
    }
    render_footer(app, frame, footer);
    render_overlay(app, frame, body);
    if app.help {
        render_help(frame, body);
    }
    render_confirm(app, frame, body);
}

fn render_header(app: &App, frame: &mut Frame, area: Rect) {
    let mut spans = vec![Span::styled(" syskit ", SELECTED.bold())];
    if let Some(Ok(Sample { info, .. })) = &app.sample {
        spans.push(format!("  {}", info.hostname).bold());
        spans.push(Span::styled(
            format!(
                "  {}  {} {}  up {}",
                info.os.as_deref().unwrap_or("unknown OS"),
                info.kernel,
                info.architecture,
                format::duration(info.uptime_seconds)
            ),
            color(Tone::Dim),
        ));
    }
    frame.render_widget(Line::from(spans), area);
    let state = if app.paused {
        Span::styled(" PAUSED ", color(Tone::Warn).reversed())
    } else {
        Span::styled(" ● live ", color(Tone::Good))
    };
    let width = state.width() as u16;
    let right = Rect {
        x: area.right() - width,
        width,
        ..area
    };
    frame.render_widget(state, right);
}

fn render_tabs(app: &mut App, frame: &mut Frame, area: Rect) {
    let numbered: usize = Tab::ALL.iter().map(|t| t.title().len() + 4).sum();
    let with_numbers = numbered <= area.width.into();
    app.areas.tabs.clear();
    let mut x = area.x;
    for (i, tab) in Tab::ALL.iter().enumerate() {
        let title = if with_numbers {
            format!(" {} {} ", i + 1, tab.title())
        } else {
            tab.title().to_string() + " "
        };
        let width = (title.len() as u16).min(area.right().saturating_sub(x));
        let style = if i == app.tab {
            SELECTED.bold()
        } else {
            color(Tone::Dim)
        };
        let cell = Rect { x, width, ..area };
        frame.render_widget(Span::styled(title, style), cell);
        app.areas.tabs.push(cell);
        x += width;
    }
}

fn render_footer(app: &App, frame: &mut Frame, area: Rect) {
    if app.filtering {
        let line = Line::from(vec![
            Span::styled(" filter: ", color(Tone::Accent)),
            Span::raw(app.view().filter.as_str()),
            Span::styled("█", color(Tone::Accent)),
            Span::styled("  Enter keep  Esc clear", color(Tone::Dim)),
        ]);
        return frame.render_widget(line, area);
    }
    if let Some((text, tone, _)) = &app.message {
        return frame.render_widget(Span::styled(format!(" {text}"), color(*tone)), area);
    }
    if let Some(busy) = &app.busy {
        let text = format!(" running systemctl {busy}…");
        return frame.render_widget(Span::styled(text, color(Tone::Warn)), area);
    }
    let mut keys: Vec<(&str, &str)> = Vec::new();
    if app.overlay.is_some() {
        keys.extend([("↑↓", "scroll"), ("Esc", "close")]);
    } else {
        match app.tab() {
            Tab::Overview => keys.push(("←→", "tabs")),
            Tab::Processes => keys.push(("x", "terminate")),
            Tab::Services => keys.extend([
                ("s", "start"),
                ("t", "stop"),
                ("R", "restart"),
                ("l", "logs"),
            ]),
            _ => {}
        }
        if app.tab().has_all() {
            keys.push(("a", if app.view().all { "less" } else { "all" }));
        }
        if app.tab() != Tab::Overview {
            keys.extend([("Enter", "details"), ("/", "filter"), ("o", "sort")]);
        }
        keys.extend([("p", "pause"), ("?", "help"), ("q", "quit")]);
    }
    let spans: Vec<Span> = keys
        .into_iter()
        .flat_map(|(key, label)| {
            [
                Span::styled(format!(" {key}"), color(Tone::Accent).bold()),
                Span::styled(format!(" {label} "), color(Tone::Dim)),
            ]
        })
        .collect();
    frame.render_widget(Line::from(spans), area);
}

fn render_overview(app: &App, frame: &mut Frame, area: Rect) {
    let sample = match &app.sample {
        Some(Ok(sample)) => sample,
        Some(Err(e)) => {
            let text = Paragraph::new(format!("error: {e}")).wrap(Wrap { trim: false });
            let text = text.style(color(Tone::Bad)).block(panel("Overview"));
            return frame.render_widget(text, area);
        }
        None => {
            return frame
                .render_widget(Paragraph::new("Measuring…").block(panel("Overview")), area);
        }
    };
    let rows: [Rect; 3] = Layout::vertical([
        Constraint::Fill(4),
        Constraint::Fill(3),
        Constraint::Fill(4),
    ])
    .areas(area);
    let columns = |row: Rect| -> [Rect; 2] {
        Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(row)
    };
    let [cpu, memory] = columns(rows[0]);
    let [network, disks] = columns(rows[1]);
    let [health, top] = columns(rows[2]);
    render_cpu(app, sample, frame, cpu);
    render_memory(sample, frame, memory);
    render_network(app, sample, frame, network);
    render_disks(app, frame, disks);
    render_health(app, sample, frame, health);
    render_top(sample, frame, top);
}

/// The newest value is at the right edge.
fn render_history(
    history: &VecDeque<u64>,
    max: Option<u64>,
    style: Style,
    frame: &mut Frame,
    area: Rect,
) {
    let width = usize::from(area.width);
    let shown = history.len().min(width);
    let mut data = vec![0; width - shown];
    data.extend(history.iter().skip(history.len() - shown));
    let max = max.unwrap_or_else(|| data.iter().copied().max().unwrap_or(0).max(1));
    frame.render_widget(Sparkline::default().data(&data).max(max).style(style), area);
}

fn render_cpu(app: &App, sample: &Sample, frame: &mut Frame, area: Rect) {
    let tone = load_tone(sample.cpu);
    let block = panel("CPU")
        .title(
            Line::from(Span::styled(
                format!(" {:.0}% ", sample.cpu),
                color(tone).bold(),
            ))
            .right_aligned(),
        )
        .title_bottom(Span::styled(
            format!(
                " {} ",
                sample.info.cpu_model.as_deref().unwrap_or("unknown CPU")
            ),
            color(Tone::Dim),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [graph, cores] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(inner);
    render_history(&app.cpu_history, Some(100), color(tone), frame, graph);
    const LEVELS: [&str; 8] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let mut spans = vec![Span::styled("cores ", color(Tone::Dim))];
    spans.extend(sample.cores.iter().map(|&percent| {
        let level = (percent / 100.0 * 7.0).round() as usize;
        Span::styled(LEVELS[level.min(7)], color(load_tone(percent)))
    }));
    frame.render_widget(Line::from(spans), cores);
}

/// `label  ████░░  42%  note`, with the bar taking the space the rest leaves.
fn meter<'a>(label: String, percent: f64, note: String, width: u16) -> Line<'a> {
    let used = label.chars().count() + note.chars().count() + 8;
    let bar_width = usize::from(width).saturating_sub(used).min(40);
    Line::from(vec![
        Span::raw(label),
        Span::styled(
            format!(" {} {percent:>3.0}%", bar(percent, bar_width)),
            color(load_tone(percent)),
        ),
        Span::styled(format!("  {note}"), color(Tone::Dim)),
    ])
}

fn render_memory(sample: &Sample, frame: &mut Frame, area: Rect) {
    let block = panel("Memory and load");
    let inner = block.inner(area);
    let m = &sample.info.memory;
    let line = |label: &str, free: u64, total: u64| {
        let used = total.saturating_sub(free);
        let percent = used as f64 / total.max(1) as f64 * 100.0;
        let note = format!("{} / {}", format::bytes(used), format::bytes(total));
        meter(format!("{label:<6}"), percent, note, inner.width)
    };
    let field = |label: &str, value: String| {
        Line::from(vec![
            Span::styled(format!("{label:<10}"), color(Tone::Dim)),
            Span::raw(value),
        ])
    };
    let mut lines = vec![line("Memory", m.available_bytes, m.total_bytes)];
    if m.swap_total_bytes > 0 {
        lines.push(line("Swap", m.swap_free_bytes, m.swap_total_bytes));
    } else {
        lines.push(field("Swap", "none".into()));
    }
    let [l1, l5, l15] = sample.info.load_average;
    lines.push(field(
        "Load",
        format!(
            "{l1:.2}  {l5:.2}  {l15:.2}  ({} CPUs)",
            sample.info.cpu_threads
        ),
    ));
    let running = sample.processes.iter().filter(|p| p.state == 'R').count();
    lines.push(field(
        "Processes",
        format!("{} ({running} running)", sample.processes.len()),
    ));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_network(app: &App, sample: &Sample, frame: &mut Frame, area: Rect) {
    let block = panel("Network");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let halves: [Rect; 2] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)])
        .spacing(1)
        .areas(inner);
    let directions = [
        (
            "↓",
            sample.received_per_second,
            &app.received_history,
            Tone::Good,
        ),
        ("↑", sample.sent_per_second, &app.sent_history, Tone::Accent),
    ];
    for (half, (arrow, rate, history, tone)) in halves.into_iter().zip(directions) {
        let [label, graph] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(half);
        // The graph scales to its highest value, which the label names.
        let peak = history.iter().copied().max().unwrap_or(0);
        let text = Line::from(vec![
            Span::styled(format!("{arrow} {}/s", format::bytes(rate)), color(tone)),
            Span::styled(
                format!("  peak {}/s", format::bytes(peak)),
                color(Tone::Dim),
            ),
        ]);
        frame.render_widget(text, label);
        render_history(history, None, color(tone), frame, graph);
    }
}

fn render_disks(app: &App, frame: &mut Frame, area: Rect) {
    let block = panel("Disks");
    let inner = block.inner(area);
    let Some(health) = &app.health else {
        return frame.render_widget(Paragraph::new("Loading…").block(block), area);
    };
    let mut filesystems: Vec<_> = health
        .filesystems
        .iter()
        .filter_map(|fs| Some((fs, fs.use_percent?)))
        .collect();
    // The fullest first, because a small panel cannot show all of them.
    filesystems.sort_by_key(|(_, percent)| std::cmp::Reverse(*percent));
    let label_width = filesystems
        .iter()
        .map(|(fs, _)| fs.mount_point.chars().count())
        .max()
        .unwrap_or(0)
        .min(16);
    let lines: Vec<Line> = filesystems
        .iter()
        .map(|(fs, percent)| {
            let name: String = fs.mount_point.chars().take(label_width).collect();
            let note = format!("{} free", format::bytes(fs.available_bytes));
            meter(
                format!("{name:<label_width$}"),
                *percent as f64,
                note,
                inner.width,
            )
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_health(app: &App, sample: &Sample, frame: &mut Frame, area: Rect) {
    let block = panel("Health");
    let Some(health) = &app.health else {
        return frame.render_widget(Paragraph::new("Loading…").block(block), area);
    };
    let mut alerts = app::live_alerts(sample);
    alerts.extend(health.alerts.iter().cloned());
    let height = usize::from(block.inner(area).height);
    let mut lines: Vec<Line> = Vec::new();
    if !alerts
        .iter()
        .any(|(_, t)| matches!(t, Tone::Bad | Tone::Warn))
    {
        lines.push(Line::styled("✔ No problems found", color(Tone::Good)));
    }
    lines.extend(alerts.iter().map(|(text, tone)| {
        let mark = if *tone == Tone::Dim { "·" } else { "▲" };
        Line::styled(format!("{mark} {text}"), color(*tone))
    }));
    if lines.len() > height && height > 0 {
        let hidden = lines.len() - height + 1;
        lines.truncate(height - 1);
        lines.push(Line::styled(
            format!("  and {hidden} more"),
            color(Tone::Dim),
        ));
    }
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_top(sample: &Sample, frame: &mut Frame, area: Rect) {
    let block = panel("Top processes");
    let mut top: Vec<_> = sample.processes.clone();
    processes::sort(&mut top, Sort::Cpu);
    let lines: Vec<Line> = top
        .iter()
        .take(block.inner(area).height.into())
        .map(|p| {
            Line::from(vec![
                Span::styled(format!("{:>6.1}%", p.cpu_percent), color(Tone::Accent)),
                Span::styled(
                    format!(" {:>10}  ", format::bytes(p.memory_bytes)),
                    color(Tone::Dim),
                ),
                Span::raw(p.name.as_str()),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_table(app: &mut App, frame: &mut Frame, area: Rect) {
    let mut title = app.tab().title().to_string();
    let view = app.view();
    if !view.filter.is_empty() || app.filtering {
        title += &format!(
            " · filter \"{}\" ({} of {})",
            view.filter,
            view.visible.len(),
            view.rows().len()
        );
    }
    if app.loading() {
        title += " · loading…";
    }
    let block = panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let page = match &view.page {
        Some(Ok(page)) => page,
        Some(Err(e)) => {
            let text = Paragraph::new(format!("error: {e}")).wrap(Wrap { trim: false });
            return frame.render_widget(text.style(color(Tone::Bad)), inner);
        }
        None => return frame.render_widget(Span::styled("Loading…", color(Tone::Dim)), inner),
    };

    // Many interfaces must not push the table off the screen.
    let summary_height = (page.summary.len() as u16).min(inner.height / 2);
    let [summary, table] =
        Layout::vertical([Constraint::Length(summary_height), Constraint::Min(0)]).areas(inner);
    let lines: Vec<Line> = page
        .summary
        .iter()
        .map(|(text, tone)| Line::styled(text.as_str(), color(*tone)))
        .collect();
    frame.render_widget(Paragraph::new(lines), summary);
    if view.visible.is_empty() {
        let text = if view.filter.is_empty() {
            "Nothing to show"
        } else {
            "No row matches the filter"
        };
        return frame.render_widget(Span::styled(text, color(Tone::Dim)), table);
    }

    let height = usize::from(table.height.saturating_sub(1));
    let last_offset = view.visible.len().saturating_sub(height);
    let offset = view
        .offset
        .min(view.cursor)
        .max((view.cursor + 1).saturating_sub(height))
        .min(last_offset);
    let (widths, right) = columns(page);
    let align = |column: usize| {
        if right[column] {
            Alignment::Right
        } else {
            Alignment::Left
        }
    };
    let header = page.headers.iter().enumerate().map(|(i, name)| {
        let mark = match view.sort {
            Some((column, true)) if column == i => "▼",
            Some((column, false)) if column == i => "▲",
            _ => "",
        };
        Cell::from(Line::from(format!("{name}{mark}")).alignment(align(i)))
    });
    let rows = view.visible[offset..]
        .iter()
        .take(height)
        .enumerate()
        .map(|(line, &index)| {
            let selected = offset + line == view.cursor;
            let cells = page.rows[index].cells.iter().enumerate().map(|(i, cell)| {
                let style = if selected { SELECTED } else { color(cell.tone) };
                Cell::from(Line::styled(cell.text.as_str(), style).alignment(align(i)))
            });
            Row::new(cells).style(if selected { SELECTED } else { Style::new() })
        });
    let widget = Table::new(rows, widths)
        .column_spacing(2)
        .header(Row::new(header).style(color(Tone::Dim).add_modifier(Modifier::BOLD)));
    frame.render_widget(widget, table);
    app.areas.rows = Rect {
        y: table.y + 1,
        height: table.height.saturating_sub(1),
        ..table
    };
    app.views[app.tab].offset = offset;
}

/// Width of every column and whether it is right-aligned. The last one takes the rest.
fn columns(page: &Page) -> (Vec<Constraint>, Vec<bool>) {
    let last = page.headers.len() - 1;
    page.headers
        .iter()
        .enumerate()
        .map(|(i, header)| {
            let cells = page.rows.iter().map(|r| &r.cells[i]);
            let width = cells.clone().map(|c| c.text.chars().count()).max();
            // One more than the header leaves room for the sort mark.
            let width = width.unwrap_or(0).max(header.len() + 1).min(MAX_COLUMN);
            let constraint = if i == last {
                Constraint::Fill(1)
            } else {
                Constraint::Length(width as u16)
            };
            (constraint, cells.clone().any(|c| c.number.is_some()))
        })
        .unzip()
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().filter(|c| !c.is_control()).collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    chars
        .chunks(width.max(1))
        .map(|c| c.iter().collect())
        .collect()
}

fn render_overlay(app: &mut App, frame: &mut Frame, body: Rect) {
    let Some(overlay) = &mut app.overlay else {
        return;
    };
    let area = body.centered(Constraint::Percentage(90), Constraint::Percentage(85));
    let block = panel(overlay.title.as_str()).border_style(color(Tone::Accent));
    let inner = block.inner(area);
    let lines: Vec<Line> = overlay
        .lines
        .iter()
        .flat_map(|(text, tone)| {
            wrap(text, inner.width.into())
                .into_iter()
                .map(|part| Line::styled(part, color(*tone)))
        })
        .collect();
    let height = usize::from(inner.height);
    let max_scroll = lines.len().saturating_sub(height);
    // The window may have grown since the last scroll.
    overlay.scroll = overlay.scroll.min(max_scroll);
    app.areas.overlay_max_scroll = max_scroll;
    let position = format!(
        " {}-{} of {} ",
        overlay.scroll + 1,
        (overlay.scroll + height).min(lines.len()),
        lines.len()
    );
    let block = block.title_bottom(Line::from(position).right_aligned());
    let visible: Vec<Line> = lines
        .into_iter()
        .skip(overlay.scroll)
        .take(height)
        .collect();
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(visible).block(block), area);
}

fn render_help(frame: &mut Frame, body: Rect) {
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(key, text)| {
            if text.is_empty() {
                return Line::styled(*key, color(Tone::Accent).bold());
            }
            Line::from(vec![
                Span::raw(format!("  {key:<16}")).bold(),
                Span::styled(*text, color(Tone::Dim)),
            ])
        })
        .collect();
    let area = body.centered(
        Constraint::Length(64),
        Constraint::Length(HELP.len() as u16 + 2),
    );
    let block = panel("Help, any key closes").border_style(color(Tone::Accent));
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_confirm(app: &App, frame: &mut Frame, body: Rect) {
    let Some(confirm) = &app.confirm else {
        return;
    };
    let question = confirm.question();
    let width = (question.chars().count() as u16 + 4)
        .max(40)
        .min(body.width);
    let height = wrap(&question, usize::from(width) - 2).len() as u16 + 4;
    let area = body.centered(Constraint::Length(width), Constraint::Length(height));
    let text = vec![
        Line::from(question).bold(),
        Line::default(),
        Line::styled("y confirm, any other key cancels", color(Tone::Dim)),
    ];
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(color(Tone::Warn))
        .title(Span::styled(
            " Changes the system ",
            color(Tone::Warn).bold(),
        ));
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(text).wrap(Wrap { trim: true }).block(block),
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::Sample;
    use crate::services::Action;
    use crate::system::{Memory, SystemInfo};
    use crate::ui::app::tests::{press, services_app, status, type_text};
    use crate::ui::app::{Confirm, Health};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::KeyCode;

    fn screen(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| render(app, f)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }

    fn sample() -> Sample {
        Sample {
            info: SystemInfo {
                hostname: "web-01".into(),
                os: Some("Debian GNU/Linux 12 (bookworm)".into()),
                kernel: "6.1.0".into(),
                architecture: "x86_64",
                uptime_seconds: 90_000,
                load_average: [0.5, 0.4, 0.3],
                cpu_model: Some("Test CPU".into()),
                cpu_threads: 4,
                memory: Memory {
                    total_bytes: 8 << 30,
                    available_bytes: 1 << 30,
                    swap_total_bytes: 0,
                    swap_free_bytes: 0,
                },
            },
            cpu: 37.0,
            cores: vec![10.0, 95.0],
            received_per_second: 2048,
            sent_per_second: 0,
            processes: Vec::new(),
        }
    }

    #[test]
    fn overview_shows_live_panels_and_alerts() {
        let mut app = App::new();
        app.sampled(Ok(sample()));
        app.health = Some(Health {
            alerts: vec![("Failed service: cron.service".into(), Tone::Bad)],
            filesystems: Vec::new(),
        });
        let text = screen(&mut app, 120, 30);
        for expected in [
            "web-01",
            "up 1d 1h 0m",
            "● live",
            "37%",
            "Memory and load",
            "88%",
            "↓ 2.0 KiB/s",
            "peak 2.0 KiB/s",
            "Failed service: cron.service",
            "Memory is 88% used",
            "1 Overview",
            "8 Security",
        ] {
            assert!(text.contains(expected), "missing {expected:?}\n{text}");
        }
    }

    #[test]
    fn table_shows_filter_sort_mark_and_keys() {
        let mut app = services_app();
        press(&mut app, KeyCode::Char('o'));
        press(&mut app, KeyCode::Char('/'));
        type_text(&mut app, "ss");
        let text = screen(&mut app, 100, 20);
        for expected in [
            "Unit▲",
            "ssh.service",
            "filter \"ss\" (1 of 3)",
            "filter: ss",
        ] {
            assert!(text.contains(expected), "missing {expected:?}\n{text}");
        }
        assert!(!text.contains("nginx"));
        press(&mut app, KeyCode::Enter);
        let text = screen(&mut app, 100, 20);
        assert!(
            text.contains("s start") && text.contains("R restart"),
            "{text}"
        );
    }

    #[test]
    fn confirmation_and_help_are_drawn_on_top() {
        let mut app = services_app();
        app.confirm = Some(Confirm::Service(Action::Restart, status("cron.service")));
        let text = screen(&mut app, 100, 24);
        assert!(text.contains("Changes the system"), "{text}");
        assert!(text.contains("restart cron.service (currently active (running))?"));
        app.confirm = None;
        press(&mut app, KeyCode::Char('?'));
        assert!(screen(&mut app, 100, 30).contains("Help, any key closes"));
    }

    #[test]
    fn small_terminals_get_a_notice_instead_of_a_broken_layout() {
        let mut app = services_app();
        assert!(screen(&mut app, 40, 10).contains("too small"));
    }

    #[test]
    fn long_lines_wrap_and_control_characters_are_dropped() {
        assert_eq!(wrap("abcdef", 4), ["abcd", "ef"]);
        assert_eq!(wrap("a\u{1b}[2Jb", 10), ["a[2Jb"]);
        assert_eq!(wrap("", 4), [""]);
    }
}
