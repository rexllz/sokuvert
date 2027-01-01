//! Downloads the models. This is the only part that uses the network, and it leaves that to `curl`.

use crate::{Res, config::Config};
use sha2::{Digest, Sha256};
use sokuvert_speech::FILES;
use std::io::{IsTerminal, Read, Write};
use std::{fs, path::Path, process::Command};

const BASE: &str = "https://huggingface.co/rikai-translate/Rikai-Chinese-English-Translation-0.5B-GGUF/resolve/c99633c68181657a7dfc3abb3d88001e5114aacd";
const MODEL: &str = "Rikai-Chinese-English-Translation-0.5B-Q4_K_M.gguf";
const SIZE: u64 = 320_719_104;
const SHA256: &str = "c7a0117975557e63dfd19fbe8a642f510709cc7a2576daa75d91c5d8a9c632c4";

/// The speech model comes as one archive from the project that converted it.
const SPEECH: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-x-asr-zipformer-transducer-zh-en-punct-int8-2026-06-03.tar.bz2";
const SPEECH_SIZE: u64 = 136_396_739;
const SPEECH_SHA256: &str = "5d02c36d7b44e886b7c8f0d8e051f8713acab96c264bb6ef9e718be39a6a2224";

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

pub fn run_captions(config: &Config) -> Res<()> {
    let model = &config.speech;
    if model.exists() {
        println!("The speech model is already there: {}", model.display());
        return Ok(());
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
    println!("Done. Play something and run: sokuvert captions");
    Ok(())
}

pub fn run(config: &Config, accepted: bool) -> Res<()> {
    let model = &config.model;
    if model.exists() {
        if is_right(model, SIZE, SHA256)? {
            println!("The model is already there: {}", model.display());
            return Ok(());
        }
        return Err(format!(
            "{} is a different or damaged file. Remove it and try again.",
            model.display()
        )
        .into());
    }
    let folder = model.parent().ok_or("the path of the model has no folder")?;
    println!("sokuvert uses a translation model by rikai LLC, which has its own license.");
    println!("It is free for personal use and study, and for people and organizations with a yearly revenue of up to");
    println!("US$300,000. Others need a commercial license. By downloading the model you accept the license:");
    println!("{BASE}/LICENSE\n");
    if !accepted {
        if !std::io::stdin().is_terminal() {
            return Err("to accept the license without being asked, run: sokuvert setup --accept-license".into());
        }
        print!(
            "Accept the license and download 306 MiB to {}? [y/N] ",
            folder.display()
        );
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim(), "y" | "Y" | "yes" | "Yes") {
            return Err("nothing was downloaded".into());
        }
    }
    fs::create_dir_all(folder)?;
    let license = folder.join("LICENSE.rikai");
    if !license.exists() {
        download(&format!("{BASE}/LICENSE"), &license)?;
    }
    let part = model.with_extension("part");
    fetch(&format!("{BASE}/{MODEL}"), &part, SIZE, SHA256)?;
    fs::rename(&part, model)?;
    println!("Done. Select some text and run: sokuvert");
    Ok(())
}
