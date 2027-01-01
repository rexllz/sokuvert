//! Translates the parts of a text file, separated by lines with `===`, and prints how long each took.
//! Usage: cargo run --release --example measure -- MODEL FILE [THREADS]

use sokuvert_engine::{Language, MANY, Res, Translator};
use std::{ops::ControlFlow, path::Path, time::Instant};

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, file, rest @ ..] = args.as_slice() else {
        return Err("usage: measure MODEL FILE [THREADS]".into());
    };
    let threads = rest.first().map(|n| n.parse()).transpose()?;
    let start = Instant::now();
    let mut t = Translator::load(Path::new(model), threads)?;
    let loaded = start.elapsed();
    t.warm_up(&[Language::Chinese, Language::English])?;
    println!(
        "load {loaded:.0?}, ready after {:.0?}, {} threads",
        start.elapsed(),
        t.threads()
    );
    for text in std::fs::read_to_string(file)?.split("\n===\n") {
        let mut out = String::new();
        let to = Language::target(Language::of(text, &[], MANY), [Language::Chinese, Language::English]);
        let r = t.translate(text, to, |part| {
            out += part;
            ControlFlow::Continue(())
        })?;
        let pace = r.written as f64 / (r.total - r.first_word).as_secs_f64();
        println!(
            "[{:.1?}, first word {:.1?}, read {} ({} known), wrote {} in {} steps, {pace:.0}/s{}]\n{out}\n",
            r.total,
            r.first_word,
            r.read,
            r.known,
            r.written,
            r.steps,
            if r.complete { "" } else { ", NOT COMPLETE" }
        );
    }
    Ok(())
}
