//! The pipe between Metra and its plugins (std only): it carries `.metra` bytes and never reads
//! them, so a program speaks it without opening a file.
//!
//! Metra and its plugins (Metra Conversiones) talk over the plugin's standard input and output: Metra
//! starts it with `--plugin <task>`, they trade frames, and the plugin closes once its task is
//! done (an ended input, Metra gone, closes it too). Projects travel as the bytes of a `.metra`
//! (`metra_files`), never as files: what a plugin reads (Delphin, SQLite…) stays in its process.
//!
//! A frame: one tag byte, the payload's length (u32, little end) and the payload.
//! - Import: the plugin sends `Project` frames, then `Done` with what it did in words.
//! - Export: Metra sends `Names` (the projects it may export); the plugin answers `Wanted` (the
//!   ones chosen); Metra sends their `Project` frames in that order and `Done`; the plugin writes
//!   them and answers `Done` with what it did.

use std::io::{self, Read, Write};

/// The argument that starts a program as Metra's plugin, before the task.
pub const ARG: &str = "--plugin";

/// A frame larger than this is not a project: the stream is broken.
const FRAME_MAX: usize = 512 << 20;

/// What Metra asks a plugin for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    /// Projects from other programs into Metra's database.
    Import,
    /// Projects of Metra's database out to other programs.
    Export,
}

impl Task {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Export => "export",
        }
    }

    /// The task of a command line (`--plugin import`), if it starts a plugin.
    pub fn from_args(mut args: impl Iterator<Item = String>) -> Option<Self> {
        args.find(|arg| arg == ARG)?;
        match args.next()?.as_str() {
            "import" => Some(Self::Import),
            "export" => Some(Self::Export),
            _ => None,
        }
    }
}

/// What a frame holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    /// Project names (`names`).
    Names,
    /// The names chosen (`names`).
    Wanted,
    /// A project as `.metra` bytes.
    Project,
    /// The end; from a plugin, what it did in words (UTF-8).
    Done,
}

impl Tag {
    const fn byte(self) -> u8 {
        match self {
            Self::Names => b'L',
            Self::Wanted => b'W',
            Self::Project => b'P',
            Self::Done => b'D',
        }
    }

    const fn of(byte: u8) -> Option<Self> {
        match byte {
            b'L' => Some(Self::Names),
            b'W' => Some(Self::Wanted),
            b'P' => Some(Self::Project),
            b'D' => Some(Self::Done),
            _ => None,
        }
    }
}

/// Writes one frame and flushes it.
pub fn write(out: &mut impl Write, tag: Tag, payload: &[u8]) -> io::Result<()> {
    let length = u32::try_from(payload.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame too large"))?;
    out.write_all(&[tag.byte()])?;
    out.write_all(&length.to_le_bytes())?;
    out.write_all(payload)?;
    out.flush()
}

/// Reads the next frame; `None` once the other side closed the stream.
pub fn read(input: &mut impl Read) -> io::Result<Option<(Tag, Vec<u8>)>> {
    let mut tag = [0];
    loop {
        match input.read(&mut tag) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    let tag = Tag::of(tag[0]).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unknown frame"))?;
    let mut length = [0; 4];
    input.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > FRAME_MAX {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    // Cap initial allocation to 1 MiB so a corrupt/truncated length header cannot OOM before EOF.
    let mut payload = Vec::with_capacity(length.min(1 << 20));
    input.take(length as u64).read_to_end(&mut payload)?;
    if payload.len() != length {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated frame payload"));
    }
    Ok(Some((tag, payload)))
}

/// Names as a payload: joined by NUL, which no name holds.
pub fn names(list: &[String]) -> Vec<u8> {
    list.join("\0").into_bytes()
}

/// A payload of `names`, back as names.
pub fn parse_names(payload: &[u8]) -> Vec<String> {
    if payload.is_empty() {
        return Vec::new();
    }
    String::from_utf8_lossy(payload).split('\0').map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_names_go_and_come_back() {
        let mut wire = Vec::new();
        let list = vec!["Puente".to_owned(), "Casa (2)".to_owned()];
        write(&mut wire, Tag::Names, &names(&list)).unwrap();
        write(&mut wire, Tag::Project, b"BIXPROJ").unwrap();
        write(&mut wire, Tag::Done, b"").unwrap();
        let mut input = wire.as_slice();
        let (tag, payload) = read(&mut input).unwrap().unwrap();
        assert_eq!((tag, parse_names(&payload)), (Tag::Names, list));
        assert_eq!(read(&mut input).unwrap(), Some((Tag::Project, b"BIXPROJ".to_vec())));
        assert_eq!(read(&mut input).unwrap(), Some((Tag::Done, Vec::new())));
        assert_eq!(read(&mut input).unwrap(), None, "a closed stream ends");
        assert!(parse_names(b"").is_empty());
    }

    #[test]
    fn a_plugin_knows_its_task() {
        let args = |line: &str| line.split(' ').map(str::to_owned).collect::<Vec<_>>().into_iter();
        assert_eq!(Task::from_args(args("conv.exe --plugin import")), Some(Task::Import));
        assert_eq!(Task::from_args(args("conv.exe --plugin export")), Some(Task::Export));
        assert_eq!(Task::from_args(args("conv.exe")), None);
        assert_eq!(Task::from_args(args("conv.exe --plugin other")), None);
    }
}
