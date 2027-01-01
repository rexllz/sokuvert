//! Writes down Chinese and English speech, sentence by sentence, while it goes on.
//!
//! [`Recognizer`] turns a few seconds of sound into text. [`Speech`] uses it for sound without an end: it listens to
//! the current sentence again and again while that grows, and moves on once the sentence is over.

mod features;
mod model;
mod speech;

pub use features::RATE;
pub use model::{Recognizer, Token};
pub use speech::{Heard, Speech};

pub type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The files of the model, in the order encoder, decoder, joiner and list of tokens.
pub const FILES: [&str; 4] = [
    "encoder-epoch-99-avg-1.int8.onnx",
    "decoder-epoch-99-avg-1.onnx",
    "joiner-epoch-99-avg-1.int8.onnx",
    "tokens.txt",
];
