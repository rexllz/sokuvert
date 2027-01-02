<h1 align="center"><img src="docs/banner.svg" alt="sokuvert. Select text and see the translation. Many languages, offline." width="100%"></h1>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-0b76b8" alt="License: MIT"></a>
  <a href="#install"><img src="https://img.shields.io/badge/platform-Linux%20%C2%B7%20Wayland-3d6f86" alt="Platform: Linux with Wayland"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/language-Rust-c2562d" alt="Written in Rust"></a>
  <a href="https://github.com/rexllz/sokuvert/actions/workflows/checks.yml"><img src="https://img.shields.io/github/actions/workflow/status/rexllz/sokuvert/checks.yml?branch=main&amp;label=checks" alt="Automated checks"></a>
</p>

<p align="center">
  <a href="README.zh.md">简体中文</a> ·
  <a href="https://rexllz.github.io/sokuvert/">Project page</a> ·
  <a href="#install">Install</a> ·
  <a href="#use-it">Use it</a> ·
  <a href="docs/guide.md">Guide</a> ·
  <a href="#how-fast-it-is">Speed</a> ·
  <a href="SECURITY.md">Privacy</a>
</p>

## What is sokuvert?

An offline translator for Linux. Read text in another language without leaving the program you are in.

1. **Select** text anywhere.
2. **Press** your shortcut, or click the icon next to the text. The translation appears next to the pointer.
3. **Click** it to copy, or click anywhere else to close it.

| | |
| --- | --- |
| **Fast** | A sentence takes 0.11 seconds and a page 0.93, [without a graphics card](#how-fast-it-is). |
| **Offline** | Nothing you select, type or hear leaves the computer. There is no account, and [no network code](SECURITY.md) in the program. |
| **Accurate** | Tencent's Hy-MT3, trained for translating, with 1.8 billion parameters. [What to expect](#what-to-expect) |
| **Many languages** | Reads more than 60 [languages](#languages), noticed by itself, and translates into 14 of them, with one model of 573 MiB. |
| **Ready to use** | One command gets the model and takes the language of your desktop as yours. |
| **Your keys** | You choose the [shortcuts](#use-it), and it says if one is taken. Or click an icon next to the text. |
| **Subtitles** | Shows what the computer plays in your language, [while people speak](#subtitles). |
| **Small** | The program is a download of 3.2 MB. Waiting for you takes about 7 MB of memory. |

<p align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="site/speed-still.png">
    <img src="site/speed.png" alt="A paragraph of 73 English words is selected and the shortcut pressed. Its Chinese translation is complete after 0.69 seconds, and that of a short sentence after 0.11 seconds." width="720">
  </picture><br>
  <sub>Real speed: the pictures the program drew, each at its measured time. Ryzen 9 9955HX, no graphics card used.</sub>
</p>

## Install

You need:

- A Wayland desktop, see [which ones are tested](#desktops).
- An x86-64 processor with AVX2 or newer. Others work, but slowly.
- 800 MB of free memory while it translates, or 1.3 GB with subtitles, and 610 MB on disk, or 1 GB with subtitles.
- `libxkbcommon`, `fontconfig`, `curl` and a font for the languages you read, such as Noto Sans, or Noto Sans CJK for
  Chinese, Japanese and Korean.

Download `sokuvert-VERSION-linux-x86_64.tar.gz` from the [latest release](https://github.com/rexllz/sokuvert/releases/latest).
It runs on systems with glibc 2.35 or newer, such as Ubuntu 22.04. Then:

```sh
tar -xzf sokuvert-*-linux-x86_64.tar.gz
install -Dm755 sokuvert-*-linux-x86_64/sokuvert ~/.local/bin/sokuvert
sokuvert setup
sokuvert print "この店はどこですか。"
```

`setup` downloads the model and takes the language of your desktop as yours. `sokuvert language de` changes that, here to
German. The last command should ask where this shop is, in your language. `sokuvert status` shows what is set up and
whether your desktop can show the panel.

If your shell does not find `sokuvert`, add `~/.local/bin` to your `PATH`. To build it yourself instead, you need a recent
stable Rust toolchain: `cargo install --locked --git https://github.com/rexllz/sokuvert sokuvert`.

On Arch Linux you can let pacman manage sokuvert. Build a package, then go on with `sokuvert setup`:

```sh
sudo pacman -S --needed git base-devel
git clone --depth 1 https://github.com/rexllz/sokuvert.git
cd sokuvert/packaging/arch
makepkg -si
```

[The recipe](packaging/arch/PKGBUILD) compiles the released version as your user, runs its tests and then asks for your password to install it.
Remove an earlier copy in `~/.local/bin` first.

To remove everything again:

```sh
sokuvert set icon off
sokuvert set shortcut default   # the same for shortcut-type and shortcut-captions, if you set them
sokuvert stop
rm ~/.local/bin/sokuvert        # or: cargo uninstall sokuvert, or: sudo pacman -R sokuvert
rm -r ~/.local/share/sokuvert   # the models and your language
```

If you added a line for the shortcuts to the settings of niri or sway, remove that too.

## Use it

There are two ways to ask for a translation. You can use both.

**With the mouse.** Turn on the icon, which needs no shortcut. It does not work on GNOME:

```sh
sokuvert set icon on
```

Whenever you select text in another language, a small icon appears next to the pointer. Click it to translate, or ignore
it, and it goes away after four seconds. It does not appear for text in your own language, addresses or numbers.

<p align="center"><img src="site/icon.png" alt="Two lines of English text are selected. A small icon with a Chinese character and the letter A is next to the pointer." width="640"></p>

From then on, sokuvert starts when you log in and waits with about 7 MB of memory. The model is only loaded when you point
at the icon. `sokuvert set icon off` ends both.

**With keys.** sokuvert takes no keys by itself. Choose free ones:

```sh
sokuvert set shortcut Alt+T
sokuvert set shortcut-type Alt+Shift+T
```

- On GNOME they work at once. On niri and sway, the command prints one line to add to the settings of the desktop, only the
  first time.
- KDE and others do not let sokuvert do this. The command then prints what to add in the keyboard settings of the desktop.
- If your desktop already uses the keys, it says where, and nothing changes.
- Other programs do not get the keys any more. Alt+D, for example, goes to the address bar in many browsers.

`Alt+T` translates the selection. `Alt+Shift+T` opens a field that translates while you type:

<p align="center"><img src="site/typing.png" alt="A Chinese sentence in the typing field with its English translation below" width="640"></p>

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

It translates into Chinese, Dutch, English, French, German, Italian, Japanese, Korean, Portuguese, Russian, Spanish,
Swedish, Turkish and Vietnamese, directly between any two of them.

The original can be in more than 60 languages. This is measured: four sentences each in 98 languages from the public
[FLORES-200](https://github.com/facebookresearch/flores) test were translated into English and compared with human
translations, and 67 came close enough (chrF of 45 or more, where unrelated sentences get 18). Finnish, Basque, Somali and
others are often wrong.

### Subtitles

Download the speech models once, 359 MiB, and choose a third shortcut:

```sh
sokuvert setup captions
sokuvert set shortcut-captions Alt+Y
```

Press the key while a video, a game or a call is playing. A bar at the bottom of the screen shows what is said, in your
language. sokuvert notices by itself whether somebody speaks Chinese, English, Japanese or Korean. Press the key again to
end it, or let it end by itself after 15 minutes without any sound. Other languages do not have subtitles yet.

<p align="center"><img src="site/captions.png" alt="Two lines of Chinese subtitles in a dark bar" width="640"></p>

### Small things that help

- Click before the translation is complete, and it is copied as soon as it is.
- Sentences that a terminal or a mail broke into lines are joined first. Lists and paragraphs stay.
- Long translations scroll with the wheel.
- `cat notes.txt | sokuvert print` translates a file.
- Clicks go through the subtitles. They hide while nobody speaks.
- The colors follow your dark or light theme. `sokuvert set` lists this and everything else you can change, such as the size
  of the text.
- `sokuvert status` tells what is missing and which command comes next.

### Desktops

| Desktop | Translation | Icon | Subtitles |
| --- | --- | --- | --- |
| niri 26.04 | yes | yes | yes |
| KDE Plasma and sway, as in Ubuntu 24.04 and 26.04 | yes | yes | should work, not tested |
| GNOME, as in Ubuntu 24.04 and 26.04 | yes | no | no |

niri is in daily use. The others are tested automatically without a screen, with the download from this page. X11 sessions
do not work. `sokuvert status` tells what your desktop can do.

GNOME does not let programs float above others or read the selection in the background. There, the panel is a window that
takes the keyboard for a moment, and it has neither the icon nor subtitles. In sway 1.11, which Ubuntu 26.04 has, the panel
appears in the upper middle of the screen unless the mouse is moving, and the icon once it moves.

## What to expect

The model is small for what it does. Everyday text, documentation and messages come out well. It can still be wrong. It
guesses at names and at special terms from games or trades, and sometimes translates idioms word by word. Check anything that matters.

Some things are hard to tell apart:

- Up to three words in Latin letters. If your language is German, for example, a few German words can be taken for English,
  and come back unchanged. If it is English, that can happen to single English words.
- Polish, Indonesian and other languages that it knows less well, if your language is English. Some sentences are taken for
  English and come out in Chinese. `sokuvert print --to en "the text"` always gives you English.
- Japanese without any kana can look like Chinese.

Subtitles follow clear speech well, also with music behind it. They get names wrong, and can miss words when several
people talk at once or it is loud. The line that is still spoken changes until the sentence is over. When the language
changes, the subtitles usually follow within two to four seconds. Songs and short calls can be missed then.
Every sentence is translated by itself, so words that only make sense in a game or a trade can come out wrong. The bar covers
subtitles that a video shows at the same place.

## How fast it is

Measured on a laptop with a Ryzen 9 9955HX, 12 threads, no graphics card used. The other columns are the same computer
without AVX-512. Intel laptops since 2021 usually have AVX-VNNI, and most older computers AVX2.

| Complete translation | AVX-512 | AVX-VNNI | AVX2 |
| --- | --- | --- | --- |
| A word | 16 ms | 17 ms | 17 ms |
| A sentence of 13 words | 0.11 s | 0.12 s | 0.12 s |
| A paragraph of 71 words | 0.67 s | 0.73 s | 0.76 s |
| A page of 290 words | 0.93 s | 1.1 s | 1.2 s |
| 2,300 words | 4.0 s | 6.1 s | 6.7 s |

The first words appear long before that: 17 ms after the shortcut for a short text, 70 ms for a page. If the background
program has to start first, it takes 125 ms. Subtitles are renewed every half second. Recognizing the speech
takes about 0.05 s of that, and translating a sentence about 0.1 s.

Two things make this possible:

- **A small model.** Hy-MT3 by Tencent was trained for translating and has 1.8 billion parameters. AngelSlim reduced each
  of its weights to one of four values, so it takes 573 MiB, about a sixth of its size at the usual 16 bits.
- **A Rust engine written for this one model.** It has its own code for each kind of processor above, reads the weights in
  the order in which they lie in memory, and lets several words share one trip through them.

`sokuvert bench` measures your computer. What counts most is how fast the processor can read its memory.
[How the engine works](docs/engine.md) explains why.

The background program needs about 470 MB of memory, and up to 800 MB during a long text. It ends after 15 minutes without
use, or only frees the model if the icon is on. While subtitles are on, it keeps about two processor cores busy while somebody
speaks, and needs about 1 GB of memory, 1.3 GB at most.

## Help and contributing

[CONTRIBUTING.md](CONTRIBUTING.md) says what to put into a report and how to check a
change. Security problems go through [SECURITY.md](SECURITY.md).

## License

Copyright (c) 2026 rexllz. The code is under the [MIT license](LICENSE).

The models are not part of this repository and have their own licenses. The translation model is
[Hy-MT3 1.8B](https://huggingface.co/tencent/Hy-MT3-1.8B) by Tencent, in the
[version with 2 bits per weight](https://huggingface.co/AngelSlim/Hy-MT3-1.8B-2bit-GGUF) by AngelSlim, under the
Apache License 2.0. This project is not affiliated with Tencent.

Subtitles use [X-ASR](https://github.com/Gilgamesh-J/X-ASR), converted by
[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) from k2-fsa, under the Apache License 2.0. Those in Japanese and Korean use
[SenseVoice Small](https://github.com/FunAudioLLM/SenseVoice) by FunASR, Alibaba Group, also converted by k2-fsa, under the
[FunASR Model License](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE).

If you build on this project, please give credit: `Based on [sokuvert](https://github.com/rexllz/sokuvert) by rexllz`
