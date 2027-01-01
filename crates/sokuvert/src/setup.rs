//! Downloads the model. This is the only part that uses the network, and it leaves that to `curl`.

use crate::{Res, config::Config};
use sha2::{Digest, Sha256};
use std::io::{IsTerminal, Read, Write};
use std::{fs, path::Path, process::Command};

const BASE: &str = "https://huggingface.co/rikai-translate/Rikai-Chinese-English-Translation-0.5B-GGUF/resolve/c99633c68181657a7dfc3abb3d88001e5114aacd";
const MODEL: &str = "Rikai-Chinese-English-Translation-0.5B-Q4_K_M.gguf";
const SIZE: u64 = 320_719_104;
const SHA256: &str = "c7a0117975557e63dfd19fbe8a642f510709cc7a2576daa75d91c5d8a9c632c4";

fn download(name: &str, to: &Path) -> Res<()> {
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
        .arg(format!("{BASE}/{name}"))
        .status()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("the download of {name} failed").into())
    }
}

fn is_right(file: &Path) -> Res<bool> {
    let mut file = fs::File::open(file)?;
    if file.metadata()?.len() != SIZE {
        return Ok(false);
    }
    let (mut hash, mut part) = (Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut part)? {
            0 => break,
            n => hash.update(&part[..n]),
        }
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() == SHA256)
}

pub fn run(config: &Config, accepted: bool) -> Res<()> {
    let model = &config.model;
    if model.exists() {
        if is_right(model)? {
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
        download("LICENSE", &license)?;
    }
    let part = model.with_extension("part");
    if !part.exists() || fs::metadata(&part)?.len() < SIZE {
        download(MODEL, &part)?;
    }
    if !is_right(&part)? {
        fs::remove_file(&part)?;
        return Err("the downloaded file is damaged and was removed. Try again.".into());
    }
    fs::rename(&part, model)?;
    println!("Done. Select some text and run: sokuvert");
    Ok(())
}
