//! Input and the single in-flight status refresh.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{Terminal, backend::Backend};

use crate::brg::{self, Status};
use crate::ui;

const REFRESH_INTERVAL: Duration = Duration::from_secs(2);
const INPUT_INTERVAL: Duration = Duration::from_millis(40);

pub fn run<B: Backend<Error = io::Error>>(terminal: &mut Terminal<B>) -> io::Result<()> {
    let mut refresh: Option<Refresh> = None;
    let mut next_read = Instant::now();
    let mut status = Status::Loading;
    let mut repaint = true;
    let color = std::env::var_os("NO_COLOR").is_none();

    loop {
        if refresh.as_ref().is_some_and(Refresh::is_finished) {
            status = refresh.take().unwrap().finish();
            repaint = true;
        }
        let now = Instant::now();
        if refresh.is_none() && now >= next_read {
            refresh = Some(Refresh::start()?);
            next_read = now + REFRESH_INTERVAL;
        }
        if repaint {
            terminal.draw(|frame| ui::draw(frame, &status, color))?;
            repaint = false;
        }
        if event::poll(INPUT_INTERVAL)? {
            match event::read()? {
                Event::Resize(_, _) => repaint = true,
                Event::Key(key)
                    if key.kind == KeyEventKind::Press
                        && ((key.code == KeyCode::Char('q') && key.modifiers.is_empty())
                            || (key.code == KeyCode::Char('c')
                                && key.modifiers.contains(KeyModifiers::CONTROL))) =>
                {
                    return Ok(());
                }
                _ => {}
            }
        }
    }
}

struct Refresh {
    cancelled: Arc<AtomicBool>,
    worker: Option<JoinHandle<Status>>,
}

impl Refresh {
    fn start() -> io::Result<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_flag = Arc::clone(&cancelled);
        let worker = thread::Builder::new().spawn(move || brg::status(&worker_flag))?;
        Ok(Self {
            cancelled,
            worker: Some(worker),
        })
    }

    fn is_finished(&self) -> bool {
        self.worker.as_ref().unwrap().is_finished()
    }

    fn finish(mut self) -> Status {
        self.worker
            .take()
            .unwrap()
            .join()
            .unwrap_or(Status::Failed("Could not read status from brg."))
    }
}

impl Drop for Refresh {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
