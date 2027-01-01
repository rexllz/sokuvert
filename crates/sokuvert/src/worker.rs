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
    requests: mpsc::Sender<(u64, String)>,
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
        let _ = self.requests.send((id, text));
        id
    }

    /// Gives up on the current translation.
    pub fn cancel(&self) {
        self.shared.latest.fetch_add(1, SeqCst);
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

fn work(model: PathBuf, threads: Option<usize>, inbox: mpsc::Receiver<(u64, String)>, shared: &Shared) {
    let mut translator = Translator::load(&model, threads).map_err(|e| {
        if model.exists() {
            e.to_string()
        } else {
            "The model is missing. Run: sokuvert setup".into()
        }
    });
    let mut first = inbox.try_recv().ok();
    if let (Ok(t), None) = (&mut translator, &first) {
        t.warm_up();
    }
    while let Some((id, text)) = first.take().or_else(|| inbox.recv().ok()) {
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
        let result = match &mut translator {
            Ok(_) if Language::is_other(&text) => Err("This is neither Chinese nor English.".to_string()),
            Ok(t) => t
                .translate(&text, Language::to_read(&text), |part| {
                    if !current() {
                        return ControlFlow::Break(());
                    }
                    shared.update(|a| a.text += part);
                    ControlFlow::Continue(())
                })
                .map_err(|e| e.to_string()),
            Err(e) => Err(e.clone()),
        };
        if current() {
            shared.update(|a| {
                a.done = true;
                a.error = result.err();
            });
        }
    }
}
