//! Translates selected or typed text in a small panel next to the pointer, and speech in subtitles.

mod app;
mod autostart;
mod bench;
mod config;
mod field;
mod listen;
mod settings;
mod setup;
mod shortcuts;
mod text;
mod worker;

use app::Order;
use config::{Config, Origin};
use sokuvert_engine::{Language, Translator};
use std::io::{IsTerminal, Read, Write};
use std::os::unix::{net::UnixStream, process::CommandExt};
use std::process::{Child, Command, ExitCode, Stdio};
use std::{
    env,
    ops::ControlFlow,
    path::PathBuf,
    thread::sleep,
    time::{Duration, Instant},
};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Res<T> = Result<T, Error>;

const HELP: &str = "\
Translate between many languages, offline.

  sokuvert                    Translate the selected text in a panel next to the pointer
  sokuvert type               Open a field and translate while you type
  sokuvert captions           Show subtitles for what the computer plays. Again to end them
  sokuvert print [TEXT]       Print the translation of TEXT, or of the standard input
           print --to fr ...  The same, into French this time

  sokuvert setup              Download the translation model (573 MiB)
  sokuvert setup captions     Download the speech models for subtitles (359 MiB)
  sokuvert language           Show your language, and all there are
  sokuvert language de        Translate everything into German, and German into English
  sokuvert language de fr     Translate everything into German, and German into French

  sokuvert set shortcut Alt+T Translate the selected text with these keys. Also: shortcut-type, shortcut-captions
  sokuvert set icon on        Show an icon next to selected text. A click on it translates, without any shortcut
  sokuvert set                Show all settings
  sokuvert set NAME VALUE     Change one, for example: sokuvert set captions-end-minutes 30

  sokuvert status             Show what is set up and whether this desktop works
  sokuvert bench              Measure how fast this computer translates
  sokuvert stop               End the background program and free its memory
  sokuvert serve              Be the background program. It starts by itself when needed

The language of a text or a voice is recognized, so it is never asked for.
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
            // Some desktops give a shortcut the right to open a window on top.
            let token = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
                .iter()
                .find_map(|name| env::var(name).ok());
            stream.write_all(token.unwrap_or_default().as_bytes())?;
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

/// Starts the background program.
fn start(how: &[&str]) -> Res<Child> {
    let mut serve = Command::new(env::current_exe()?);
    serve
        .arg("serve")
        .args(how)
        .envs(ALLOCATOR)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    Ok(serve.spawn()?)
}

fn show(order: Order) -> Res<()> {
    if send(order)? {
        return Ok(());
    }
    Config::load()?; // A mistake in the settings is reported here, where it can be seen.
    let mut serve = start(&[])?;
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

/// Changes a setting. A program that runs already takes it over at once.
fn set(name: &str, words: &[&str]) -> Res<()> {
    if name == "icon" && words == ["on"] {
        let desktop = app::desktop()?;
        if !desktop.floats || !desktop.sees {
            return Err("this desktop does not let programs show an icon next to selected text".into());
        }
    }
    if shortcuts::is_one(name) {
        if words != ["default"] {
            shortcuts::check(&Config::load()?, name, &words.join(" "))?;
        }
        settings::set(name, words)?;
        if words != ["default"] {
            println!("Other programs do not get these keys any more.");
        }
        return shortcuts::apply(&Config::load()?);
    }
    settings::set(name, words)?;
    let runs = send(Order::Settings)?;
    if name == "icon" {
        // The icon needs the background program all the time, so from now on it starts with the desktop.
        let icon = Config::load()?.icon;
        autostart::set(icon)?;
        if icon && !runs {
            start(&["--idle"])?;
        }
    }
    Ok(())
}

fn print(words: &[&str], to: Option<&str>) -> Res<()> {
    let config = Config::load()?;
    let mut text = words.join(" ");
    if words.is_empty() {
        if std::io::stdin().is_terminal() {
            return Err("give the text to translate, or pipe it in".into());
        }
        std::io::stdin().read_to_string(&mut text)?;
    }
    let to = match to {
        Some(code) => config::read_readers([code])?[0],
        None => config.target(&text, Origin::Selection),
    };
    let model = &config.model;
    if !model.exists() {
        return Err("the model is missing. Run: sokuvert setup".into());
    }
    let mut out = std::io::stdout().lock();
    let mut failed = None;
    Translator::load(model, config.threads)?.translate(&text, to, |part| {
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

fn status() -> Res<()> {
    let config = Config::load()?;
    let file = |ready: bool, command: &str| match ready {
        true => "ready".to_string(),
        false => format!("not set up. Run: {command}"),
    };
    let recorder = Command::new("pw-record").arg("--version").output().is_ok();
    let desktop = match app::desktop() {
        Ok(d) if !d.lacks.is_empty() => format!("does not work, because it lacks {}", d.lacks.join(", ")),
        Ok(d) if !d.floats => "can show the panel, but no subtitles".into(),
        Ok(_) => "can show the panel and subtitles".into(),
        Err(e) => e.to_string(),
    };
    println!("sokuvert {}", env!("CARGO_PKG_VERSION"));
    println!("Language     {}", setup::direction(&config));
    println!("Translation  {}", file(config.model.exists(), "sokuvert setup"));
    println!(
        "Subtitles    {}{}",
        file(
            config.speech.exists() && config.other_speech.exists(),
            "sokuvert setup captions"
        ),
        if recorder {
            ""
        } else {
            ". They need pw-record from PipeWire"
        }
    );
    println!("Desktop      {desktop}");
    println!("Shortcuts    {}", shortcuts::state(&config)?);
    println!(
        "Icon         {}",
        match config.icon {
            true => "on. It appears next to selected text",
            false => "off. Turn it on with: sokuvert set icon on",
        }
    );
    println!(
        "Background   {}",
        match UnixStream::connect(socket()?) {
            Ok(_) => "running",
            Err(_) => "not running. It starts by itself when needed",
        }
    );
    Ok(())
}

fn run() -> Res<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => show(Order::Selection),
        ["type"] => show(Order::Type),
        ["captions"] => show(Order::Captions),
        ["print", "--to", code, words @ ..] => print(words, Some(code)),
        ["print", words @ ..] => print(words, None),
        ["setup"] => setup::run(),
        ["setup", "captions"] => setup::run_captions(&Config::load()?),
        ["language"] => {
            println!("{}", setup::direction(&Config::load()?));
            println!("Change it with: sokuvert language CODE\n");
            for l in Language::ALL.into_iter().filter(|l| l.can_be_shown()) {
                println!("  {}  {}", l.code(), l.name());
            }
            Ok(())
        }
        ["language", codes @ ..] => {
            setup::choose(codes)?;
            println!("{}", setup::direction(&Config::load()?));
            Ok(())
        }
        ["set"] => settings::show(),
        ["set", name, words @ ..] if !words.is_empty() => set(name, words),
        ["set", name] => Err(format!("give a value: sokuvert set {name} VALUE").into()),
        ["status"] => status(),
        ["bench"] => bench::run(&Config::load()?),
        ["stop"] => send(Order::Stop).map(|_| ()),
        ["serve"] => app::serve(Config::load()?, &socket()?, false),
        ["serve", "--idle"] => app::serve(Config::load()?, &socket()?, true),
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
