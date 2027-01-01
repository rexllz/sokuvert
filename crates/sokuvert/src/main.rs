//! Translates selected or typed text in a small panel next to the pointer, and speech in subtitles. Chinese and English
//! have a fast model of their own, other languages are an addition.

mod app;
mod config;
mod field;
mod listen;
mod setup;
mod text;
mod worker;

use app::Order;
use config::Config;
use sokuvert_engine::Translator;
use std::io::{IsTerminal, Read, Write};
use std::os::unix::{net::UnixStream, process::CommandExt};
use std::process::{Command, ExitCode, Stdio};
use std::{
    env,
    ops::ControlFlow,
    path::PathBuf,
    thread::sleep,
    time::{Duration, Instant},
};

pub type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const HELP: &str = "\
Translate between Chinese and English, offline. Other languages can be added.

  sokuvert                 Translate the selected text in a panel next to the pointer
  sokuvert type            Open a field and translate while you type
  sokuvert captions        Show subtitles for what the computer plays. Again to end them
  sokuvert print [TEXT]    Print the translation of TEXT, or of the standard input
  sokuvert setup           Download the translation model (306 MiB)
  sokuvert setup captions  Download the speech model for subtitles (130 MiB)
  sokuvert setup ja ko     Add languages, here Japanese and Korean (1.3 GiB, once for all)
                           Choose from: ar de es fr hi it ja ko nl pt ru sv tr vi
                           With subtitles set up, ja and ko also get a speech model (229 MiB)
                           --into CODE sets the language that they are translated into
  sokuvert stop            End the background program and free its memory
  sokuvert serve           Be the background program. It starts by itself when needed

In the panel: click the text to copy it, click elsewhere or press Esc to close.
";

/// Settings of glibc for the background program. Otherwise it keeps memory aside for every thread, and freed blocks of
/// the speech models, together up to 200 MB. It is not faster with that.
pub const ALLOCATOR: [(&str, &str); 2] = [("MALLOC_ARENA_MAX", "1"), ("MALLOC_MMAP_THRESHOLD_", "1048576")];

fn socket() -> Res<PathBuf> {
    Ok(PathBuf::from(env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?).join("sokuvert.sock"))
}

/// Hands an order to the background program. False if there is none.
fn send(order: Order) -> Res<bool> {
    match UnixStream::connect(socket()?) {
        Ok(mut stream) => {
            stream.write_all(&[order as u8])?;
            Ok(true)
        }
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(false)
        }
        Err(e) => Err(format!("cannot reach the background program: {e}").into()),
    }
}

fn show(order: Order) -> Res<()> {
    if send(order)? {
        return Ok(());
    }
    Config::load()?; // A mistake in the settings is reported here, where it can be seen.
    let mut serve = Command::new(env::current_exe()?);
    serve
        .arg("serve")
        .envs(ALLOCATOR)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let mut serve = serve.spawn()?;
    let (start, mut ended) = (Instant::now(), None);
    while start.elapsed() < Duration::from_secs(3) {
        if send(order)? {
            return Ok(());
        }
        ended = ended.or(serve.try_wait()?);
        // If two orders come at the same moment, one of the two programs ends and the other one answers soon.
        if let Some(status) = ended.filter(|_| start.elapsed() > Duration::from_millis(500)) {
            return Err(format!("the background program ended with {status}. Run `sokuvert serve` to see why.").into());
        }
        sleep(Duration::from_millis(1));
    }
    Err("the background program does not answer".into())
}

fn print(words: &[String]) -> Res<()> {
    let config = Config::load()?;
    let mut text = words.join(" ");
    if words.is_empty() {
        if std::io::stdin().is_terminal() {
            return Err("give the text to translate, or pipe it in".into());
        }
        std::io::stdin().read_to_string(&mut text)?;
    }
    let route = config.route(&text)?;
    let model = if route.large {
        &config.large_model
    } else {
        &config.model
    };
    if !model.exists() {
        return Err("the model is missing. Run: sokuvert setup".into());
    }
    let mut out = std::io::stdout().lock();
    let mut failed = None;
    Translator::load(model, config.threads)?.translate(&text, route.to, |part| {
        match out.write_all(part.as_bytes()).and_then(|()| out.flush()) {
            Ok(()) => ControlFlow::Continue(()),
            Err(e) => {
                failed = Some(e);
                ControlFlow::Break(())
            }
        }
    })?;
    match failed {
        Some(e) => Err(e.into()),
        None => Ok(writeln!(out)?),
    }
}

fn run() -> Res<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => show(Order::Selection),
        ["type"] => show(Order::Type),
        ["captions"] => show(Order::Captions),
        ["print", ..] => print(&args[1..]),
        ["setup"] => setup::run(&Config::load()?, false),
        ["setup", "--accept-license"] => setup::run(&Config::load()?, true),
        ["setup", "captions"] => setup::run_captions(&Config::load()?),
        ["setup", codes @ .., "--into", into] => setup::run_languages(codes, Some(into)),
        ["setup", codes @ ..] => setup::run_languages(codes, None),
        ["stop"] => send(Order::Stop).map(|_| ()),
        ["serve"] => app::serve(Config::load()?, &socket()?),
        ["-h" | "--help" | "help"] => {
            print!("{HELP}");
            Ok(())
        }
        ["-V" | "--version"] => {
            println!("sokuvert {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => Err(format!("unknown command: {}\n\n{HELP}", args.join(" ")).into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sokuvert: {e}");
            ExitCode::FAILURE
        }
    }
}
