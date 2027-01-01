//! Writes down a sound file as if it was heard live: `hear FOLDER FILE [THREADS]`. The file holds 16-bit mono sound with
//! 16,000 samples per second, as `ffmpeg -i FILM -ac 1 -ar 16000 -f s16le FILE` writes it.

use sokuvert_speech::{RATE, Recognizer, Res, Speech};
use std::time::{Duration, Instant};

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, file, threads @ ..] = args.as_slice() else {
        return Err("usage: hear FOLDER FILE [THREADS]".into());
    };
    let threads = threads.first().map_or(Ok(4), |t| t.parse())?;
    let mut sound: Vec<f32> = std::fs::read(file)?
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
        .collect();
    // The last sentence ends with silence.
    sound.resize(sound.len() + 2 * RATE, 0.0);
    let start = Instant::now();
    let mut recognizer = Recognizer::load(folder.as_ref(), threads)?;
    println!("[loaded in {} ms]", start.elapsed().as_millis());
    let (mut speech, mut times) = (Speech::default(), Vec::<Duration>::new());
    let half = RATE / 2;
    for (i, part) in sound.chunks(half).enumerate() {
        let start = Instant::now();
        let heard = speech.go_on(part, |s| recognizer.hear(s))?;
        times.push(start.elapsed());
        for sentence in heard.ended {
            println!("{:6.1}  {sentence}", ((i + 1) * half) as f32 / RATE as f32);
        }
    }
    times.sort();
    if let (Some(median), Some(worst)) = (times.get(times.len() / 2), times.last()) {
        let total = times.iter().sum::<Duration>().as_secs_f32() / (sound.len() as f32 / RATE as f32);
        println!(
            "[every 0.5 s: median {median:.0?}, worst {worst:.0?}, {:.0}% of the time]",
            total * 100.0
        );
    }
    Ok(())
}
