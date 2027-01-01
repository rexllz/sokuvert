//! The thread that holds the model. The panel asks, and is called back whenever there is more text to show.

use crate::{Res, config::Config};
use rustix::event::{EventfdFlags, eventfd};
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use sokuvert_engine::{Language, Translator};
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, PoisonError, mpsc};

#[derive(Clone, Default)]
pub struct Answer {
    /// The number that `ask` returned.
    pub id: u64,
    pub text: String,
    pub done: bool,
    pub error: Option<String>,
}

enum Request {
    Translate(u64, String, Language),
    /// Load the model, because a translation is about to come.
    Wake,
    /// Free the memory of the model. The next translation loads it again.
    Rest,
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
    /// Starts the thread. With `now` it loads the model before it is asked anything.
    pub fn start(config: &Config, now: bool) -> Res<Self> {
        let bell = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        let shared = Arc::new(Shared {
            latest: AtomicU64::new(0),
            answer: Mutex::default(),
            bell,
        });
        let (requests, inbox) = mpsc::channel();
        let theirs = shared.clone();
        let (file, threads, into) = (config.model.clone(), config.threads, config.into);
        std::thread::Builder::new()
            .name("translator".into())
            .spawn(move || work(&file, threads, into, &inbox, &theirs))?;
        let worker = Self { requests, shared };
        if now {
            worker.wake();
        }
        Ok(worker)
    }

    /// Starts to translate `text` into `to`, and gives up on everything asked before.
    pub fn ask(&self, text: String, to: Language) -> u64 {
        let id = self.shared.latest.fetch_add(1, SeqCst) + 1;
        let _ = self.requests.send(Request::Translate(id, text, to));
        id
    }

    /// Gives up on the current translation.
    pub fn cancel(&self) {
        self.shared.latest.fetch_add(1, SeqCst);
    }

    pub fn wake(&self) {
        let _ = self.requests.send(Request::Wake);
    }

    pub fn rest(&self) {
        let _ = self.requests.send(Request::Rest);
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

fn load(file: &Path, threads: Option<usize>) -> Result<Translator, String> {
    Translator::load(file, threads).map_err(|e| {
        if file.exists() {
            e.to_string()
        } else {
            "The model is missing. Run: sokuvert setup".into()
        }
    })
}

fn work(file: &Path, threads: Option<usize>, into: [Language; 2], inbox: &mpsc::Receiver<Request>, shared: &Shared) {
    let (mut model, mut next) = (None, None);
    while let Some(request) = next.take().or_else(|| inbox.recv().ok()) {
        let (id, text, to) = match request {
            Request::Translate(id, text, to) => (id, text, to),
            Request::Rest => {
                model = None;
                continue;
            }
            Request::Wake if model.is_some() => continue,
            Request::Wake => {
                // A failure is not kept. The next request tries again, because the model may be there by then.
                model = load(file, threads).ok();
                next = inbox.try_recv().ok();
                if let (Some(model), None) = (&mut model, &next) {
                    let _ = model.warm_up(&into);
                }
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
        let loaded = match &mut model {
            Some(model) => Ok(model),
            none => load(file, threads).map(|m| none.insert(m)),
        };
        let error = loaded
            .and_then(|m| m.translate(&text, to, show).map_err(|e| e.to_string()))
            .err();
        if current() {
            shared.update(|a| (a.done, a.error) = (true, error));
        }
    }
}
