//! Selects a text, asks for its translation as a user does, clicks on it and checks the clipboard.
//!
//! It runs inside the session to test, which needs `wl-clipboard` and a screen of 1280 × 800. `ASK` is the command that
//! asks for the translation. With `SHORTCUT=1`, Alt+T and Alt+Shift+T do it instead. `PICTURE` is a command that takes
//! the name of a file and saves the screen there. With `ICON=1`, it also uses the icon next to selected text. `LONELY=1` is for desktops that do not tell where a resting pointer is.

mod hands;

use hands::{ALT, Hands, SHIFT};
use std::error::Error;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};
use std::{env, io::Write};

const SCREEN: (u32, u32) = (1280, 800);
const PLACE: (u32, u32) = (400, 200);
/// On the panel that appears at `PLACE`, and on one that appears where no pointer is known.
const ON_PANEL: (u32, u32) = (420, 245);
const ON_LONELY_PANEL: (u32, u32) = (640, 320);
/// On the icon for a pointer at `PLACE`.
const ON_ICON: (u32, u32) = (428, 172);
const ELSEWHERE: (u32, u32) = (1100, 700);
const ENTER: u32 = 28;
const T: u32 = 20;
/// Two processor cores of a hosted machine need seconds for the first translation.
const PATIENCE: Duration = Duration::from_secs(40);

type Res<T> = Result<T, Box<dyn Error>>;

fn copy(text: &str, extra: &[&str]) -> Res<()> {
    let mut command = Command::new("wl-copy");
    command.args(extra).stdin(Stdio::piped()).stdout(Stdio::null());
    let mut child = command.stderr(Stdio::null()).spawn()?;
    child.stdin.take().ok_or("no input")?.write_all(text.as_bytes())?;
    child.wait()?;
    Ok(())
}

fn clipboard() -> Res<String> {
    let out = Command::new("timeout").args(["3", "wl-paste", "-n"]).output()?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn ask(hands: &mut Hands, typing: bool) -> Res<()> {
    if env::var_os("SHORTCUT").is_some() {
        return hands.press(if typing { &[ALT, SHIFT, T] } else { &[ALT, T] });
    }
    let program = env::var("ASK").unwrap_or_else(|_| "sokuvert".into());
    let status = Command::new(program).args(typing.then_some("type")).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("sokuvert: {status}").into())
    }
}

fn picture(name: &str) {
    if let Ok(command) = env::var("PICTURE") {
        let _ = Command::new("sh")
            .args(["-c", &format!("{command} {name}.png")])
            .status();
    }
}

/// Repeats the last step until the clipboard has what it should, because nothing tells when a translation is complete.
fn until(what: &str, right: impl Fn(&str) -> bool, mut again: impl FnMut() -> Res<()>) -> Res<()> {
    let start = Instant::now();
    loop {
        again()?;
        sleep(Duration::from_millis(1500));
        let text = clipboard()?;
        if right(&text) {
            println!("{what}: {text}");
            return Ok(());
        }
        if start.elapsed() > PATIENCE {
            picture("failed");
            return Err(format!("{what}: the clipboard has {text:?}").into());
        }
    }
}

fn main() -> Res<()> {
    let hands = &mut Hands::new(SCREEN)?;
    let on_panel = if env::var_os("LONELY").is_some() {
        ON_LONELY_PANEL
    } else {
        ON_PANEL
    };
    let chinese = |t: &str| t.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
    copy("before", &[])?;
    copy("Where is the nearest train station?", &["--primary"])?;
    println!("clipboard at the start: {}", clipboard()?);

    hands.point(PLACE)?;
    ask(hands, false)?;
    sleep(Duration::from_secs(4));
    hands.point((PLACE.0 + 2, PLACE.1))?;
    picture("selection");
    hands.point(on_panel)?;
    until("a click copies", |t| t.contains("火车站"), || hands.click())?;

    copy("before", &[])?;
    sleep(Duration::from_secs(1));
    hands.point(PLACE)?;
    ask(hands, false)?;
    sleep(Duration::from_secs(3));
    hands.point(ELSEWHERE)?;
    hands.click()?;
    sleep(Duration::from_secs(1));
    picture("closed");
    hands.point(on_panel)?;
    hands.click()?;
    sleep(Duration::from_secs(1));
    let text = clipboard()?;
    if text != "before" {
        return Err(format!("a click elsewhere did not close the panel: {text:?}").into());
    }
    println!("a click elsewhere closes");

    ask(hands, true)?;
    sleep(Duration::from_secs(2));
    // "hello"
    for key in [35, 18, 38, 38, 24] {
        hands.press(&[key])?;
    }
    sleep(Duration::from_secs(3));
    picture("typing");
    until("Enter copies", chinese, || hands.press(&[ENTER]))?;

    if env::var_os("ICON").is_some() {
        icon(hands, on_panel)?;
    }
    Ok(())
}

fn icon(hands: &mut Hands, on_panel: (u32, u32)) -> Res<()> {
    let status = Command::new("sokuvert").args(["set", "icon", "on"]).status()?;
    if !status.success() {
        return Err(format!("the icon cannot be turned on: {status}").into());
    }
    sleep(Duration::from_secs(1));
    copy("before", &[])?;
    copy("Where is the nearest train station?", &["--primary"])?;
    // A moving pointer is also found by desktops that do not tell where a resting one is.
    for n in 0..30 {
        hands.point((PLACE.0 + n % 2, PLACE.1))?;
    }
    picture("icon");
    hands.point(ON_ICON)?;
    hands.click()?;
    sleep(Duration::from_secs(4));
    hands.point((ON_ICON.0 + 2, ON_ICON.1))?;
    picture("icon-clicked");
    let moved = (ON_ICON.0 - PLACE.0, PLACE.1 - ON_ICON.1);
    let on_panel = match on_panel {
        ON_LONELY_PANEL => ON_LONELY_PANEL,
        (x, y) => (x + moved.0, y - moved.1),
    };
    hands.point(on_panel)?;
    until("the icon translates", |t| t.contains("火车站"), || hands.click())
}
