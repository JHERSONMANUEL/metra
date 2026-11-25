//! What a file names must be in it: the analyses' partidas, subpartidas and inputs, and the
//! gastos generales' sections and kinds, and the cronograma's partidas. The same references Metra's import resolves, with the same
//! words, so a program that writes a file can check it before anyone imports it.

use std::collections::HashSet;

use super::error::FileError;
use super::model::ProjectFile;

impl ProjectFile {
    /// The first reference the file cannot resolve, if any.
    pub fn check(&self) -> Result<(), FileError> {
        let missing = |what: String| Err(FileError::Inconsistent(what));
        let codes: HashSet<&str> = self.items.iter().map(|item| item.code.as_str()).collect();
        let subitems: HashSet<&str> = self.subitems.iter().map(|item| item.name.as_str()).collect();
        let inputs: HashSet<&str> = self.inputs.iter().map(|input| input.name.as_str()).collect();
        // Metra keeps one input per name (trimmed, lower case) in a project: two would be one there.
        let mut keys = HashSet::with_capacity(self.inputs.len());
        if let Some(twin) = self.inputs.iter().find(|input| !keys.insert(input.name.trim().to_lowercase())) {
            return missing(format!("insumo repetido {}", twin.name));
        }
        let owner = |name: &str, subitem: bool| {
            if subitem {
                if subitems.contains(name) { Ok(()) } else { missing(format!("subpartida {name}")) }
            } else if codes.contains(name) {
                Ok(())
            } else {
                missing(format!("partida {name}"))
            }
        };
        for row in &self.acus {
            if !inputs.contains(row.input.as_str()) {
                return missing(format!("insumo {}", row.input));
            }
            owner(&row.item, row.subitem)?;
        }
        for row in &self.subs {
            owner(&row.sub, row.sub_is_subitem)?;
            owner(&row.item, row.subitem)?;
        }
        for line in &self.overheads {
            if !matches!(line.section.as_str(), "fixed" | "variable") {
                return missing(format!("sección {}", line.section));
            }
            if !matches!(line.kind.as_str(), "title" | "subtitle" | "row") {
                return missing(format!("gasto {}", line.kind));
            }
        }
        // The cronograma's partidas and their predecesoras.
        for task in self.schedule.iter().flat_map(|schedule| &schedule.tasks) {
            owner(&task.item, false)?;
            for link in &task.links {
                owner(&link.from, false)?;
            }
        }
        Ok(())
    }
}
