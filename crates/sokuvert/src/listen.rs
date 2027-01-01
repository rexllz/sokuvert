//! The thread that listens: it takes the sound that the computer plays and writes down what is said.

use crate::Res;
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use sokuvert_speech::{Ears, RATE, Said};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// New sound is looked at this often.
const STEP: usize = RATE * 2 / 5;
const SAMPLE: usize = size_of::<f32>();
/// Nothing arrives while no program plays anything. After this long it counts as silence, which ends a sentence.
const NO_SOUND: Duration = Duration::from_millis(500);
/// Anything quieter than this (-80 dB) is silence, for example from a player that is paused.
const FAINT: f32 = 1e-4;
/// More threads make it only a little faster, and a game needs them too.
const THREADS: usize = 4;

#[derive(Clone, Default)]
pub struct News {
    /// The model is loaded and the sound arrives.
    pub ready: bool,
    /// Sentences that are over, since the last look.
    pub ended: Vec<Said>,
    /// The current sentence so far.
    pub open: Said,
    pub error: Option<String>,
}

struct Shared {
    news: Mutex<News>,
    bell: OwnedFd,
    stop: AtomicBool,
    /// When something was last to be heard. Nobody is told, because it changes all the time.
    sound: Mutex<Instant>,
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut News)) {
        change(&mut self.news.lock().unwrap_or_else(PoisonError::into_inner));
        let _ = rustix::io::write(&self.bell, &1u64.to_ne_bytes());
    }
}

/// Listens until it is dropped.
pub struct Listener(Arc<Shared>);

impl Listener {
    /// Listens to what `output` plays, or to the usual output of the desktop. `other` is the folder with the model for
    /// Japanese and Korean.
    pub fn start(model: PathBuf, other: Option<PathBuf>, output: Option<String>) -> Res<Self> {
        let shared = Arc::new(Shared {
            news: Mutex::default(),
            bell: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
            stop: AtomicBool::new(false),
            sound: Mutex::new(Instant::now()),
        });
        let theirs = shared.clone();
        std::thread::Builder::new().name("listener".into()).spawn(move || {
            if let Err(e) = listen(&model, other, output.as_deref(), &theirs) {
                theirs.update(|n| n.error = Some(e.to_string()));
            }
        })?;
        Ok(Self(shared))
    }

    /// Becomes readable when there are news.
    pub fn bell(&self) -> BorrowedFd<'_> {
        self.0.bell.as_fd()
    }

    /// When the computer last played anything, or when this began to listen.
    pub fn last_sound(&self) -> Instant {
        *self.0.sound.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn news(&self) -> News {
        let _ = rustix::io::read(&self.0.bell, &mut [0u8; 8]);
        let mut news = self.0.news.lock().unwrap_or_else(PoisonError::into_inner);
        let ended = std::mem::take(&mut news.ended);
        News { ended, ..news.clone() }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.0.stop.store(true, SeqCst);
    }
}

/// The program that records, which ends together with this.
struct Recorder(Child, ChildStdout);

impl Recorder {
    fn start(output: Option<&str>) -> Res<Self> {
        let mut command = Command::new("pw-record");
        command
            .args(["--raw", "--format=f32", "--channels=1", "--latency=100ms"])
            .arg(format!("--rate={RATE}"))
            .args(["--properties", "{ stream.capture.sink = true, node.name = sokuvert }"])
            .args(output.map(|o| format!("--target={o}")))
            .arg("-")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: a single system call, which is allowed between fork and exec.
        unsafe {
            command.pre_exec(|| {
                // Without sound it would not notice that nobody reads any more, and stay forever.
                rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM))?;
                Ok(())
            })
        };
        let mut child = command
            .spawn()
            .map_err(|e| format!("The sound needs pw-record, which is part of PipeWire: {e}"))?;
        let out = child.stdout.take().ok_or("pw-record has no output")?;
        Ok(Self(child, out))
    }

    /// Waits for the next part of the sound and adds it to `bytes`. False if there is none for a while.
    fn read(&mut self, bytes: &mut Vec<u8>) -> Res<bool> {
        let wait = Timespec::try_from(NO_SOUND)?;
        match poll(&mut [PollFd::new(&self.1, PollFlags::IN)], Some(&wait)) {
            Ok(0) | Err(rustix::io::Errno::INTR) => return Ok(false),
            result => result?,
        };
        let mut part = [0; 16384];
        match self.1.read(&mut part)? {
            0 => Err("The sound of this computer cannot be recorded.".into()),
            n => {
                bytes.extend_from_slice(&part[..n]);
                Ok(true)
            }
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn listen(model: &Path, other: Option<PathBuf>, output: Option<&str>, shared: &Shared) -> Res<()> {
    if !model.exists() {
        return Err("The speech model is missing. Run: sokuvert setup captions".into());
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2).min(THREADS));
    let mut ears = Ears::load(model, other.as_deref(), threads)?;
    let mut recorder = Recorder::start(output)?;
    shared.update(|n| n.ready = true);
    let (mut bytes, mut before) = (Vec::new(), Said::default());
    while !shared.stop.load(SeqCst) {
        let silent = !recorder.read(&mut bytes)?;
        if silent {
            bytes.resize((bytes.len() / SAMPLE + STEP) * SAMPLE, 0);
        }
        if bytes.len() < STEP * SAMPLE {
            continue;
        }
        let whole = bytes.len() / SAMPLE * SAMPLE;
        let sound: Vec<f32> = bytes[..whole]
            .chunks_exact(SAMPLE)
            .map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        bytes.drain(..whole);
        if sound.iter().any(|s| s.abs() > FAINT) {
            *shared.sound.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
        }
        let heard = ears.go_on(&sound)?;
        if !heard.ended.is_empty() || heard.open != before {
            before.clone_from(&heard.open);
            shared.update(|n| {
                n.ended.extend(heard.ended);
                n.open = heard.open;
            });
        }
    }
    Ok(())
}
