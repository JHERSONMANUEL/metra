//! BIX's backups: everything that saves a copy of data and reads it back. Today the `.bix`
//! project file (`bix_files`) and the pipe that carries those files to a plugin (`plugin`);
//! later the backups of a database, a namespace or a server go here as sibling modules. Only the
//! file format and its checks: no database, no BIX core, no UI, so any program (BIX, a converter)
//! reads and writes the same files.

pub mod bix_files;
pub mod plugin;
