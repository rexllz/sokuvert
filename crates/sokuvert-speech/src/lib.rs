//! Writes down speech, sentence by sentence, while it goes on.
//!
//! [`Recognizer`] turns a few seconds of Chinese or English into text, and [`SenseVoice`] also Japanese and Korean.
//! [`Speech`] uses them for sound without an end: it listens to the current sentence again and again while that grows,
//! and moves on once the sentence is over. [`Ears`] chooses between the two models.

mod ears;
mod features;
mod model;
mod sense;
mod speech;

pub use ears::{Ears, News, Said};
pub use features::RATE;
pub use model::{Recognizer, Token};
pub use sense::SenseVoice;
pub use speech::{Heard, Speech};

pub type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The files of the model, in the order encoder, decoder, joiner and list of tokens.
pub const FILES: [&str; 4] = [
    "encoder-epoch-99-avg-1.int8.onnx",
    "decoder-epoch-99-avg-1.onnx",
    "joiner-epoch-99-avg-1.int8.onnx",
    "tokens.txt",
];

/// The files of the model for other languages, and which ones it adds.
pub const OTHER_FILES: [&str; 2] = ["model.int8.onnx", "tokens.txt"];
pub const OTHER_LANGUAGES: [&str; 2] = ["ja", "ko"];
