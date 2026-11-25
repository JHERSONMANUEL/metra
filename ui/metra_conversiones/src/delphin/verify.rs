//! Checks a written `.metra`: it decodes, equals what was converted, every reference resolves, its
//! counts are the report's, and the unit costs Metra will compute from it come near Delphin's.

use metra_backup::metra_files::{FileError, ProjectFile};

use super::to_metra::{Counts, Report};
use crate::costos;

/// A partida whose unit cost in Metra will differ from Delphin's: (code, name, Delphin, Metra).
pub type Difference = (String, String, f64, f64);

/// Checks the written bytes; returns the partidas whose unit cost differs by a cent or more.
pub fn verify(bytes: &[u8], written: &ProjectFile, report: &Report) -> Result<Vec<Difference>, FileError> {
    let file = ProjectFile::decode(bytes)?;
    if &file != written {
        return Err(FileError::Broken);
    }
    file.check()?;
    let counts = Counts::of(&file);
    if counts != report.file {
        return Err(FileError::Inconsistent(format!("{counts:?} frente a {:?}", report.file)));
    }
    let costs = costos::of(&file).unit;
    Ok(report
        .delphin_costs
        .iter()
        .filter_map(|(code, name, delphin)| {
            let metra = costs.get(&(code.clone(), false)).copied().unwrap_or(0.);
            ((metra - delphin).abs() >= 0.005).then(|| (code.clone(), name.clone(), *delphin, metra))
        })
        .collect())
}
