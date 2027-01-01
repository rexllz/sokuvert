//! Writes down a sound file as if it was heard live: `hear FOLDER FILE [THREADS [OTHER_FOLDER]]`. The file holds
//! 16-bit mono sound with 16,000 samples per second, as `ffmpeg -i FILM -ac 1 -ar 16000 -f s16le FILE` writes it. The other
//! folder is the one with the model for Japanese and Korean.

use sokuvert_speech::{Ears, OTHER_LANGUAGES, RATE, Res};
use std::time::{Duration, Instant};

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, file, rest @ ..] = args.as_slice() else {
        return Err("usage: hear FOLDER FILE [THREADS [OTHER_FOLDER]]".into());
    };
    let threads = rest.first().map_or(Ok(4), |t| t.parse())?;
    let mut sound: Vec<f32> = std::fs::read(file)?
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
        .collect();
    // The last sentence ends with silence.
    sound.resize(sound.len() + 2 * RATE, 0.0);
    let start = Instant::now();
    let other = rest
        .get(1)
        .map(|f| (f.as_ref(), OTHER_LANGUAGES.map(String::from).to_vec()));
    let mut ears = Ears::load(folder.as_ref(), other, threads)?;
    println!("[loaded in {} ms]", start.elapsed().as_millis());
    let mut times = Vec::<Duration>::new();
    let half = RATE / 2;
    for (i, part) in sound.chunks(half).enumerate() {
        let start = Instant::now();
        let heard = ears.go_on(part)?;
        times.push(start.elapsed());
        for sentence in heard.ended {
            let language = sentence.language.as_deref().unwrap_or("  ");
            let time = ((i + 1) * half) as f32 / RATE as f32;
            println!("{time:6.1} {language} {}", sentence.text);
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
