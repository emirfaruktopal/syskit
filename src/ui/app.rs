//! UI state and key handling. Nothing here touches the system: work is returned as a
//! [`Request`] and its result comes back through a method, so all of it can be tested.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::page::{self, Page, Row, Target, Tone};
use crate::disk::Filesystem;
use crate::format;
use crate::metrics::Sample;
use crate::services::{self, Action, Status};

const HISTORY: usize = 600;
const MESSAGE_TIME: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    Overview,
    Processes,
    Services,
    Logs,
    Disk,
    Network,
    Updates,
    Security,
}

impl Tab {
    pub const ALL: [Tab; 8] = [
        Tab::Overview,
        Tab::Processes,
        Tab::Services,
        Tab::Logs,
        Tab::Disk,
        Tab::Network,
        Tab::Updates,
        Tab::Security,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Processes => "Processes",
            Tab::Services => "Services",
            Tab::Logs => "Logs",
            Tab::Disk => "Disk",
            Tab::Network => "Network",
            Tab::Updates => "Updates",
            Tab::Security => "Security",
        }
    }

    /// How often the open tab reloads. Processes come with every live sample; Updates and
    /// Security run slower checks on data that rarely changes, so they reload only on `r`.
    fn refresh_every(self) -> Option<Duration> {
        match self {
            Tab::Overview | Tab::Services | Tab::Logs | Tab::Disk | Tab::Network => {
                Some(Duration::from_secs(10))
            }
            Tab::Processes | Tab::Updates | Tab::Security => None,
        }
    }

    /// Whether `a` switches this tab between a selection and everything.
    pub fn has_all(self) -> bool {
        matches!(self, Tab::Services | Tab::Logs | Tab::Disk)
    }
}

#[derive(Debug, PartialEq)]
pub enum Request {
    Load {
        tab: Tab,
        all: bool,
        id: u64,
    },
    Status(String),
    Logs(String),
    /// Check root and the unit, then ask for confirmation.
    Prepare(Action, String),
    /// Confirmed: change the unit.
    Apply(Action, Status),
    /// Confirmed: terminate the process.
    Terminate {
        pid: u32,
        start_ticks: u64,
    },
}

/// A change waiting for `y`; any other key cancels it.
#[derive(Debug, PartialEq)]
pub enum Confirm {
    Service(Action, Status),
    Terminate {
        pid: u32,
        start_ticks: u64,
        name: String,
    },
}

impl Confirm {
    pub fn question(&self) -> String {
        match self {
            Confirm::Service(action, before) => services::confirmation_question(*action, before),
            Confirm::Terminate { pid, name, .. } => format!("terminate {name} (PID {pid})?"),
        }
    }
}

#[derive(Default)]
pub struct View {
    pub page: Option<Result<Page, String>>,
    /// Indexes of the rows that match the filter, in display order.
    pub visible: Vec<usize>,
    pub cursor: usize,
    /// First row on screen; kept by the renderer.
    pub offset: usize,
    pub filter: String,
    /// Column and whether it is descending; the report's own order without it.
    pub sort: Option<(usize, bool)>,
    pub all: bool,
    load_id: u64,
    loading: bool,
    loaded_at: Option<Instant>,
}

impl View {
    pub fn rows(&self) -> &[Row] {
        match &self.page {
            Some(Ok(page)) => &page.rows,
            _ => &[],
        }
    }

    pub fn selected(&self) -> Option<&Row> {
        self.rows().get(*self.visible.get(self.cursor)?)
    }

    fn update_visible(&mut self) {
        let needle = self.filter.to_lowercase();
        let rows = self.rows();
        let mut visible: Vec<usize> = (0..rows.len())
            .filter(|&i| {
                rows[i]
                    .cells
                    .iter()
                    .any(|c| c.text.to_lowercase().contains(&needle))
            })
            .collect();
        if let Some((column, descending)) = self.sort {
            visible.sort_by(|&a, &b| {
                let (a, b) = (&rows[a].cells[column], &rows[b].cells[column]);
                // A missing number sorts below every number.
                let order = if a.number.is_some() || b.number.is_some() {
                    let value = |n: Option<f64>| n.unwrap_or(f64::NEG_INFINITY);
                    value(a.number).total_cmp(&value(b.number))
                } else {
                    a.text.to_lowercase().cmp(&b.text.to_lowercase())
                };
                if descending { order.reverse() } else { order }
            });
        }
        self.visible = visible;
        self.cursor = self.cursor.min(self.visible.len().saturating_sub(1));
    }

    /// Shows new data. The cursor follows its row, except on the first line, where it
    /// stays so that a live list keeps showing its top.
    fn set_page(&mut self, page: Result<Page, String>) {
        let key = (self.cursor > 0)
            .then(|| self.selected().map(Row::key))
            .flatten();
        self.page = Some(page);
        self.update_visible();
        if let Some(key) = key
            && let Some(position) = self
                .visible
                .iter()
                .position(|&i| self.rows()[i].key() == key)
        {
            self.cursor = position;
        }
    }

    fn cycle_sort(&mut self) {
        let Some(Ok(page)) = &self.page else { return };
        let next = self.sort.map_or(0, |(column, _)| column + 1);
        // Numbers are most useful highest first.
        self.sort = (next < page.headers.len()).then(|| {
            let numeric = page.rows.iter().any(|r| r.cells[next].number.is_some());
            (next, numeric)
        });
        self.cursor = 0;
        self.update_visible();
    }
}

pub struct Overlay {
    pub title: String,
    pub lines: Vec<(String, Tone)>,
    pub scroll: usize,
    /// Set until the result arrives; a result for a closed overlay is dropped.
    pub waiting: bool,
}

/// Data of the Overview tab that is not part of the live sample.
#[derive(Default)]
pub struct Health {
    pub alerts: Vec<(String, Tone)>,
    pub filesystems: Vec<Filesystem>,
}

/// Where things were drawn, for mouse clicks.
#[derive(Default)]
pub struct Areas {
    pub tabs: Vec<Rect>,
    pub rows: Rect,
    /// Highest useful overlay scroll position.
    pub overlay_max_scroll: usize,
}

#[derive(Default)]
pub struct App {
    pub tab: usize,
    pub views: [View; 8],
    pub overlay: Option<Overlay>,
    pub confirm: Option<Confirm>,
    pub filtering: bool,
    pub help: bool,
    pub paused: bool,
    pub quit: bool,
    pub sample: Option<Result<Sample, String>>,
    pub health: Option<Health>,
    pub cpu_history: VecDeque<u64>,
    pub received_history: VecDeque<u64>,
    pub sent_history: VecDeque<u64>,
    /// The running `systemctl` command; only one runs at a time.
    pub busy: Option<String>,
    pub message: Option<(String, Tone, Instant)>,
    last_warning: Option<String>,
    pub areas: Areas,
}

fn push(history: &mut VecDeque<u64>, value: u64) {
    if history.len() == HISTORY {
        history.pop_front();
    }
    history.push_back(value);
}

impl App {
    pub fn new() -> Self {
        let mut app = App::default();
        app.views[Tab::Processes as usize].sort = Some((3, true));
        app
    }

    pub fn tab(&self) -> Tab {
        Tab::ALL[self.tab]
    }

    pub fn view(&self) -> &View {
        &self.views[self.tab]
    }

    fn view_mut(&mut self) -> &mut View {
        &mut self.views[self.tab]
    }

    pub fn loading(&self) -> bool {
        self.view().loading
    }

    /// Shows a one-line message in the footer; tool errors may span several lines.
    pub fn say(&mut self, text: impl Into<String>, tone: Tone) {
        let text = text
            .into()
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ");
        self.message = Some((text, tone, Instant::now()));
    }

    /// Shows a warning a command printed. Automatic reloads repeat the same warning, so
    /// it is shown again only after a different one.
    pub fn warn(&mut self, warning: String) {
        if self.last_warning.as_ref() != Some(&warning) {
            self.say(format!("warning: {warning}"), Tone::Warn);
            self.last_warning = Some(warning);
        }
    }

    /// Drops an expired message; true when the screen changed.
    pub fn expire_message(&mut self, now: Instant) -> bool {
        let expired = self
            .message
            .as_ref()
            .is_some_and(|(_, _, at)| now.duration_since(*at) >= MESSAGE_TIME);
        if expired {
            self.message = None;
        }
        expired
    }

    /// The load the open tab needs now, if any.
    pub fn due_load(&mut self, now: Instant) -> Option<Request> {
        let (tab, paused) = (self.tab(), self.paused);
        let view = self.view_mut();
        if tab == Tab::Processes || view.loading {
            return None;
        }
        let due = match (view.loaded_at, tab.refresh_every()) {
            (None, _) => true,
            (Some(at), Some(every)) => !paused && now.duration_since(at) >= every,
            (Some(_), None) => false,
        };
        due.then(|| {
            view.loading = true;
            view.load_id += 1;
            Request::Load {
                tab,
                all: view.all,
                id: view.load_id,
            }
        })
    }

    fn reload(&mut self, tab: Tab) {
        let view = &mut self.views[tab as usize];
        view.loaded_at = None;
        // A load already running may hold data from before the change; its id is now old.
        view.loading = false;
        view.load_id += 1;
    }

    fn finish_load(&mut self, tab: Tab, id: u64) -> bool {
        let view = &mut self.views[tab as usize];
        if view.load_id != id {
            return false;
        }
        view.loading = false;
        view.loaded_at = Some(Instant::now());
        true
    }

    pub fn page_loaded(&mut self, tab: Tab, id: u64, page: Result<Page, String>) {
        if self.finish_load(tab, id) {
            self.views[tab as usize].set_page(page);
        }
    }

    pub fn health_loaded(&mut self, id: u64, health: Health) {
        if self.finish_load(Tab::Overview, id) {
            self.health = Some(health);
        }
    }

    pub fn sampled(&mut self, sample: Result<Sample, String>) {
        if self.paused {
            return;
        }
        let page = match &sample {
            Ok(s) => {
                push(&mut self.cpu_history, s.cpu.round() as u64);
                push(&mut self.received_history, s.received_per_second);
                push(&mut self.sent_history, s.sent_per_second);
                Ok(page::processes(&s.processes))
            }
            Err(e) => Err(e.clone()),
        };
        self.views[Tab::Processes as usize].set_page(page);
        self.sample = Some(sample);
    }

    fn open_waiting(&mut self, title: String) {
        self.overlay = Some(Overlay {
            title,
            lines: vec![("Loading…".into(), Tone::Dim)],
            scroll: 0,
            waiting: true,
        });
    }

    pub fn detail_loaded(&mut self, title: &str, lines: Vec<(String, Tone)>) {
        if let Some(overlay) = &mut self.overlay
            && overlay.waiting
            && overlay.title == title
        {
            overlay.lines = lines;
            overlay.waiting = false;
        }
    }

    pub fn prepared(&mut self, action: Action, result: Result<Status, String>) {
        // The user has moved on; keys meant for the filter or another view must not answer.
        if self.filtering || self.help || self.overlay.is_some() || self.tab() != Tab::Services {
            return;
        }
        match result {
            Ok(before) => self.confirm = Some(Confirm::Service(action, before)),
            Err(e) => self.say(format!("error: {e}"), Tone::Bad),
        }
    }

    pub fn applied(&mut self, result: Result<services::Change, String>) {
        self.busy = None;
        match result {
            Ok(change) => self.say(change.to_string().trim_end(), Tone::Good),
            Err(e) => self.say(format!("error: {e}"), Tone::Bad),
        }
        self.reload(Tab::Services);
        self.reload(Tab::Overview);
    }

    pub fn terminated(&mut self, pid: u32, result: Result<(), String>) {
        match result {
            Ok(()) => self.say(format!("sent SIGTERM to process {pid}"), Tone::Good),
            Err(e) => self.say(format!("error: {e}"), Tone::Bad),
        }
    }

    fn move_cursor(&mut self, delta: isize) {
        if let Some(overlay) = &mut self.overlay {
            overlay.scroll = overlay
                .scroll
                .saturating_add_signed(delta)
                .min(self.areas.overlay_max_scroll);
            return;
        }
        let view = self.view_mut();
        let last = view.visible.len().saturating_sub(1);
        view.cursor = view.cursor.saturating_add_signed(delta).min(last);
    }

    fn switch_tab(&mut self, tab: usize) {
        self.tab = tab;
        self.filtering = false;
    }

    fn unit(&self) -> Option<String> {
        match self.view().selected()?.target.as_ref()? {
            Target::Unit(unit) => Some(unit.clone()),
            Target::Process { .. } => None,
        }
    }

    fn change(&mut self, action: Action) -> Option<Request> {
        let unit = self.unit()?;
        if let Some(running) = &self.busy {
            let text = format!("wait for 'systemctl {running}' to finish");
            self.say(text, Tone::Warn);
            return None;
        }
        Some(Request::Prepare(action, unit))
    }

    fn open_detail(&mut self) -> Option<Request> {
        if let Some(unit) = self.unit() {
            self.open_waiting(format!("{unit} status"));
            return Some(Request::Status(unit));
        }
        let view = self.view();
        let Some(Ok(page)) = &view.page else {
            return None;
        };
        let row = view.selected()?;
        let columns = page.headers.iter().copied().zip(&row.cells);
        let mut lines: Vec<(String, Tone)> = columns
            .map(|(header, cell)| (header, cell.text.as_str()))
            .chain(
                row.extra
                    .iter()
                    .map(|(label, value)| (*label, value.as_str())),
            )
            .flat_map(|(label, value)| field_lines(label, value))
            .collect();
        if lines.is_empty() {
            lines.push(("-".into(), Tone::Dim));
        }
        self.overlay = Some(Overlay {
            title: format!("{} detail", self.tab().title()),
            lines,
            scroll: 0,
            waiting: false,
        });
        None
    }

    fn handle_filter(&mut self, code: KeyCode) {
        let view = &mut self.views[self.tab];
        match code {
            KeyCode::Enter => self.filtering = false,
            KeyCode::Esc => {
                self.filtering = false;
                view.filter.clear();
            }
            KeyCode::Backspace => {
                view.filter.pop();
            }
            KeyCode::Char(c) => view.filter.push(c),
            KeyCode::Up => return self.move_cursor(-1),
            KeyCode::Down => return self.move_cursor(1),
            _ => return,
        }
        let view = self.view_mut();
        if code != KeyCode::Enter {
            view.cursor = 0;
        }
        view.update_visible();
    }

    /// Updates state for one key press; returns work that needs the system.
    pub fn handle(&mut self, code: KeyCode, modifiers: KeyModifiers) -> Option<Request> {
        if modifiers.contains(KeyModifiers::CONTROL) {
            self.quit |= code == KeyCode::Char('c');
            return None;
        }
        if let Some(confirm) = self.confirm.take() {
            if code != KeyCode::Char('y') {
                self.say("cancelled, nothing was changed", Tone::Dim);
                return None;
            }
            return Some(match confirm {
                Confirm::Service(action, before) => {
                    self.busy = Some(format!("{} {}", action.verb(), before.unit));
                    Request::Apply(action, before)
                }
                Confirm::Terminate {
                    pid, start_ticks, ..
                } => Request::Terminate { pid, start_ticks },
            });
        }
        if self.help {
            self.help = false;
            return None;
        }
        if self.filtering {
            self.handle_filter(code);
            return None;
        }
        match code {
            KeyCode::Esc | KeyCode::Char('q') if self.overlay.is_some() => self.overlay = None,
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('?') => self.help = true,
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::PageUp => self.move_cursor(-20),
            KeyCode::PageDown => self.move_cursor(20),
            KeyCode::Home | KeyCode::Char('g') => self.move_cursor(isize::MIN),
            KeyCode::End | KeyCode::Char('G') => self.move_cursor(isize::MAX),
            _ if self.overlay.is_some() => {}
            KeyCode::Right | KeyCode::Tab => self.switch_tab((self.tab + 1) % Tab::ALL.len()),
            KeyCode::Left | KeyCode::BackTab => {
                self.switch_tab((self.tab + Tab::ALL.len() - 1) % Tab::ALL.len())
            }
            KeyCode::Char(c @ '1'..='8') => self.switch_tab(c as usize - '1' as usize),
            KeyCode::Char('p') => self.paused = !self.paused,
            KeyCode::Char('r') => self.reload(self.tab()),
            KeyCode::Char('a') if self.tab().has_all() => {
                let view = self.view_mut();
                view.all = !view.all;
                self.reload(self.tab());
            }
            _ if self.tab() == Tab::Overview => {}
            KeyCode::Char('/') => self.filtering = true,
            KeyCode::Esc => {
                let view = self.view_mut();
                view.filter.clear();
                view.update_visible();
            }
            KeyCode::Char('o') => self.view_mut().cycle_sort(),
            KeyCode::Char('O') => {
                let view = self.view_mut();
                if let Some((_, descending)) = &mut view.sort {
                    *descending = !*descending;
                }
                view.update_visible();
            }
            KeyCode::Enter => return self.open_detail(),
            KeyCode::Char('l') => {
                let unit = self.unit()?;
                self.open_waiting(format!("{unit} logs"));
                return Some(Request::Logs(unit));
            }
            KeyCode::Char('s') => return self.change(Action::Start),
            KeyCode::Char('t') => return self.change(Action::Stop),
            KeyCode::Char('R') => return self.change(Action::Restart),
            KeyCode::Char('x') => {
                if let Some(Target::Process {
                    pid,
                    start_ticks,
                    name,
                }) = self.view().selected().and_then(|r| r.target.clone())
                {
                    self.confirm = Some(Confirm::Terminate {
                        pid,
                        start_ticks,
                        name,
                    });
                }
            }
            _ => {}
        }
        None
    }

    /// The mouse only navigates; it never confirms or starts a change.
    pub fn handle_mouse(&mut self, event: MouseEvent) {
        if self.confirm.is_some() || self.help {
            return;
        }
        match event.kind {
            MouseEventKind::ScrollUp => self.move_cursor(-3),
            MouseEventKind::ScrollDown => self.move_cursor(3),
            MouseEventKind::Down(MouseButton::Left) if self.overlay.is_none() => {
                let at = (event.column, event.row).into();
                if let Some(tab) = self.areas.tabs.iter().position(|area| area.contains(at)) {
                    self.switch_tab(tab);
                } else if self.areas.rows.contains(at) {
                    let line = usize::from(event.row - self.areas.rows.y);
                    let view = self.view_mut();
                    if view.offset + line < view.visible.len() {
                        view.cursor = view.offset + line;
                    }
                }
            }
            _ => {}
        }
    }
}

/// `label  value`, with the lines of a longer value kept apart.
fn field_lines(label: &str, value: &str) -> Vec<(String, Tone)> {
    let mut lines = vec![(label.to_string(), Tone::Accent)];
    lines.extend(value.lines().map(|l| (format!("  {l}"), Tone::Normal)));
    lines
}

/// Problems worth attention, worst first.
pub fn alerts(
    failed: Result<Vec<String>, String>,
    filesystems: &[Filesystem],
    reboot_required: bool,
) -> Vec<(String, Tone)> {
    let mut alerts = Vec::new();
    match failed {
        Ok(units) => alerts.extend(
            units
                .iter()
                .map(|unit| (format!("Failed service: {unit}"), Tone::Bad)),
        ),
        Err(e) => alerts.push((format!("Services unknown: {e}"), Tone::Dim)),
    }
    for fs in filesystems {
        let mut check = |percent: Option<u64>, what: &str| {
            if let Some(p) = percent.filter(|p| *p >= 75) {
                let text = format!("{} is {p}% full{what}", fs.mount_point);
                alerts.push((text, page::load_tone(p as f64)));
            }
        };
        check(fs.use_percent, "");
        check(fs.inodes_use_percent, " (inodes)");
    }
    if reboot_required {
        alerts.push(("Reboot required by package updates".into(), Tone::Warn));
    }
    alerts.sort_by_key(|(_, tone)| match tone {
        Tone::Bad => 0,
        Tone::Warn => 1,
        _ => 2,
    });
    alerts
}

/// Problems visible in the live sample.
pub fn live_alerts(sample: &Sample) -> Vec<(String, Tone)> {
    let m = &sample.info.memory;
    let used = m.total_bytes.saturating_sub(m.available_bytes);
    let memory = used as f64 / m.total_bytes.max(1) as f64 * 100.0;
    let mut alerts = Vec::new();
    if memory >= 75.0 {
        alerts.push((
            format!(
                "Memory is {memory:.0}% used, {} available",
                format::bytes(m.available_bytes)
            ),
            page::load_tone(memory),
        ));
    }
    let load = sample.info.load_average[1];
    if load > sample.info.cpu_threads as f64 {
        alerts.push((
            format!(
                "Load {load:.1} over 5 minutes exceeds {} CPUs",
                sample.info.cpu_threads
            ),
            Tone::Warn,
        ));
    }
    alerts
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::services::{Service, Services};

    pub fn press(app: &mut App, code: KeyCode) -> Option<Request> {
        app.handle(code, KeyModifiers::NONE)
    }

    pub fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            press(app, KeyCode::Char(c));
        }
    }

    fn unit(name: &str, active: &str) -> Service {
        Service {
            unit: name.into(),
            load: "loaded".into(),
            active: active.into(),
            sub: active.into(),
            description: format!("{name} daemon"),
        }
    }

    pub fn status(unit: &str) -> Status {
        Status {
            unit: unit.into(),
            description: String::new(),
            load_state: "loaded".into(),
            unit_file_state: None,
            active_state: "active".into(),
            sub_state: "running".into(),
            main_pid: None,
            since: None,
            unit_file: None,
        }
    }

    /// On the Services tab with ssh, cron (failed) and nginx loaded.
    pub fn services_app() -> App {
        let mut app = App::new();
        app.tab = Tab::Services as usize;
        let request = app.due_load(Instant::now());
        let Some(Request::Load { id, .. }) = request else {
            panic!("{request:?}")
        };
        let list = Services(vec![
            unit("ssh.service", "active"),
            unit("cron.service", "failed"),
            unit("nginx.service", "active"),
        ]);
        app.page_loaded(Tab::Services, id, Ok(page::services(&list)));
        app
    }

    fn selected_unit(app: &App) -> Option<String> {
        app.unit()
    }

    #[test]
    fn tabs_wrap_and_number_keys_select() {
        let mut app = App::new();
        press(&mut app, KeyCode::Left);
        assert_eq!(app.tab(), Tab::Security);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.tab(), Tab::Overview);
        press(&mut app, KeyCode::Char('3'));
        assert_eq!(app.tab(), Tab::Services);
    }

    #[test]
    fn loads_only_when_due_and_drops_stale_results() {
        let mut app = App::new();
        app.tab = Tab::Disk as usize;
        let now = Instant::now();
        let Some(Request::Load { id: first, .. }) = app.due_load(now) else {
            panic!()
        };
        assert_eq!(app.due_load(now), None, "already loading");
        press(&mut app, KeyCode::Char('a'));
        let Some(Request::Load { all: true, id, .. }) = app.due_load(now) else {
            panic!()
        };
        app.page_loaded(Tab::Disk, first, Err("old".into()));
        assert!(
            app.view().page.is_none(),
            "result of the old load is ignored"
        );
        app.page_loaded(Tab::Disk, id, Err("new".into()));
        assert!(app.view().page.is_some());
        assert_eq!(app.due_load(now), None, "fresh");
        assert!(app.due_load(now + Duration::from_secs(11)).is_some());
        app.views[Tab::Disk as usize].loading = false;
        app.paused = true;
        assert_eq!(app.due_load(now + Duration::from_secs(11)), None);
    }

    #[test]
    fn processes_and_slow_checks_never_reload_on_their_own() {
        let mut app = App::new();
        let later = Instant::now() + Duration::from_secs(3600);
        app.tab = Tab::Processes as usize;
        assert_eq!(app.due_load(later), None);
        app.tab = Tab::Security as usize;
        let Some(Request::Load { id, .. }) = app.due_load(Instant::now()) else {
            panic!()
        };
        app.page_loaded(Tab::Security, id, Err("x".into()));
        assert_eq!(app.due_load(later), None);
        press(&mut app, KeyCode::Char('r'));
        assert!(app.due_load(later).is_some());
    }

    #[test]
    fn filter_matches_any_cell_and_esc_clears_it() {
        let mut app = services_app();
        press(&mut app, KeyCode::Char('/'));
        type_text(&mut app, "FAIL");
        assert!(app.filtering);
        assert_eq!(app.view().visible.len(), 1);
        assert_eq!(selected_unit(&app).as_deref(), Some("cron.service"));
        press(&mut app, KeyCode::Char('q'));
        assert!(!app.quit, "q is typed into the filter");
        press(&mut app, KeyCode::Backspace);
        press(&mut app, KeyCode::Enter);
        assert!(!app.filtering && app.view().filter == "FAIL");
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.view().visible.len(), 3);
    }

    #[test]
    fn sort_cycles_columns_and_keeps_numbers_highest_first() {
        let mut app = services_app();
        press(&mut app, KeyCode::Char('o'));
        assert_eq!(app.view().sort, Some((0, false)));
        assert_eq!(selected_unit(&app).as_deref(), Some("cron.service"));
        press(&mut app, KeyCode::Char('O'));
        assert_eq!(selected_unit(&app).as_deref(), Some("ssh.service"));
        for _ in 0..4 {
            press(&mut app, KeyCode::Char('o'));
        }
        assert_eq!(app.view().sort, None, "past the last column");
    }

    #[test]
    fn cursor_follows_its_row_when_the_page_reloads() {
        let mut app = services_app();
        press(&mut app, KeyCode::Down);
        assert_eq!(selected_unit(&app).as_deref(), Some("cron.service"));
        let reordered = Services(vec![unit("cron.service", "failed"), unit("a", "active")]);
        app.reload(Tab::Services);
        let Some(Request::Load { id, .. }) = app.due_load(Instant::now()) else {
            panic!()
        };
        app.page_loaded(Tab::Services, id, Ok(page::services(&reordered)));
        assert_eq!(selected_unit(&app).as_deref(), Some("cron.service"));
    }

    #[test]
    fn service_change_asks_first_and_only_y_confirms() {
        let mut app = services_app();
        assert_eq!(
            press(&mut app, KeyCode::Char('t')),
            Some(Request::Prepare(Action::Stop, "ssh.service".into()))
        );
        app.prepared(Action::Stop, Ok(status("ssh.service")));
        for key in [
            KeyCode::Char('n'),
            KeyCode::Char('Y'),
            KeyCode::Enter,
            KeyCode::Esc,
        ] {
            assert_eq!(press(&mut app, key), None);
            assert!(app.confirm.is_none(), "{key:?} cancels");
            app.prepared(Action::Stop, Ok(status("ssh.service")));
        }
        assert_eq!(
            press(&mut app, KeyCode::Char('y')),
            Some(Request::Apply(Action::Stop, status("ssh.service")))
        );
        assert!(app.busy.is_some());
        assert_eq!(press(&mut app, KeyCode::Char('s')), None, "one at a time");
        app.applied(Err("boom".into()));
        assert!(app.busy.is_none());
        assert!(app.message.as_ref().is_some_and(|m| m.0.contains("boom")));
    }

    #[test]
    fn a_late_preparation_does_not_open_a_dialog_elsewhere() {
        let mut app = services_app();
        press(&mut app, KeyCode::Char('R'));
        press(&mut app, KeyCode::Char('/'));
        app.prepared(Action::Restart, Ok(status("ssh.service")));
        assert!(app.confirm.is_none(), "keys would answer it");
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('1'));
        app.prepared(Action::Restart, Ok(status("ssh.service")));
        assert!(app.confirm.is_none());
    }

    #[test]
    fn actions_only_apply_to_their_kind_of_row() {
        let mut app = services_app();
        assert_eq!(press(&mut app, KeyCode::Char('x')), None);
        assert!(app.confirm.is_none());
        app.tab = Tab::Disk as usize;
        assert_eq!(press(&mut app, KeyCode::Char('s')), None);
    }

    #[test]
    fn terminate_needs_confirmation() {
        let mut app = App::new();
        let process = crate::processes::Process {
            pid: 42,
            parent_pid: 1,
            user: "ana".into(),
            state: 'S',
            cpu_percent: 1.0,
            memory_bytes: 1,
            threads: 1,
            start_ticks: 7,
            name: "worker".into(),
            command: "worker --x".into(),
        };
        app.views[Tab::Processes as usize].set_page(Ok(page::processes(&[process])));
        app.tab = Tab::Processes as usize;
        assert_eq!(press(&mut app, KeyCode::Char('x')), None);
        assert_eq!(
            app.confirm.as_ref().map(Confirm::question).as_deref(),
            Some("terminate worker (PID 42)?")
        );
        assert_eq!(
            press(&mut app, KeyCode::Char('y')),
            Some(Request::Terminate {
                pid: 42,
                start_ticks: 7
            })
        );
    }

    #[test]
    fn detail_shows_every_column_and_overlay_keys_stay_inside() {
        let mut app = services_app();
        app.tab = Tab::Disk as usize;
        app.views[Tab::Disk as usize].set_page(Ok(Page {
            summary: Vec::new(),
            headers: &["Mounted on", "Source"],
            rows: vec![Row {
                cells: vec![
                    page::Cell {
                        text: "/".into(),
                        ..Default::default()
                    },
                    page::Cell {
                        text: "/dev/sda1".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
        }));
        assert_eq!(press(&mut app, KeyCode::Enter), None);
        let texts: Vec<&str> = app
            .overlay
            .as_ref()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.0.as_str())
            .collect();
        assert_eq!(texts, ["Mounted on", "  /", "Source", "  /dev/sda1"]);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.tab(), Tab::Disk);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.overlay.is_none() && !app.quit);
    }

    #[test]
    fn unit_details_wait_for_their_own_result() {
        let mut app = services_app();
        assert_eq!(
            press(&mut app, KeyCode::Enter),
            Some(Request::Status("ssh.service".into()))
        );
        app.detail_loaded("cron.service status", vec![("x".into(), Tone::Normal)]);
        assert!(app.overlay.as_ref().unwrap().waiting);
        app.detail_loaded("ssh.service status", vec![("ok".into(), Tone::Normal)]);
        assert_eq!(app.overlay.as_ref().unwrap().lines[0].0, "ok");
    }

    #[test]
    fn mouse_selects_tabs_and_rows_but_never_confirms() {
        let mut app = services_app();
        app.areas.tabs = vec![Rect::new(0, 1, 10, 1), Rect::new(10, 1, 10, 1)];
        app.areas.rows = Rect::new(0, 5, 80, 10);
        let click = |column, row| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_mouse(click(3, 7));
        assert_eq!(selected_unit(&app).as_deref(), Some("nginx.service"));
        app.handle_mouse(click(3, 12));
        assert_eq!(app.view().cursor, 2, "below the last row");
        app.confirm = Some(Confirm::Service(Action::Stop, status("x")));
        app.handle_mouse(click(12, 1));
        assert_eq!(app.tab(), Tab::Services);
        assert!(app.confirm.is_some());
        app.confirm = None;
        app.handle_mouse(click(12, 1));
        assert_eq!(app.tab(), Tab::Processes);
    }

    #[test]
    fn warnings_are_not_repeated_by_reloads() {
        let mut app = App::new();
        app.warn("ss: x".into());
        app.message = None;
        app.warn("ss: x".into());
        assert!(app.message.is_none());
        app.warn("ip: y".into());
        assert!(app.message.is_some());
        assert!(app.expire_message(Instant::now() + MESSAGE_TIME));
    }

    #[test]
    fn alerts_put_the_worst_first() {
        let fs = |mount: &str, percent| Filesystem {
            source: "/dev/x".into(),
            fstype: "ext4".into(),
            mount_point: mount.into(),
            size_bytes: 100,
            used_bytes: percent,
            available_bytes: 100 - percent,
            use_percent: Some(percent),
            inodes_total: 0,
            inodes_used: 0,
            inodes_free: 0,
            inodes_use_percent: None,
        };
        let alerts = alerts(
            Ok(vec!["cron.service".into()]),
            &[fs("/", 80), fs("/srv", 95), fs("/boot", 10)],
            true,
        );
        let texts: Vec<&str> = alerts.iter().map(|a| a.0.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Failed service: cron.service",
                "/srv is 95% full",
                "/ is 80% full",
                "Reboot required by package updates"
            ]
        );
    }
}
