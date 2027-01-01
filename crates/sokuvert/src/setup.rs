//! Downloads the models. This is the only part that uses the network, and it leaves that to `curl`.

use crate::{Res, config};
use config::{Config, choice, read_readers, usual};
use sha2::{Digest, Sha256};
use sokuvert_speech::{FILES, OTHER_FILES};
use std::io::Read;
use std::{fs, path::Path, process::Command};

/// Hy-MT3 with 2 bits per weight, from the group at Tencent that made this version. The one with 1.25 bits is a quarter
/// smaller, but gets many idioms and technical terms wrong that this one knows.
const MODEL: &str = "https://huggingface.co/AngelSlim/Hy-MT3-1.8B-2bit-GGUF/resolve/b00d5c27b158c101a77a6757063df303c844895c/Hy-MT3-1.8B-2bit.gguf";
const SIZE: u64 = 600_535_168;
const SHA256: &str = "e31af55485fc56411d18b6616388579bc3dc6f7b88be3c0f68d1ca6fbdf24c88";

/// The speech model comes as one archive from the project that converted it.
const SPEECH: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-x-asr-zipformer-transducer-zh-en-punct-int8-2026-06-03.tar.bz2";
const SPEECH_SIZE: u64 = 136_396_739;
const SPEECH_SHA256: &str = "5d02c36d7b44e886b7c8f0d8e051f8713acab96c264bb6ef9e718be39a6a2224";

/// The speech model for Japanese and Korean, as two files.
const OTHER: &str = "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07";
const OTHER_CHECKS: [(u64, &str); 2] = [
    (
        239_233_841,
        "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51",
    ),
    (
        315_894,
        "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc",
    ),
];

fn download(from: &str, to: &Path) -> Res<()> {
    // `--continue-at -` picks up a download that was interrupted.
    let status = Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--progress-bar",
            "--continue-at",
            "-",
            "--output",
        ])
        .arg(to)
        .arg(from)
        .status()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("the download of {from} failed").into())
    }
}

fn is_right(file: &Path, size: u64, sha256: &str) -> Res<bool> {
    let mut file = fs::File::open(file)?;
    if file.metadata()?.len() != size {
        return Ok(false);
    }
    let (mut hash, mut part) = (Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut part)? {
            0 => break,
            n => hash.update(&part[..n]),
        }
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() == sha256)
}

/// Downloads what is missing of a file, and checks it.
fn fetch(from: &str, to: &Path, size: u64, sha256: &str) -> Res<()> {
    if !to.exists() || fs::metadata(to)?.len() < size {
        download(from, to)?;
    }
    if !is_right(to, size, sha256)? {
        fs::remove_file(to)?;
        return Err("the downloaded file is damaged and was removed. Try again.".into());
    }
    Ok(())
}

/// Downloads the speech model for Japanese and Korean, which also notices the language.
fn run_other_captions(config: &Config) -> Res<()> {
    let folder = &config.other_speech;
    if folder.exists() {
        println!("The second speech model is already there: {}", folder.display());
        return Ok(());
    }
    println!(
        "Downloading the speech model SenseVoice Small by FunASR (Alibaba), 229 MiB, for subtitles in Japanese and"
    );
    println!("Korean. Its license allows any use that names the source and the authors:");
    println!("https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE");
    let part = folder.with_extension("part");
    fs::create_dir_all(&part)?;
    for (name, (size, sha256)) in OTHER_FILES.iter().zip(OTHER_CHECKS) {
        fetch(&format!("{OTHER}/{name}"), &part.join(name), size, sha256)?;
    }
    fs::rename(&part, folder)?;
    Ok(())
}

pub fn run_captions(config: &Config) -> Res<()> {
    let model = &config.speech;
    if model.exists() {
        println!("The first speech model is already there: {}", model.display());
        return run_other_captions(config);
    }
    println!("Downloading the speech model X-ASR, 130 MiB, which has the Apache License 2.0.");
    fs::create_dir_all(model.parent().ok_or("the path of the speech model has no folder")?)?;
    let (archive, unpacked) = (model.with_extension("part"), model.with_extension("new"));
    fetch(SPEECH, &archive, SPEECH_SIZE, SPEECH_SHA256)?;
    if unpacked.exists() {
        fs::remove_dir_all(&unpacked)?;
    }
    fs::create_dir(&unpacked)?;
    let status = Command::new("tar")
        .args(["--extract", "--bzip2", "--strip-components=1", "--wildcards", "--file"])
        .arg(&archive)
        .arg("--directory")
        .arg(&unpacked)
        .args(FILES.map(|f| format!("*/{f}")))
        .status()
        .map_err(|e| format!("cannot run tar: {e}"))?;
    if !status.success() {
        return Err("the speech model could not be unpacked. This needs tar and bzip2.".into());
    }
    fs::rename(&unpacked, model)?;
    fs::remove_file(&archive)?;
    run_other_captions(config)?;
    println!("Done. Play something and run: sokuvert captions");
    if config.shortcuts[2].is_none() {
        println!("Choose keys that start and end them: sokuvert set shortcut-captions Alt+Y");
    }
    Ok(())
}

/// Sets what everything is translated into, and what that language itself is translated into.
pub fn choose(codes: &[&str]) -> Res<()> {
    let [first, second] = read_readers(codes.iter().copied())?;
    let file = choice()?;
    fs::create_dir_all(file.parent().ok_or("the folder for data has no name")?)?;
    let text = format!(
        "# Written by `sokuvert language`.\ninto = {} {}\n",
        first.code(),
        second.code()
    );
    fs::write(&file, text)?;
    if Config::load()?.into != [first, second] {
        return Err("the line `into` in ~/.config/sokuvert/config counts more. Change or remove it.".into());
    }
    Ok(())
}

/// Downloads the translation model.
pub fn run() -> Res<()> {
    if !choice()?.exists() {
        // The language of the desktop is written down, because shortcuts can start programs without knowing it.
        choose(&[usual().code()])?;
    }
    let config = Config::load()?;
    let model = &config.model;
    if !model.exists() {
        println!("Downloading the translation model Hy-MT3 by Tencent, 573 MiB, which has the Apache License 2.0.");
        fs::create_dir_all(model.parent().ok_or("the path of the model has no folder")?)?;
        let part = model.with_extension("part");
        fetch(MODEL, &part, SIZE, SHA256)?;
        fs::rename(&part, model)?;
    } else if !is_right(model, SIZE, SHA256)? {
        return Err(format!(
            "{} is another or a damaged file. Remove it and try again.",
            model.display()
        )
        .into());
    }
    println!("Ready. {}", direction(&config));
    println!("Another language: sokuvert language CODE");
    println!("Try it: select some text and run: sokuvert");
    if config.shortcuts[0].is_none() {
        println!("No keys are taken by default. Choose yours: sokuvert set shortcut Alt+T");
    }
    println!("An icon next to selected text, without any keys: sokuvert set icon on");
    Ok(())
}

pub fn direction(config: &Config) -> String {
    let [first, second] = config.into.map(|l| l.name());
    format!("Everything is translated into {first}, and {first} into {second}.")
}
