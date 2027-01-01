# How the engine works

`crates/sokuvert-engine` runs one model, Hy-MT3 1.8B, from a GGUF file. Knowing the model in advance keeps the engine small
and lets every step fit it. The usual file has 1.25 bits per weight. Files of the same model with 4, 6 or 8 bits (`Q4_K`,
`Q6_K`, `Q8_0`) work as well, but are larger and slower.

## Weights of 1.25 bits

Every weight is -1, 0 or 1 times a scale that 256 weights share. Of each four weights exactly one is zero, so four
weights have only 32 forms, which is 5 bits. The format comes from AngelSlim and is called `STQ1_0` in llama.cpp.

- **Look up, then multiply.** AVX-512 looks up the four weights of sixteen rows with one instruction, and multiplies and
  adds them with the next one. AVX2 does the same for eight rows, in a few more steps. Up to eight words share the looking
  up, which makes reading and long texts much faster than single words.
- **A rough look at the word table first.** To choose the next word, its meaning is compared with all 120,818 words. That
  table has 6 bits per weight and is almost half of the file. So the engine makes a copy in the same 1.25-bit format when
  it starts, finds the best 256 words with it, and compares only these exactly. In 240 texts of four languages,
  comparing 8,192 words exactly gave the same translations.

## Where the time goes

To write one word, the model multiplies with all of its weights, about 300 MB. Memory is slow compared with the processor,
so the engine saves trips to it wherever it can:

- **Weights in reading order.** At the start, the weights are woven into groups of 32 rows that are read from front to
  back. All cores weave, so the model is ready 120 ms after the start.
- **Known text is not read again.** While you type, only the changed end of the
  text goes through the model. The fixed part of every request is read once.
- **Guessing from the last translation.** After a small change most of the
  translation stays the same. The engine guesses up to three words from the last
  one and checks them together, in one trip. A wrong guess is thrown away, so the
  result is always the same as without guessing.
- **Long texts in pieces.** A long text is cut at paragraphs or sentences. Up to
  eight pieces are translated side by side and share each trip. A small model
  also translates pieces of about 100 words as well as longer ones. With pieces
  half that size the quality starts to fall.

The arithmetic has versions for AVX-512 VNNI, AVX2 and any other processor. All
give the same bits, which the tests check.

## Measure it

`sokuvert bench` measures texts of four sizes. For texts of your own:

```sh
cargo run --release --example measure -- ~/.local/share/sokuvert/hy-mt3-1.8b-1.25bit.gguf FILE
```

`FILE` holds the texts to translate, separated by lines with `===`. For each
text the program prints the total time, the time to the first word and the
words written per second. A "word" here is a unit of the model, often a part of
a longer word or one or two Chinese characters. A number behind the file sets
the threads.

| Text, Ryzen 9 9955HX, 12 threads | First word | Complete |
| --- | --- | --- |
| A sentence of 13 words | 11 ms | 86 ms |
| A paragraph of 71 words | 44 ms | 436 ms |
| A page of 290 words | 66 ms | 780 ms |
| A text of 2,300 words | 63 ms | 3.5 s |

The same computer reads at most about 58 GB/s from its memory, which is enough for 180 passes over the model per second.
A single text already gets 165 to 175 words per second, one per pass. Only sharing a pass makes it faster, which is why
texts are cut into pieces as small as the quality allows.

More threads than about three quarters of the cores gain little.
