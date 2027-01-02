//! The parts of files sent to a test machine, as they go on the wire: their bytes in base64.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use code_code_core::sent_files::Piece;
use serde::{Deserialize, Serialize};

/// A [`Piece`] of a file.
#[derive(Serialize, Deserialize)]
pub struct SentPiece {
    /// The hash of the whole file.
    hash: String,
    /// Where in the file it starts.
    offset: u64,
    base64: String,
    /// Whether it is the last of the file.
    last: bool,
}

impl From<Piece> for SentPiece {
    fn from(piece: Piece) -> Self {
        let Piece { hash, offset, bytes, last } = piece;
        Self { hash, offset, base64: BASE64.encode(bytes), last }
    }
}

impl SentPiece {
    /// The piece it is; fails when its bytes do not read.
    pub fn read(self) -> anyhow::Result<Piece> {
        let Self { hash, offset, base64, last } = self;
        Ok(Piece { hash, offset, bytes: BASE64.decode(base64)?, last })
    }
}
