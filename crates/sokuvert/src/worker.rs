//! The thread that holds the model. The panel asks, and is called back whenever there is more text to show.

use crate::{Res, config::Config, config::Route};
use rustix::event::{EventfdFlags, eventfd};
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use sokuvert_engine::{Language, Translator};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

/// How long the large model stays in memory after its last use. It needs 1.4 GB, and is back in a fifth of a second.
const LARGE_STAYS: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Default)]
pub struct Answer {
    /// The number that `ask` returned.
    pub id: u64,
    pub text: String,
    pub done: bool,
    pub error: Option<String>,
}

enum Request {
    Translate(u64, String, Route),
    /// Free the memory of the models. The next translation loads what it needs again.
    Rest,
    /// The same for the small model only, or load it again.
    Small(bool),
}

struct Shared {
    latest: AtomicU64,
    answer: Mutex<Answer>,
    bell: OwnedFd,
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut Answer)) {
        change(&mut self.answer.lock().unwrap_or_else(PoisonError::into_inner));
        // This fails only if nobody has looked for 2^64 rings.
        let _ = rustix::io::write(&self.bell, &1u64.to_ne_bytes());
    }
}

pub struct Worker {
    requests: mpsc::Sender<Request>,
    shared: Arc<Shared>,
}

impl Worker {
    pub fn start(config: &Config) -> Res<Self> {
        let bell = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        let shared = Arc::new(Shared {
            latest: AtomicU64::new(0),
            answer: Mutex::default(),
            bell,
        });
        let (requests, inbox) = mpsc::channel();
        let theirs = shared.clone();
        let models = Models {
            small: (config.model.clone(), None),
            large: (config.large_model.clone(), None),
            threads: config.threads,
        };
        std::thread::Builder::new()
            .name("translator".into())
            .spawn(move || work(models, inbox, &theirs))?;
        Ok(Self { requests, shared })
    }

    /// Starts to translate `text` and gives up on everything asked before.
    pub fn ask(&self, text: String, route: Route) -> u64 {
        let id = self.shared.latest.fetch_add(1, SeqCst) + 1;
        let _ = self.requests.send(Request::Translate(id, text, route));
        id
    }

    /// Gives up on the current translation.
    pub fn cancel(&self) {
        self.shared.latest.fetch_add(1, SeqCst);
    }

    pub fn rest(&self) {
        let _ = self.requests.send(Request::Rest);
    }

    /// Frees the small model while nothing needs it, or loads it so that the next translation is quick.
    pub fn keep_small(&self, keep: bool) {
        let _ = self.requests.send(Request::Small(keep));
    }

    /// Becomes readable when there is something new in `answer`.
    pub fn bell(&self) -> BorrowedFd<'_> {
        self.shared.bell.as_fd()
    }

    pub fn answer(&self) -> Answer {
        let _ = rustix::io::read(&self.shared.bell, &mut [0u8; 8]);
        self.shared
            .answer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

struct Models {
    small: (PathBuf, Option<Translator>),
    large: (PathBuf, Option<Translator>),
    threads: Option<usize>,
}

impl Models {
    fn get(&mut self, large: bool) -> Result<&mut Translator, String> {
        let (file, model) = if large { &mut self.large } else { &mut self.small };
        match model {
            Some(model) => Ok(model),
            none => Ok(none.insert(load(file, self.threads)?)),
        }
    }
}

fn load(file: &Path, threads: Option<usize>) -> Result<Translator, String> {
    Translator::load(file, threads).map_err(|e| {
        if file.exists() {
            e.to_string()
        } else {
            "The model is missing. Run: sokuvert setup".into()
        }
    })
}

fn work(mut models: Models, inbox: mpsc::Receiver<Request>, shared: &Shared) {
    let mut first = inbox.try_recv().ok();
    // A failure is not kept. The next request tries again, because the model may be there by then.
    if !matches!(first, Some(Request::Translate(_, _, Route { large: true, .. })))
        && let Ok(model) = models.get(false)
        && first.is_none()
    {
        let _ = model.warm_up(&[Language::Chinese, Language::English]);
    }
    let mut large_used = Instant::now();
    loop {
        let request = match (first.take(), &models.large.1) {
            (Some(request), _) => request,
            (None, Some(_)) => match inbox.recv_timeout((large_used + LARGE_STAYS).duration_since(Instant::now())) {
                Ok(request) => request,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    models.large.1 = None;
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            },
            (None, None) => match inbox.recv() {
                Ok(request) => request,
                Err(mpsc::RecvError) => return,
            },
        };
        let (id, text, route) = match request {
            Request::Translate(id, text, route) => (id, text, route),
            Request::Rest => {
                (models.small.1, models.large.1) = (None, None);
                continue;
            }
            Request::Small(false) => {
                models.small.1 = None;
                continue;
            }
            Request::Small(true) => {
                let _ = models.get(false); // An error comes up again with the next translation.
                continue;
            }
        };
        let current = || shared.latest.load(SeqCst) == id;
        if !current() {
            continue;
        }
        shared.update(|a| {
            *a = Answer {
                id,
                ..Answer::default()
            }
        });
        let show = |part: &str| {
            if !current() {
                return ControlFlow::Break(());
            }
            shared.update(|a| a.text += part);
            ControlFlow::Continue(())
        };
        let error = models
            .get(route.large)
            .and_then(|m| m.translate(&text, route.to, show).map_err(|e| e.to_string()))
            .err();
        if route.large {
            large_used = Instant::now();
        }
        if current() {
            shared.update(|a| (a.done, a.error) = (true, error));
        }
    }
}
