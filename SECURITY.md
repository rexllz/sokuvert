# Security and privacy

Report a security problem through
[GitHub's private report form](https://github.com/rexllz/sokuvert/security/advisories/new).
Include the version and a way to reproduce it with invented text.

## What it reads

- The selected text, only when you start `sokuvert`. The compositor also tells
  the background program that a selection changed, and in which formats it is
  offered. The text itself is not requested then.
- The clipboard, only when you press Ctrl+V in the typing field.
- Key presses, only while the panel is open. It then holds the keyboard.
- The pointer position, only while the panel is open. An invisible surface covers
  the screen during that time to catch the click that closes the panel.

## Where it goes

Texts and translations stay in memory. They are not written to disk or to a log,
and the last ones are kept until the background program ends, so that similar
text is faster. `sokuvert stop` removes them. A translation you copy is offered
to every program that can read the clipboard, and clipboard managers may store it.

The program has no network code. Only `sokuvert setup` goes online: it starts
`curl` to download the model from Hugging Face at a fixed revision, and compares
its SHA-256 checksum with the one in the source code. Nothing is sent
except the usual request.

## Other programs

The background program listens on `$XDG_RUNTIME_DIR/sokuvert.sock`, which only
your user can reach. It accepts three orders: translate the selection, open the
field, and stop. No text goes through it.

It starts `fc-match` to find fonts and `busctl` to ask the desktop for its dark
or light preference. It also starts the command in your `other` setting, if there is
one. The model file is data. A damaged file is rejected, but use
only model files that you trust.
