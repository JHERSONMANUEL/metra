//! The file's bytes: the magic and the zstd-compressed JSON (`model.rs`).

use std::io::Read;

use super::error::FileError;
use super::model::{MAGIC, MAX_JSON, ProjectFile};

impl ProjectFile {
    /// The file's bytes: the magic and the compressed JSON.
    pub fn encode(&self) -> Result<Vec<u8>, FileError> {
        // The JSON goes straight into the compressor: the project is never held a second time
        // as text (a large one is tens of MB of it).
        let mut out = Vec::from(MAGIC);
        let mut encoder = zstd::Encoder::new(&mut out, 9).map_err(|_| FileError::Broken)?;
        encoder.include_checksum(true).map_err(|_| FileError::Broken)?;
        let mut buffered = std::io::BufWriter::with_capacity(1 << 16, encoder);
        serde_json::to_writer(&mut buffered, self).map_err(|_| FileError::Broken)?;
        buffered.into_inner().map_err(|_| FileError::Broken)?.finish().map_err(|_| FileError::Broken)?;
        Ok(out)
    }

    /// Reads a file's bytes back. Refuses what is not a BIX project, what is damaged and what
    /// unpacks to more than `MAX_JSON`.
    pub fn decode(bytes: &[u8]) -> Result<Self, FileError> {
        let body = bytes.strip_prefix(MAGIC).ok_or(FileError::NotBix)?;
        let decoder = zstd::Decoder::new(body).map_err(|_| FileError::Broken)?;
        let mut json = Vec::new();
        decoder.take(MAX_JSON + 1).read_to_end(&mut json).map_err(|_| FileError::Broken)?;
        if json.len() as u64 > MAX_JSON {
            return Err(FileError::TooLarge);
        }
        serde_json::from_slice(&json).map_err(|_| FileError::Broken)
    }
}
