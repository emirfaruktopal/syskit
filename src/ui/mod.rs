mod app;
mod page;
mod view;

use std::fs::File;
use std::io::{self, IsTerminal, Write};
use std::os::fd::{FromRawFd, RawFd};
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind,
};
use ratatui::crossterm::execute;

use self::app::{App, Health, Request, Tab};
use self::page::{Page, Tone};
use crate::metrics::{Sample, Sampler};
use crate::services::{Action, Change, Status};
use crate::{disk, logs, maintenance, network, processes, security, services};

const LOG_LINES: u32 = 200;
const SAMPLE_EVERY: Duration = Duration::from_secs(2);
/// Longest time a finished background load waits to be shown.
const TICK: Duration = Duration::from_millis(100);

/// Results of background work. The screen thread never waits for the system.
enum Message {
    Sample(Result<Sample, String>),
    Page(Tab, u64, Result<Page, String>),
    Health(u64, Health),
    Detail(String, Vec<(String, Tone)>),
    Prepared(Action, Result<Status, String>),
    Applied(Result<Change, String>),
    Terminated(u32, Result<(), String>),
}

fn load(tab: Tab, all: bool) -> Result<Page, String> {
    match tab {
        Tab::Overview | Tab::Processes => unreachable!("not loaded as a page"),
        Tab::Services => services::list(all).map(|r| page::services(&r)),
        Tab::Logs => {
            let entries = if all {
                logs::recent(LOG_LINES)
            } else {
                logs::errors(LOG_LINES)
            };
            entries.map(|r| page::logs(&r, all))
        }
        Tab::Disk => disk::usage(all).map(|r| page::disk(&r)),
        Tab::Network => Ok(page::network(&network::interfaces()?, &network::ports()?)),
        Tab::Updates => maintenance::check().map(|r| page::updates(&r)),
        Tab::Security => Ok(page::security(&security::audit())),
    }
}

fn health() -> Health {
    let failed = services::failed().map(|s| s.0.into_iter().map(|s| s.unit).collect());
    let (filesystems, disk_error) = match disk::usage(false) {
        Ok(usage) => (usage.0, None),
        Err(e) => (Vec::new(), Some((format!("Disks unknown: {e}"), Tone::Dim))),
    };
    let mut alerts = app::alerts(failed, &filesystems, maintenance::reboot_required());
    alerts.extend(disk_error);
    Health {
        alerts,
        filesystems,
    }
}

fn detail(result: Result<String, String>) -> Vec<(String, Tone)> {
    match result {
        Ok(text) => text.lines().map(|l| (l.into(), Tone::Normal)).collect(),
        Err(e) => vec![(format!("error: {e}"), Tone::Bad)],
    }
}

fn unit_logs(unit: &str) -> Vec<(String, Tone)> {
    let page = match logs::service(unit, LOG_LINES) {
        Ok(entries) => page::logs(&entries, true),
        Err(e) => return detail(Err(e)),
    };
    if page.rows.is_empty() {
        return vec![("No journal entries".into(), Tone::Dim)];
    }
    page.rows
        .iter()
        .map(|row| {
            let [time, priority, _, message] = &row.cells[..] else {
                unreachable!("log rows have four cells");
            };
            let tone = match priority.tone {
                Tone::Bad | Tone::Warn => priority.tone,
                _ => Tone::Normal,
            };
            (format!("{}  {}", time.text, message.text), tone)
        })
        .collect()
}

fn work(request: Request) -> Message {
    match request {
        Request::Load {
            tab: Tab::Overview,
            id,
            ..
        } => Message::Health(id, health()),
        Request::Load { tab, all, id } => Message::Page(tab, id, load(tab, all)),
        Request::Status(unit) => Message::Detail(
            format!("{unit} status"),
            detail(services::status(&unit).map(|s| s.to_string())),
        ),
        Request::Logs(unit) => Message::Detail(format!("{unit} logs"), unit_logs(&unit)),
        Request::Prepare(action, unit) => {
            Message::Prepared(action, services::prepare(action, &unit))
        }
        Request::Apply(action, before) => Message::Applied(services::apply(action, &before)),
        Request::Terminate { pid, start_ticks } => {
            Message::Terminated(pid, processes::terminate(pid, start_ticks))
        }
    }
}

/// Sends a sample every two seconds until the UI is gone.
fn sample_loop(tx: &Sender<Message>) {
    let mut sampler = match Sampler::new() {
        Ok(sampler) => sampler,
        Err(e) => {
            let _ = tx.send(Message::Sample(Err(e)));
            return;
        }
    };
    // A short first interval, so the first values appear quickly.
    let mut wait = Duration::from_millis(400);
    loop {
        thread::sleep(wait);
        wait = SAMPLE_EVERY;
        if tx.send(Message::Sample(sampler.sample())).is_err() {
            return;
        }
    }
}

fn receive(app: &mut App, message: Message) {
    match message {
        Message::Sample(sample) => app.sampled(sample),
        Message::Page(tab, id, page) => app.page_loaded(tab, id, page),
        Message::Health(id, health) => app.health_loaded(id, health),
        Message::Detail(title, lines) => app.detail_loaded(&title, lines),
        Message::Prepared(action, result) => app.prepared(action, result),
        Message::Applied(result) => app.applied(result),
        Message::Terminated(pid, result) => app.terminated(pid, result),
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

fn restore_screen() {
    let _ = execute!(io::stdout(), DisableMouseCapture);
    ratatui::restore();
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
        let _ = execute!(io::stdout(), DisableMouseCapture);
        ratatui_hook(info);
        // A panic in a background thread would leave the UI running on a restored terminal.
        if thread::current().name() != Some("main") {
            std::process::exit(101);
        }
    }));

    let result = execute!(io::stdout(), EnableMouseCapture)
        .map_err(|e| format!("cannot enable the mouse: {e}"))
        .and_then(|()| event_loop(&mut terminal, &mut capture));
    restore_screen();
    drop(capture);
    result
}

fn event_loop(terminal: &mut DefaultTerminal, capture: &mut StderrCapture) -> Result<(), String> {
    let (tx, rx): (Sender<Message>, Receiver<Message>) = mpsc::channel();
    let sampler_tx = tx.clone();
    thread::spawn(move || sample_loop(&sampler_tx));
    let start = |request: Request| {
        let tx = tx.clone();
        thread::spawn(move || {
            let _ = tx.send(work(request));
        });
    };

    let mut app = App::new();
    let mut redraw = true;
    while !app.quit {
        if let Some(request) = app.due_load(Instant::now()) {
            start(request);
            redraw = true;
        }
        if redraw {
            terminal
                .draw(|frame| view::render(&mut app, frame))
                .map_err(|e| format!("cannot draw: {e}"))?;
        }
        redraw = app.expire_message(Instant::now());
        if event::poll(TICK).map_err(|e| format!("cannot read input: {e}"))? {
            redraw = true;
            match event::read().map_err(|e| format!("cannot read input: {e}"))? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    app.message = None;
                    if let Some(request) = app.handle(key.code, key.modifiers) {
                        start(request);
                    }
                }
                Event::Mouse(mouse) => app.handle_mouse(mouse),
                _ => {}
            }
        }
        for message in rx.try_iter() {
            receive(&mut app, message);
            redraw = true;
        }
        if let Some(warning) = capture.take_last_line() {
            app.warn(warning);
            redraw = true;
        }
    }
    Ok(())
}
