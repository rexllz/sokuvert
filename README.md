<h1 align="center"><img src="docs/banner.svg" alt="sokuvert. Select text and see the translation. Chinese and English, offline." width="100%"></h1>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-0b76b8" alt="License: MIT"></a>
  <a href="#install"><img src="https://img.shields.io/badge/platform-Linux%20%C2%B7%20Wayland-3d6f86" alt="Platform: Linux with Wayland"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/language-Rust-c2562d" alt="Written in Rust"></a>
  <a href="https://github.com/rexllz/sokuvert/actions/workflows/checks.yml"><img src="https://img.shields.io/github/actions/workflow/status/rexllz/sokuvert/checks.yml?branch=main&amp;label=checks" alt="Automated checks"></a>
</p>

<p align="center">
  <a href="README.zh.md">简体中文</a> ·
  <a href="#install">Install</a> ·
  <a href="#use-it">Use it</a> ·
  <a href="docs/guide.md">Guide</a> ·
  <a href="#how-fast-it-is">Speed</a> ·
  <a href="SECURITY.md">Privacy</a>
</p>

## What is sokuvert?

Read Chinese or English text in the other language without leaving the program you are in.

1. **Select** text anywhere.
2. **Press** your shortcut. The translation appears next to the pointer.
3. **Click** it to copy, or click anywhere else to close it.

It runs on your processor, offline. Nothing you select or type leaves the computer.
Japanese, Korean and [other languages](#other-languages) can be added.

<p align="center"><img src="docs/selection.png" alt="Three selected lines of English release notes, with their Chinese translation in a small dark panel below the pointer" width="640"></p>

## Install

You need:

- A Wayland desktop that offers `zwlr_layer_shell_v1`, `ext_data_control_v1` and
  `wp_viewporter`. Tested on niri 26.04. GNOME has no layer shell, so it does not work there.
- An x86-64 processor with AVX2 or newer. Others work, but slowly.
- 400 MB of free memory while it runs, and 320 MB on disk.
- A recent stable Rust toolchain, `libxkbcommon`, `fontconfig`, `curl` and a font with
  Chinese characters, such as Noto Sans CJK.

```sh
cargo install --locked --git https://github.com/rexllz/sokuvert sokuvert
sokuvert setup
sokuvert print "Where is this shop?"
```

`setup` asks you to accept the [license of the model](#license) and downloads it.
The last command should print `这家店在哪里？`.

To remove everything again:

```sh
sokuvert stop
cargo uninstall sokuvert
rm -r ~/.local/share/sokuvert
```

## Use it

Bind two free keys in your compositor. For niri, inside the existing `binds` block:

```kdl
Alt+T repeat=false { spawn "sokuvert"; }
Alt+Shift+T repeat=false { spawn "sokuvert" "type"; }
```

Write the full path, usually `~/.cargo/bin/sokuvert`, if the compositor does not find it.
`repeat=false` matters, because the same key also closes the panel.

`Alt+T` translates the selection. `Alt+Shift+T` opens a field that translates while you type:

<p align="center"><img src="docs/typing.png" alt="A Chinese sentence in the typing field with its English translation below" width="640"></p>

In both, Enter copies and Esc closes. In a terminal, use `sokuvert print "some text"`.
The [guide](docs/guide.md) lists all keys, commands and settings.

### Other languages

Download the model for other languages once, 1.3 GiB, and name the ones you read:

```sh
sokuvert setup ja ko
```

It asks which language you want to read. From then on, `Alt+T` translates Japanese and Korean into that language, and
Chinese and English stay as fast as before. sokuvert notices by itself what language a text is in. `sokuvert help` lists
the codes.

### Subtitles

Download the speech model once, 130 MiB, and bind a third key to `sokuvert captions`:

```sh
sokuvert setup captions
```

Press the key while a video, a game or a call is playing. A bar at the bottom of the screen shows what is said in the
other language. sokuvert notices by itself whether somebody speaks Chinese or English. Press the key again to end it.

For films in Japanese or Korean, run `sokuvert setup ja ko` as well. It then also downloads a second speech model,
229 MiB, and the subtitles change to it and back by themselves. Other languages do not have subtitles yet.

<p align="center"><img src="docs/captions.png" alt="Two lines of Chinese subtitles in a dark bar" width="640"></p>

## What to expect

The model for Chinese and English is small: it has half a billion parameters. Everyday text, documentation and messages come out
well. It can still be wrong, and it guesses at names and at special terms from
games or trades. Check anything that matters.

Without the model for other languages, the panel names the language and the command to add it, instead of making
something up. Two things are hard to tell apart:

- A few words in French or German look like English. Name these languages in `setup`, and four words are enough.
- Japanese without any kana can look like Chinese.

Subtitles follow clear speech well, also with music behind it. They get names wrong, and can miss words when several
people talk at once or it is loud. The line that is still spoken changes until the sentence is over. When the language
changes, the subtitles usually follow within two to four seconds. Songs and short calls can be missed then.

## How fast it is

Measured on a laptop with a Ryzen 9 9955HX, 12 threads, no graphics card used:

| | Time |
| --- | --- |
| From the shortcut to the first translated words | 15 ms |
| The same, if the background program has to start first | 58 ms |
| A question of 4 words, complete | 30 ms |
| A paragraph of 77 words, complete | 0.6 s |
| A text of 2,300 words, complete | 4.4 s |

With the model for other languages:

| | Time |
| --- | --- |
| A Japanese question, complete | 0.12 s |
| A Japanese paragraph of four sentences, complete | 1.6 s |
| Loading the model, if it was not used for five minutes | 0.12 s |

Your numbers depend mostly on how fast the processor can read its memory.
[How the engine works](docs/engine.md) explains why, and how to measure it yourself.

The model for other languages needs 1.4 GB of memory while it is in use, and is freed five minutes later.

While subtitles are on, they keep about one processor core busy and need about 600 MB of memory. Being ready for
Japanese and Korean adds about 240 MB. While somebody speaks one of them, it is two to three cores and 1.7 GB, most of
it the large translation model.

## Help and contributing

[CONTRIBUTING.md](CONTRIBUTING.md) says what to put into a report and how to check a
change. Security problems go through [SECURITY.md](SECURITY.md).

## License

The code is under the [MIT license](LICENSE).

The models are not part of this repository and have their own licenses. The one for Chinese and English is
[Rikai Chinese-English Translation 0.5B](https://huggingface.co/rikai-translate/Rikai-Chinese-English-Translation-0.5B)
by rikai LLC, under the
[rikAI Community License](https://huggingface.co/rikai-translate/Rikai-Chinese-English-Translation-0.5B-GGUF/blob/c99633c68181657a7dfc3abb3d88001e5114aacd/LICENSE).
It is free for personal use and study, and for people and organizations with a
yearly revenue of up to US$300,000. Others need a commercial license from rikai.
This project is not affiliated with rikai.

Other languages use [Hy-MT3 1.8B](https://huggingface.co/tencent/Hy-MT3-1.8B) by Tencent, under the Apache License 2.0.

Subtitles use [X-ASR](https://github.com/Gilgamesh-J/X-ASR), converted by
[k2-fsa](https://github.com/k2-fsa/sherpa-onnx), under the Apache License 2.0. Those in Japanese and Korean use
[SenseVoice Small](https://github.com/FunAudioLLM/SenseVoice) by FunASR, Alibaba Group, also converted by k2-fsa, under the
[FunASR Model License](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE).
