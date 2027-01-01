//! The thread that holds the model. The panel asks, and is called back whenever there is more text to show.

use crate::Res;
use rustix::event::{EventfdFlags, eventfd};
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use sokuvert_engine::{Language, Translator};
use std::ops::ControlFlow;
use std::path::PathBuf;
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
    Translate(u64, String),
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
    pub fn start(model: PathBuf, threads: Option<usize>) -> Res<Self> {
        let bell = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        let shared = Arc::new(Shared {
            latest: AtomicU64::new(0),
            answer: Mutex::default(),
            bell,
        });
        let (requests, inbox) = mpsc::channel();
        let theirs = shared.clone();
        std::thread::Builder::new()
            .name("translator".into())
            .spawn(move || work(model, threads, inbox, &theirs))?;
        Ok(Self { requests, shared })
    }

    /// Starts to translate `text` and gives up on everything asked before.
    pub fn ask(&self, text: String) -> u64 {
        let id = self.shared.latest.fetch_add(1, SeqCst) + 1;
        let _ = self.requests.send(Request::Translate(id, text));
        id
    }

    /// Gives up on the current translation.
    pub fn cancel(&self) {
        self.shared.latest.fetch_add(1, SeqCst);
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

fn work(model: PathBuf, threads: Option<usize>, inbox: mpsc::Receiver<Request>, shared: &Shared) {
    let load = || {
        Translator::load(&model, threads).map_err(|e| {
            if model.exists() {
                e.to_string()
            } else {
                "The model is missing. Run: sokuvert setup".into()
            }
        })
    };
    // A failure is not kept. The next request tries again, because the model may be there by then.
    let mut translator = load().ok();
    let mut first = inbox.try_recv().ok();
    if let (Some(t), None) = (&mut translator, &first) {
        t.warm_up();
    }
    while let Some(request) = first.take().or_else(|| inbox.recv().ok()) {
        let Request::Translate(id, text) = request else {
            translator = None;
            continue;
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
        let mut translate = || -> Result<(), String> {
            if Language::is_other(&text) {
                return Err("This is neither Chinese nor English.".into());
            }
            let t = match &mut translator {
                Some(t) => t,
                none => none.insert(load()?),
            };
            let show = |part: &str| {
                if !current() {
                    return ControlFlow::Break(());
                }
                shared.update(|a| a.text += part);
                ControlFlow::Continue(())
            };
            t.translate(&text, Language::to_read(&text), show)
                .map_err(|e| e.to_string())?;
            Ok(())
        };
        let error = translate().err();
        if current() {
            shared.update(|a| (a.done, a.error) = (true, error));
        }
    }
}
