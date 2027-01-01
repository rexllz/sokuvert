# Contributing to sokuvert

For a bug report, include the compositor and its version, the processor, the
command and what happened instead. If a translation is wrong, add the text and
what you expected. Use invented or public text, not private messages. If the
panel does not appear, run `sokuvert stop` and then `sokuvert serve` in a
terminal, press the shortcut again and add what it prints. Report security
problems [privately](SECURITY.md).

## Where things are

| Path | What it does |
| --- | --- |
| `crates/sokuvert-engine` | Loads and runs the model. [How it works](docs/engine.md) |
| `crates/sokuvert/src/app.rs`, `app/events.rs` | The background program, the panel, keys, pointer and clipboard |
| `crates/sokuvert/src/text.rs` | Fonts, line breaks and drawing |
| `crates/sokuvert/src/field.rs` | Editing in the typing field |
| `crates/sokuvert/src/worker.rs` | The thread that translates |
| `crates/sokuvert/src/setup.rs` | The download of the models |
| `crates/sokuvert/src/app/icon.rs`, `app/captions.rs` | The icon next to selected text, and the bar with subtitles |
| `crates/sokuvert/src/settings.rs`, `shortcuts.rs` | The command `sokuvert set`, and how each desktop gets the shortcuts |
| `crates/sokuvert/src/bench.rs` | The speed test behind `sokuvert bench` |
| `crates/sokuvert-speech` | Recognizes speech and its language for the subtitles |
| `crates/desktop-test` | Operates the installed program in a real desktop session, for the hosted checks |
| `site` | The introduction page, plain HTML without scripts, and the pictures that the READMEs share with it |
| `package-linux.sh` | Builds the download. Releases are built by the hosted checks, on the oldest system |

## Check a change

These run without a desktop and without the model:

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

After a change to the engine, also run the tests that need the model:

```sh
SOKUVERT_MODEL=~/.local/share/sokuvert/hy-mt3-1.8b-2bit.gguf \
    cargo test --release --locked --workspace -- --include-ignored
```

A faster kernel must give exactly the same bits as the plain one. Measure
before and after with `sokuvert bench` and the [example](docs/engine.md#measure-it), on a quiet computer. After a change of the
dependencies, update `THIRD-PARTY-LICENSES.txt`.

For a change to the panel, try it on a Wayland session and say what you tried:
select and copy, click elsewhere, type with an input method, and a text that is
longer than the screen. On `main`, or when started by hand, the hosted checks also install the download on Ubuntu and try
the panel on GNOME, KDE and sway with `crates/desktop-test`. Rules for single programs or window titles do not
belong here. Keep both READMEs, both guides and both pages in `site` true.
