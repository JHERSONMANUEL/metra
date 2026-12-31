//! Metra's backups: everything that saves a copy of data and reads it back. Today the `.metra`
//! project file (`metra_files`) and the pipe that carries those files to a plugin (`plugin`);
//! later the backups of a database, a namespace or a server go here as sibling modules. Only the
//! file format and its checks: no database, no Metra core, no UI, so any program (Metra, a converter)
//! reads and writes the same files.

pub mod metra_files;
pub mod plugin;
