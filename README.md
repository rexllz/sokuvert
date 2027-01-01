<h1 align="center"><img src="docs/banner.svg" alt="sokuvert. Select text and see the translation. Chinese and English, offline." width="100%"></h1>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-0b76b8" alt="License: MIT"></a>
  <a href="#install"><img src="https://img.shields.io/badge/platform-Linux%20%C2%B7%20Wayland-3d6f86" alt="Platform: Linux with Wayland"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/language-Rust-c2562d" alt="Written in Rust"></a>
</p>

<p align="center">
  <a href="README.zh.md">简体中文</a> ·
  <a href="#install">Install</a> ·
  <a href="#use-it">Use it</a> ·
  <a href="#settings">Settings</a> ·
  <a href="#how-fast-it-is">Speed</a> ·
  <a href="SECURITY.md">Privacy</a>
</p>

## What is sokuvert?

For people who read and write both Chinese and English on Linux. Select text in
any program, press a key, and the translation appears next to the pointer. The
model runs on your processor. Nothing you select or type leaves the computer.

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

| Command | What it does |
| --- | --- |
| `sokuvert` | Translates the selected text. Chinese becomes English, everything else Chinese. |
| `sokuvert type` | Opens a field and translates while you type. Works with input methods. |
| `sokuvert print [TEXT]` | Prints the translation of the text, or of the standard input. |
| `sokuvert stop` | Ends the background program and frees its memory. |

In the panel:

| Action | Result |
| --- | --- |
| Click the translation, or press Enter or Ctrl+C | Copies it and closes the panel |
| Click elsewhere, or press Esc or the same shortcut | Closes the panel |
| Turn the wheel, or press Page Up or Page Down | Scrolls a long translation |
| Shift+Enter in the field | Starts a new line |

<p align="center"><img src="docs/typing.png" alt="A Chinese sentence in the typing field with its English translation below" width="640"></p>

The first use starts a background program that keeps the model in memory. It
ends by itself after 15 minutes without use. If the clipboard still holds a
translation from it, it only frees the model and ends once you copy something else.

## What to expect

The model is small: it has half a billion parameters. Everyday text, documentation and messages come out
well. It can still be wrong, and it guesses at names and at special terms from
games or trades. Check anything that matters.

It knows only Chinese and English. For text in another script the panel says so
instead of making something up. French or German selections are sent to the
model and give poor results.

## Settings

All settings are optional and go into `~/.config/sokuvert/config`. A change
counts from the next time the panel opens.

```ini
# dark, light, or auto to follow the desktop
theme = auto
font-size = 15
# Colors as #rrggbb or #rrggbbaa
background = #282828f5
text = #ebdbb2
muted = #928374
accent = #a9b665
# Minutes until an unused background program ends
keep-minutes = 15
# Processor cores to use. The default is three quarters of them.
threads = 6
# A command for selections in other scripts, such as Japanese or Russian, instead of a note in the panel
other = my-other-translator --from-selection
# Another place for the model file
model = /data/models/rikai-0.5b-q4_k_m.gguf
```

## How fast it is

Measured on a laptop with a Ryzen 9 9955HX, 12 threads, no graphics card used:

| | Time |
| --- | --- |
| From the shortcut to the first translated words | 15 ms |
| The same, if the background program has to start first | 58 ms |
| A question of 4 words, complete | 30 ms |
| A paragraph of 77 words, complete | 0.6 s |
| A text of 2,300 words, complete | 4.4 s |

Your numbers depend mostly on how fast the processor can read its memory.
[How the engine works](docs/engine.md) explains why, and how to measure it yourself.

## Help and contributing

[CONTRIBUTING.md](CONTRIBUTING.md) says what to put into a report and how to check a
change. Security problems go through [SECURITY.md](SECURITY.md).

## License

The code is under the [MIT license](LICENSE).

The model is not part of this repository and has its own license. It is
[Rikai Chinese-English Translation 0.5B](https://huggingface.co/rikai-translate/Rikai-Chinese-English-Translation-0.5B)
by rikai LLC, under the
[rikAI Community License](https://huggingface.co/rikai-translate/Rikai-Chinese-English-Translation-0.5B-GGUF/blob/c99633c68181657a7dfc3abb3d88001e5114aacd/LICENSE).
It is free for personal use and study, and for people and organizations with a
yearly revenue of up to US$300,000. Others need a commercial license from rikai.
This project is not affiliated with rikai.
