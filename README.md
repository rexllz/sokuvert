<h1 align="center"><img src="docs/banner.svg" alt="sokuvert. Select text and see the translation. Many languages, offline." width="100%"></h1>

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

Read text in another language without leaving the program you are in.

1. **Select** text anywhere.
2. **Press** your shortcut. The translation appears next to the pointer.
3. **Click** it to copy, or click anywhere else to close it.

It translates [many languages](#languages) with one model of 440 MiB, which runs on your processor, offline. Nothing you
select or type leaves the computer.

<p align="center"><img src="docs/selection.png" alt="Three selected lines of English release notes, with their Chinese translation in a small dark panel below the pointer" width="640"></p>

## Install

You need:

- A Wayland desktop that offers `zwlr_layer_shell_v1`, `ext_data_control_v1` and
  `wp_viewporter`. Tested on niri 26.04. GNOME has no layer shell, so it does not work there.
- An x86-64 processor with AVX2 or newer. Others work, but slowly.
- 500 MB of free memory while it runs, and 470 MB on disk.
- A recent stable Rust toolchain, `libxkbcommon`, `fontconfig`, `curl` and a font for the
  languages you read, such as Noto Sans, or Noto Sans CJK for Chinese, Japanese and Korean.

```sh
cargo install --locked --git https://github.com/rexllz/sokuvert sokuvert
sokuvert setup
sokuvert print "この店はどこですか。"
```

`setup` downloads the model and takes the language of your desktop as yours. `sokuvert language de` changes that, here to
German. The last command should ask where this shop is, in your language. `sokuvert status` shows what is set up and
whether your desktop can show the panel.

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

### Languages

sokuvert notices by itself what language a text is in. Everything becomes your language, and your language becomes English,
or Chinese if yours is English. `sokuvert language` shows the choice, and with a code it changes it:

```sh
sokuvert language de       # everything into German, German into English
sokuvert language en es    # everything into English, English into Spanish
```

For a single text, `sokuvert print --to fr "some text"` translates into another one.

You can read Chinese, Dutch, English, French, German, Italian, Japanese, Korean, Portuguese, Russian, Spanish, Swedish,
Turkish and Vietnamese. Texts can also be in Arabic, Hindi and many other languages.

### Subtitles

Download the speech models once, 359 MiB, and bind a third key to `sokuvert captions`:

```sh
sokuvert setup captions
```

Press the key while a video, a game or a call is playing. A bar at the bottom of the screen shows what is said, in your
language. sokuvert notices by itself whether somebody speaks Chinese, English, Japanese or Korean. Press the key again to
end it. Other languages do not have subtitles yet.

<p align="center"><img src="docs/captions.png" alt="Two lines of Chinese subtitles in a dark bar" width="640"></p>

## What to expect

The model is small for what it does. Everyday text, documentation and messages come out well. It can still be wrong, and it
guesses at names and at special terms from games or trades. Check anything that matters.

Two things are hard to tell apart:

- A few words in French or German look like English. Name the languages you meet often in the
  [settings](docs/guide.md#settings), and four words are enough.
- Japanese without any kana can look like Chinese.

Subtitles follow clear speech well, also with music behind it. They get names wrong, and can miss words when several
people talk at once or it is loud. The line that is still spoken changes until the sentence is over. When the language
changes, the subtitles usually follow within two to four seconds. Songs and short calls can be missed then.

## How fast it is

Measured on a laptop with a Ryzen 9 9955HX, 12 threads, no graphics card used:

| | Time |
| --- | --- |
| From the shortcut to the first translated words | 15 ms |
| The same, if the background program has to start first | 135 ms |
| A question of 4 words, complete | 30 ms |
| A paragraph of 82 words, complete | 0.5 s |
| A Japanese paragraph of four sentences, complete | 0.3 s |
| A text of 2,300 words, complete | 3.8 s |

Your numbers depend mostly on how fast the processor can read its memory.
[How the engine works](docs/engine.md) explains why, and how to measure it yourself.

The background program needs about 340 MB of memory, and up to 680 MB during a long text. It ends after 15 minutes without
use. While subtitles are on, it keeps one to two processor cores busy and needs about 800 MB.

## Help and contributing

[CONTRIBUTING.md](CONTRIBUTING.md) says what to put into a report and how to check a
change. Security problems go through [SECURITY.md](SECURITY.md).

## License

The code is under the [MIT license](LICENSE).

The models are not part of this repository and have their own licenses. The translation model is
[Hy-MT3 1.8B](https://huggingface.co/tencent/Hy-MT3-1.8B) by Tencent, in the
[version with 1.25 bits per weight](https://huggingface.co/AngelSlim/Hy-MT3-1.8B-1.25bit-GGUF) by AngelSlim, under the
Apache License 2.0. This project is not affiliated with Tencent.

Subtitles use [X-ASR](https://github.com/Gilgamesh-J/X-ASR), converted by
[k2-fsa](https://github.com/k2-fsa/sherpa-onnx), under the Apache License 2.0. Those in Japanese and Korean use
[SenseVoice Small](https://github.com/FunAudioLLM/SenseVoice) by FunASR, Alibaba Group, also converted by k2-fsa, under the
[FunASR Model License](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE).
