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

    /// Reads a file's bytes back. Refuses what is not a Metra project, what is damaged and what
    /// unpacks to more than `MAX_JSON`.
    pub fn decode(bytes: &[u8]) -> Result<Self, FileError> {
        let body = bytes.strip_prefix(MAGIC).ok_or(FileError::NotMetra)?;
        let decoder = zstd::Decoder::new(body).map_err(|_| FileError::Broken)?;
        // Stream straight from the decompressor into serde_json so large projects are never
        // held in memory twice (once as uncompressed JSON text and once as `ProjectFile`).
        let mut exceeded = false;
        let reader = CappedReader { inner: decoder, read: 0, limit: MAX_JSON, exceeded: &mut exceeded };
        let buffered = std::io::BufReader::with_capacity(1 << 16, reader);
        match serde_json::from_reader(buffered) {
            Ok(file) => Ok(file),
            Err(_) if exceeded => Err(FileError::TooLarge),
            Err(_) => Err(FileError::Broken),
        }
    }
}

/// Counts decompressed bytes and aborts as soon as `limit` is exceeded.
struct CappedReader<'a, R> {
    inner: R,
    read: u64,
    limit: u64,
    exceeded: &'a mut bool,
}

impl<R: Read> Read for CappedReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read = self.read.saturating_add(n as u64);
        if self.read > self.limit {
            *self.exceeded = true;
            return Err(std::io::Error::other("exceeded MAX_JSON"));
        }
        Ok(n)
    }
}
