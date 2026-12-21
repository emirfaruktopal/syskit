use std::fmt::Display;
use std::fs::File;
use std::io::{self, IsTerminal, Write};
use std::os::fd::{FromRawFd, RawFd};
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicI32, Ordering};

use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Text};
use ratatui::widgets::{Block, Clear, Paragraph, Tabs, Wrap};

use crate::services::{Action, Status};
use crate::{disk, logs, maintenance, network, security, services, system};

const TABS: [&str; 7] = [
    "System",
    "Disk",
    "Network",
    "Services",
    "Logs",
    "Maintenance",
    "Security",
];
const SERVICES_TAB: usize = 3;
const LOG_LINES: u32 = 200;
const HELP: &str = "←/→ tab  ↑/↓ PgUp/PgDn move  r refresh  q quit  \
                    Services: Enter status, l logs, s start, t stop, R restart, a all  Esc back";

struct Page {
    text: String,
    /// Unit of each table row (line `i + 1`); empty except on the Services tab.
    units: Vec<String>,
}

fn page<T: Display>(result: Result<T, String>) -> Page {
    let text = match result {
        Ok(report) => report.to_string(),
        Err(e) => format!("error: {e}\n"),
    };
    Page {
        text,
        units: Vec::new(),
    }
}

fn load_tab(tab: usize, all_units: bool) -> Page {
    match tab {
        0 => page(system::collect()),
        1 => page(disk::usage(false)),
        2 => Page {
            text: format!(
                "{}\n{}",
                page(network::interfaces()).text,
                page(network::ports()).text
            ),
            units: Vec::new(),
        },
        3 => match services::list(all_units) {
            Ok(list) => Page {
                text: list.to_string(),
                units: list.0.iter().map(|s| s.unit.clone()).collect(),
            },
            Err(e) => page::<String>(Err(e)),
        },
        4 => page(logs::errors(LOG_LINES)),
        5 => page(maintenance::check()),
        _ => page(Ok::<_, String>(security::audit())),
    }
}

/// Work a key press asks for that needs the system, done outside the pure `App::handle`.
#[derive(Debug, PartialEq)]
enum Request {
    Status(String),
    Logs(String),
    /// Check root and the unit, then ask for confirmation.
    Prepare(Action, String),
    /// Confirmed: change the unit.
    Apply(Action, Status),
}

struct Overlay {
    title: String,
    page: Page,
    cursor: usize,
}

impl Overlay {
    fn new(title: String, page: Page) -> Option<Self> {
        Some(Overlay {
            title,
            page,
            cursor: 0,
        })
    }
}

#[derive(Default)]
struct App {
    pages: [Option<Page>; 7],
    tab: usize,
    cursor: usize,
    overlay: Option<Overlay>,
    /// A service change waiting for `y`; any other key cancels it.
    confirm: Option<(Action, Status)>,
    /// Services tab lists inactive units too, so a stopped unit can be started again.
    all_units: bool,
    header: String,
    warning: Option<String>,
    quit: bool,
}

impl App {
    fn view_len(&self) -> usize {
        match (&self.overlay, &self.pages[self.tab]) {
            (Some(o), _) => o.page.text.lines().count(),
            (None, Some(p)) => p.text.lines().count(),
            (None, None) => 0,
        }
    }

    fn move_cursor(&mut self, delta: isize) {
        let max = self.view_len().saturating_sub(1);
        let cursor = match &mut self.overlay {
            Some(o) => &mut o.cursor,
            None => &mut self.cursor,
        };
        *cursor = cursor.saturating_add_signed(delta).min(max);
    }

    fn switch_tab(&mut self, tab: usize) {
        self.tab = tab;
        self.cursor = 0;
    }

    fn selected_unit(&self) -> Option<String> {
        let page = self.pages[SERVICES_TAB].as_ref()?;
        // Line 0 is the table header.
        page.units.get(self.cursor.checked_sub(1)?).cloned()
    }

    /// Updates state for one key press; returns work that needs the system.
    fn handle(&mut self, code: KeyCode, modifiers: KeyModifiers) -> Option<Request> {
        if modifiers.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
            self.quit = true;
            return None;
        }
        if let Some((action, before)) = self.confirm.take() {
            return (code == KeyCode::Char('y')).then_some(Request::Apply(action, before));
        }
        let change = |action| {
            self.selected_unit()
                .map(|unit| Request::Prepare(action, unit))
        };
        match code {
            KeyCode::Esc | KeyCode::Char('q') if self.overlay.is_some() => self.overlay = None,
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::PageUp => self.move_cursor(-20),
            KeyCode::PageDown => self.move_cursor(20),
            KeyCode::Home | KeyCode::Char('g') => self.move_cursor(isize::MIN),
            KeyCode::End | KeyCode::Char('G') => self.move_cursor(isize::MAX),
            _ if self.overlay.is_some() => {}
            KeyCode::Right | KeyCode::Tab => self.switch_tab((self.tab + 1) % TABS.len()),
            KeyCode::Left | KeyCode::BackTab => {
                self.switch_tab((self.tab + TABS.len() - 1) % TABS.len())
            }
            KeyCode::Char(c @ '1'..='7') => self.switch_tab(c as usize - '1' as usize),
            KeyCode::Char('r') => self.pages[self.tab] = None,
            KeyCode::Enter if self.tab == SERVICES_TAB => {
                return self.selected_unit().map(Request::Status);
            }
            KeyCode::Char('l') if self.tab == SERVICES_TAB => {
                return self.selected_unit().map(Request::Logs);
            }
            KeyCode::Char('a') if self.tab == SERVICES_TAB => {
                self.all_units = !self.all_units;
                self.pages[SERVICES_TAB] = None;
            }
            KeyCode::Char('s') if self.tab == SERVICES_TAB => return change(Action::Start),
            KeyCode::Char('t') if self.tab == SERVICES_TAB => return change(Action::Stop),
            KeyCode::Char('R') if self.tab == SERVICES_TAB => return change(Action::Restart),
            _ => {}
        }
        None
    }

    fn render(&self, frame: &mut Frame) {
        let [header, tabs, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        frame.render_widget(Line::from(self.header.as_str()).bold(), header);
        frame.render_widget(
            Tabs::new(TABS)
                .select(self.tab)
                .highlight_style(Style::new().reversed()),
            tabs,
        );

        let (title, text, cursor) = match (&self.overlay, &self.pages[self.tab]) {
            (Some(o), _) => (
                format!("{} (Esc back)", o.title),
                o.page.text.as_str(),
                o.cursor,
            ),
            (None, Some(p)) => (TABS[self.tab].to_string(), p.text.as_str(), self.cursor),
            (None, None) => (TABS[self.tab].to_string(), "Loading…", 0),
        };
        let block = Block::bordered().title(title);
        let height = block.inner(body).height as usize;
        let lines: Vec<Line> = text
            .lines()
            .enumerate()
            .map(|(i, line)| {
                let style = line_style(line);
                Line::styled(line, if i == cursor { style.reversed() } else { style })
            })
            .collect();
        // Keep the cursor line on screen.
        let offset = (cursor + 1).saturating_sub(height);
        frame.render_widget(
            Paragraph::new(Text::from(lines))
                .block(block)
                .scroll((offset as u16, 0)),
            body,
        );

        if let Some((action, before)) = &self.confirm {
            let question = services::confirmation_question(*action, before);
            let width = question.chars().count() as u16 + 4;
            let area = body.centered(Constraint::Length(width), Constraint::Length(4));
            frame.render_widget(Clear, area);
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(question),
                    Line::from("y confirm, any other key cancels").dim(),
                ])
                .wrap(Wrap { trim: true })
                .block(
                    Block::bordered()
                        .title("Changes the system")
                        .fg(Color::Yellow),
                ),
                area,
            );
        }

        let status = match &self.warning {
            Some(w) => Line::from(format!("warning: {w}")).fg(Color::Yellow),
            None => Line::from(HELP).dim(),
        };
        frame.render_widget(status, footer);
    }
}

fn line_style(line: &str) -> Style {
    let words: Vec<&str> = line.split_whitespace().collect();
    if line.starts_with("error:") || words.first() == Some(&"WARN") || words.contains(&"failed") {
        Style::new().fg(Color::Red)
    } else if words.first() == Some(&"SKIP") {
        Style::new().fg(Color::Yellow)
    } else if words.first() == Some(&"PASS") {
        Style::new().fg(Color::Green)
    } else {
        Style::new()
    }
}

fn header() -> String {
    match system::collect() {
        Ok(s) => format!(
            "syskit  {}  {}  up {}  load {:.2}",
            s.hostname,
            s.os.as_deref().unwrap_or("unknown OS"),
            crate::format::duration(s.uptime_seconds),
            s.load_average[0]
        ),
        Err(e) => format!("syskit  error: {e}"),
    }
}

/// Original stderr while it is redirected, so the panic hook can put it back.
static SAVED_STDERR: AtomicI32 = AtomicI32::new(-1);

fn restore_stderr() {
    let saved = SAVED_STDERR.swap(-1, Ordering::SeqCst);
    if saved >= 0 {
        // SAFETY: `saved` is a descriptor this module duplicated and still owns.
        unsafe {
            libc::dup2(saved, 2);
            libc::close(saved);
        }
    }
}

/// Sends this process's stderr (syskit's own warnings) to an in-memory file while the
/// screen is in use, so they are shown in the status line instead of drawn over the UI.
struct StderrCapture {
    file: File,
    read: u64,
}

impl StderrCapture {
    fn start() -> Result<Self, String> {
        let fail = |what: &str| {
            format!(
                "cannot redirect stderr ({what}): {}",
                io::Error::last_os_error()
            )
        };
        // SAFETY: the name is a valid C string; the returned descriptor is checked.
        let fd: RawFd = unsafe { libc::memfd_create(c"syskit-stderr".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(fail("memfd_create"));
        }
        // SAFETY: `fd` is a new descriptor owned by nothing else.
        let file = unsafe { File::from_raw_fd(fd) };
        let _ = io::stderr().flush();
        // SAFETY: plain descriptor duplication; results are checked.
        let saved = unsafe { libc::dup(2) };
        if saved < 0 {
            return Err(fail("dup"));
        }
        if unsafe { libc::dup2(fd, 2) } < 0 {
            // SAFETY: `saved` was just duplicated and is owned here.
            unsafe { libc::close(saved) };
            return Err(fail("dup2"));
        }
        SAVED_STDERR.store(saved, Ordering::SeqCst);
        Ok(StderrCapture { file, read: 0 })
    }

    /// The last line written since the previous call, if any.
    fn take_last_line(&mut self) -> Option<String> {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        while let Ok(n @ 1..) = self.file.read_at(&mut chunk, self.read) {
            buf.extend_from_slice(&chunk[..n]);
            self.read += n as u64;
        }
        let text = String::from_utf8_lossy(&buf);
        let line = text.lines().rev().find(|l| !l.trim().is_empty())?;
        Some(line.trim_start_matches("syskit: warning: ").to_string())
    }
}

impl Drop for StderrCapture {
    fn drop(&mut self) {
        restore_stderr();
    }
}

pub fn run() -> Result<(), String> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(
            "the interactive UI needs a terminal; use the module commands in scripts".into(),
        );
    }
    let mut capture = StderrCapture::start()?;
    let mut terminal = match ratatui::try_init() {
        Ok(t) => t,
        Err(e) => {
            drop(capture);
            return Err(format!("cannot initialize the terminal: {e}"));
        }
    };
    let ratatui_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_stderr();
        ratatui_hook(info);
    }));

    let result = event_loop(&mut terminal, &mut capture);
    ratatui::restore();
    drop(capture);
    result
}

fn event_loop(terminal: &mut DefaultTerminal, capture: &mut StderrCapture) -> Result<(), String> {
    let mut app = App {
        header: header(),
        ..App::default()
    };
    let draw = |terminal: &mut DefaultTerminal, app: &App| {
        terminal
            .draw(|frame| app.render(frame))
            .map(drop)
            .map_err(|e| format!("cannot draw: {e}"))
    };
    while !app.quit {
        if app.pages[app.tab].is_none() {
            draw(terminal, &app)?;
            app.pages[app.tab] = Some(load_tab(app.tab, app.all_units));
            app.cursor = app.cursor.min(app.view_len().saturating_sub(1));
            app.header = header();
            app.warning = capture.take_last_line();
        }
        draw(terminal, &app)?;
        let Event::Key(key) = event::read().map_err(|e| format!("cannot read input: {e}"))? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        match app.handle(key.code, key.modifiers) {
            None => {}
            Some(Request::Status(unit)) => {
                app.overlay = Overlay::new(format!("{unit} status"), page(services::status(&unit)));
            }
            Some(Request::Logs(unit)) => {
                let logs = page(logs::service(&unit, LOG_LINES));
                app.overlay = Overlay::new(format!("{unit} logs"), logs);
            }
            Some(Request::Prepare(action, unit)) => match services::prepare(action, &unit) {
                Ok(before) => app.confirm = Some((action, before)),
                Err(e) => {
                    let title = format!("{} {unit}", action.verb());
                    app.overlay = Overlay::new(title, page::<String>(Err(e)));
                }
            },
            Some(Request::Apply(action, before)) => {
                let title = format!("{} {}", action.verb(), before.unit);
                // systemctl waits until the unit has changed, which can take a while.
                let running = page(Ok::<_, String>(format!("Running systemctl {title}…")));
                app.overlay = Overlay::new(title.clone(), running);
                draw(terminal, &app)?;
                app.overlay = Overlay::new(title, page(services::apply(action, &before)));
                app.pages[SERVICES_TAB] = None;
            }
        }
        app.warning = capture.take_last_line();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn services_app() -> App {
        let mut app = App {
            tab: SERVICES_TAB,
            ..App::default()
        };
        app.pages[SERVICES_TAB] = Some(Page {
            text: "Unit  Active\nssh.service  active\ncron.service  failed\n".into(),
            units: vec!["ssh.service".into(), "cron.service".into()],
        });
        app
    }

    fn press(app: &mut App, code: KeyCode) -> Option<Request> {
        app.handle(code, KeyModifiers::NONE)
    }

    #[test]
    fn tabs_wrap_and_number_keys_select() {
        let mut app = App::default();
        press(&mut app, KeyCode::Left);
        assert_eq!(app.tab, TABS.len() - 1);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.tab, 0);
        press(&mut app, KeyCode::Char('4'));
        assert_eq!(app.tab, SERVICES_TAB);
    }

    #[test]
    fn cursor_stays_within_the_page() {
        let mut app = services_app();
        press(&mut app, KeyCode::Up);
        assert_eq!(app.cursor, 0);
        press(&mut app, KeyCode::PageDown);
        assert_eq!(app.cursor, 2);
        press(&mut app, KeyCode::Home);
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn enter_and_l_fetch_the_selected_unit_but_not_the_header() {
        let mut app = services_app();
        assert_eq!(press(&mut app, KeyCode::Enter), None);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert_eq!(
            press(&mut app, KeyCode::Enter),
            Some(Request::Status("cron.service".into()))
        );
        assert_eq!(
            press(&mut app, KeyCode::Char('l')),
            Some(Request::Logs("cron.service".into()))
        );
    }

    #[test]
    fn detail_keys_only_act_on_the_services_tab() {
        let mut app = services_app();
        app.cursor = 1;
        app.tab = 0;
        assert_eq!(press(&mut app, KeyCode::Enter), None);
    }

    #[test]
    fn esc_closes_overlay_before_q_quits() {
        let mut app = services_app();
        app.overlay = Some(Overlay {
            title: "x".into(),
            page: page(Ok::<_, String>("a\nb\n")),
            cursor: 0,
        });
        press(&mut app, KeyCode::Right);
        assert_eq!(app.tab, SERVICES_TAB, "tab keys are ignored in an overlay");
        press(&mut app, KeyCode::Char('q'));
        assert!(app.overlay.is_none() && !app.quit);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.quit);
        let mut app = App::default();
        app.handle(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(app.quit);
    }

    #[test]
    fn refresh_drops_only_the_current_page() {
        let mut app = services_app();
        app.pages[0] = Some(page(Ok::<_, String>("x")));
        press(&mut app, KeyCode::Char('r'));
        assert!(app.pages[SERVICES_TAB].is_none() && app.pages[0].is_some());
    }

    fn cron_status() -> Status {
        Status {
            unit: "cron.service".into(),
            description: "Cron".into(),
            load_state: "loaded".into(),
            unit_file_state: None,
            active_state: "failed".into(),
            sub_state: "failed".into(),
            main_pid: None,
            since: None,
            unit_file: None,
        }
    }

    #[test]
    fn change_keys_prepare_the_selected_unit_only() {
        let mut app = services_app();
        assert_eq!(press(&mut app, KeyCode::Char('s')), None, "header row");
        press(&mut app, KeyCode::End);
        for (key, action) in [
            ('s', Action::Start),
            ('t', Action::Stop),
            ('R', Action::Restart),
        ] {
            assert_eq!(
                press(&mut app, KeyCode::Char(key)),
                Some(Request::Prepare(action, "cron.service".into()))
            );
        }
        app.tab = 0;
        assert_eq!(press(&mut app, KeyCode::Char('s')), None);
    }

    #[test]
    fn a_toggles_all_units_and_reloads_the_list() {
        let mut app = services_app();
        press(&mut app, KeyCode::Char('a'));
        assert!(app.all_units && app.pages[SERVICES_TAB].is_none());
        app.tab = 0;
        press(&mut app, KeyCode::Char('a'));
        assert!(app.all_units, "only on the Services tab");
    }

    #[test]
    fn only_y_confirms_and_any_key_closes_the_dialog() {
        let mut app = services_app();
        app.confirm = Some((Action::Stop, cron_status()));
        assert_eq!(
            press(&mut app, KeyCode::Char('y')),
            Some(Request::Apply(Action::Stop, cron_status()))
        );
        assert!(app.confirm.is_none());
        for key in [
            KeyCode::Char('n'),
            KeyCode::Char('Y'),
            KeyCode::Enter,
            KeyCode::Esc,
            KeyCode::Char('q'),
        ] {
            app.confirm = Some((Action::Stop, cron_status()));
            assert_eq!(press(&mut app, key), None);
            assert!(app.confirm.is_none() && !app.quit, "{key:?}");
        }
    }

    #[test]
    fn renders_confirmation_dialog() {
        let mut app = services_app();
        app.confirm = Some((Action::Restart, cron_status()));
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        terminal.draw(|f| app.render(f)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        for text in [
            "Changes the system",
            "restart cron.service (currently failed (failed))?",
            "y confirm",
        ] {
            assert!(screen.contains(text), "missing {text:?}");
        }
    }

    #[test]
    fn styles_problems() {
        assert_eq!(
            line_style("WARN    ssh.permit_root_login").fg,
            Some(Color::Red)
        );
        assert_eq!(
            line_style("cron.service  loaded  failed  failed  x").fg,
            Some(Color::Red)
        );
        assert_eq!(line_style("error: journalctl failed").fg, Some(Color::Red));
        assert_eq!(line_style("PASS    users.uid0").fg, Some(Color::Green));
        assert_eq!(
            line_style("ssh.service  loaded  active  running  OpenSSH").fg,
            None
        );
    }

    #[test]
    fn renders_tabs_page_and_help() {
        let mut app = services_app();
        app.header = "syskit  host".into();
        let mut terminal = Terminal::new(TestBackend::new(100, 10)).unwrap();
        terminal.draw(|f| app.render(f)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        for text in ["syskit  host", "Maintenance", "cron.service", "q quit"] {
            assert!(screen.contains(text), "missing {text:?}");
        }
    }
}
