# How the engine works

`crates/sokuvert-engine` runs two kinds of models that are almost the same inside: Qwen3 and Hunyuan, in a GGUF file with
weights of 4, 6 or 8 bits (`Q4_K`, `Q6_K`, `Q8_0`) and a 6-bit word table. Knowing the model in
advance keeps the engine small and lets every step fit it.

## Where the time goes

To write one word, the model for Chinese and English multiplies with all of its 330 MB of weights. A
laptop reads that much from memory in about 5 ms, and the processor does the
arithmetic faster than that. So one translation at a time is limited by memory,
not by the processor, and the engine saves trips to the memory wherever it can:

- **Weights in reading order.** At the start, the weights are woven into groups
  of 16 rows that are read from front to back. All cores weave, so the model is
  ready 64 ms after the start.
- **Known text is not read again.** While you type, only the changed end of the
  text goes through the model. The fixed part of every request is read once.
- **Guessing from the last translation.** After a small change most of the
  translation stays the same. The engine guesses up to three words from the last
  one and checks them together, in one trip. A wrong guess is thrown away, so the
  result is always the same as without guessing.
- **Long texts in pieces.** A long text is cut at paragraphs or sentences. Up to
  eight pieces are translated side by side and share each trip. The small model
  also translates pieces of this size better than a long text as a whole.

The arithmetic has versions for AVX-512 VNNI, AVX2 and any other processor. All
give the same bits, which the tests check.

## Measure it

```sh
cargo run --release --example measure -- ~/.local/share/sokuvert/rikai-0.5b-q4_k_m.gguf FILE
```

`FILE` holds the texts to translate, separated by lines with `===`. For each
text the program prints the total time, the time to the first word and the
words written per second. A "word" here is a unit of the model, often a part of
a longer word or one or two Chinese characters. A number behind the file sets
the threads.

| Text, Ryzen 9 9955HX, 12 threads | First word | Complete | Words per second |
| --- | --- | --- | --- |
| A question of 4 words | 7 ms | 29 ms | 180 |
| A paragraph of 77 words | 36 ms | 615 ms | 166 |
| A text of 2,300 words | 80 ms | 4.4 s | 590 |

The model for other languages has four times as many weights and writes 42 words per second on the same computer.

More threads than about three quarters of the cores gain little.
