//! Measures how long translations take on this computer, for a look at its speed and for reports.

use crate::{
    Res,
    config::{Config, Origin},
};
use sokuvert_engine::Translator;
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

const SENTENCE: &str = "The last train leaves at midnight, so please be at the station early.";
/// A page of four paragraphs. No sentence comes twice, because a repeated text is faster.
const PAGE: &str = "\
The workshop opened in a former bakery near the canal. Two sisters repaired clocks there, and the older one could tell \
what was wrong with a clock by listening to it for a minute. They kept no books and wrote no bills. Customers paid what \
they thought was fair, and most of them came back with cake, because the rooms still smelled of bread on warm days and \
made everybody hungry.

Before you install the new battery, switch the device off and wait for ten seconds. Open the cover with the small \
screwdriver from the box, and keep the four screws in a safe place. The red cable belongs on the left side. If the \
light stays dark after the first start, take the battery out again, clean the contacts with a dry cloth and repeat \
all steps. Never charge a battery that is wet or damaged.

Researchers have followed the same colony of seabirds for thirty years. They found that parents who arrive late in \
spring raise fewer young, even if there is plenty of fish. The reason seems to be the nest and not the food: the best \
places on the cliff are protected from the wind, and they are taken within a few days. Birds that lost their place \
once often moved to another island the next year.

Thank you for your message about the garden party. We would love to come, but our daughter plays in a concert on that \
evening, and we promised to drive three of her friends as well. Could we help you with the tables on Friday instead? \
We also still have your large tent from last summer. Just tell us when somebody is at home, and we will bring it over.";

const TIMES: usize = 5;

fn middle(mut all: Vec<Duration>) -> Duration {
    all.sort();
    all[all.len() / 2]
}

fn show(time: Duration) -> String {
    match time.as_secs_f32() {
        s if s < 1.0 => format!("{:.0} ms", s * 1000.0),
        s => format!("{s:.1} s"),
    }
}

/// A line of `/proc`, such as the name of the processor.
fn fact(file: &str, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let line = text.lines().find(|l| l.starts_with(name))?;
    Some(line.split_once(':')?.1.trim().into())
}

pub fn run(config: &Config) -> Res<()> {
    if !config.model.exists() {
        return Err("the model is missing. Run: sokuvert setup".into());
    }
    let start = Instant::now();
    let mut t = Translator::load(&config.model, config.threads)?;
    let loaded = start.elapsed();
    let to = config.target(PAGE, Origin::Selection);
    println!(
        "sokuvert {}, {}, {} threads, English into {}",
        env!("CARGO_PKG_VERSION"),
        fact("/proc/cpuinfo", "model name").unwrap_or_else(|| "unknown processor".into()),
        t.threads(),
        to.name()
    );
    println!("Middle of {TIMES} runs. Loading the model takes {}.\n", show(loaded));
    println!("{:26}{:>12}{:>12}", "", "first words", "complete");
    let paragraph = PAGE.split("\n\n").next().unwrap_or(PAGE);
    for (name, text) in [
        ("A word", "Lighthouse"),
        ("A sentence", SENTENCE),
        ("A paragraph", paragraph),
        ("A page", PAGE),
    ] {
        let (mut first, mut total) = (Vec::new(), Vec::new());
        for _ in 0..TIMES {
            t.forget();
            t.warm_up(&[to])?;
            let report = t.translate(text, to, |_| ControlFlow::Continue(()))?;
            if !report.complete {
                return Err("a translation was not complete".into());
            }
            first.push(report.first_word);
            total.push(report.total);
        }
        let name = match text.split_whitespace().count() {
            1 => name.into(),
            n => format!("{name} of {n} words"),
        };
        println!("{name:26}{:>12}{:>12}", show(middle(first)), show(middle(total)));
    }
    if let Some(memory) = fact("/proc/self/status", "VmRSS").and_then(|m| m.split(' ').next()?.parse::<u32>().ok()) {
        println!("\nMemory in use: {} MB", memory / 1000);
    }
    Ok(())
}
