//! The context of one partida as the assistants read it, in the parts and order their
//! profile lists. Shared by the measurements, ACU and specifications assistants.

use bix_core::presupuesto::Amount;
use std::fmt::Write as _;

use crate::profile::{AssistantProfile, ContextPart};
use bix_core::presupuesto::{
    Measurement
};
use crate::context::{AcuLine, ItemContext, record_text};

/// Measurement rows numbered from 1: the number an assistant uses to fix or remove one.
pub(crate) fn measurement_rows(rows: &[Measurement]) -> String {
    let dim = |value: Option<&Amount>| value.map(|v| v.get()).map_or("-".to_string(), |v| v.to_string());
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            format!(
                "{}. {} | veces {} | N° {} | L {} | A {} | H {} | parcial {:.2}",
                index + 1,
                row.description,
                row.times.get(),
                row.count.get(),
                dim(row.length.as_ref()),
                dim(row.width.as_ref()),
                dim(row.height.as_ref()),
                row.total()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// ACU lines numbered from 1, with cuadrilla or quantity as the row uses.
pub(crate) fn acu_rows(lines: &[AcuLine]) -> String {
    lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let amount = if line.crew > 0. { format!("cuadrilla {}", line.crew) } else { format!("cantidad {}", line.quantity) };
            let waste = if line.waste > 0. { format!(", desperdicio {} %", line.waste) } else { String::new() };
            format!("{}. {} ({}, {}) — {amount}{waste}", index + 1, line.input, line.kind, line.unit)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The parts of `context` the profile reads, then the user's instruction.
pub(crate) fn prompt(profile: &AssistantProfile, context: &ItemContext, instruction: &str) -> String {
    let mut parts = Vec::new();
    for part in &profile.context {
        let text = match part {
            ContextPart::Project if context.place.is_empty() => format!("Proyecto: {} (id {})", context.project, context.project_id),
            ContextPart::Project => format!("Proyecto: {} ({}) (id {})", context.project, context.place, context.project_id),
            ContextPart::Titles if context.titles.is_empty() => continue,
            ContextPart::Titles => format!("Ubicación en el presupuesto: {}", context.titles.join(" > ")),
            ContextPart::Item if context.is_title => format!("Título {}: {} (id {})", context.code, context.name, record_text(&context.id)),
            ContextPart::Item => format!(
                "Partida {}: {} (id {}) — unidad: {} — rendimiento: {} {}/día con jornada de {} h",
                context.code,
                context.name,
                record_text(&context.id),
                if context.unit.is_empty() { "sin unidad" } else { &context.unit },
                context.productivity,
                if context.unit.is_empty() { "und" } else { &context.unit },
                context.hours
            ),
            ContextPart::Specs if context.specs.trim().is_empty() => "Especificaciones técnicas: todavía no tiene.".into(),
            ContextPart::Specs => format!("Especificaciones técnicas actuales:\n{}", context.specs.trim()),
            ContextPart::Acu if context.acu.is_empty() => "ACU registrado: ningún insumo todavía.".into(),
            ContextPart::Acu => format!("ACU registrado:\n{}", acu_rows(&context.acu)),
            ContextPart::Measurements if context.quantities.is_empty() => "Metrado registrado: ninguna fila todavía.".into(),
            ContextPart::Measurements => format!("Metrado registrado:\n{}", measurement_rows(&context.quantities)),
            ContextPart::Inputs if context.inputs.is_empty() => continue,
            ContextPart::Inputs => {
                let lines: Vec<_> = context.inputs.iter().map(|i| format!("- {} ({}, {}) {:.2}", i.name, i.kind, i.unit, i.price)).collect();
                format!("Insumos de este proyecto con su precio (usa el mismo nombre para reutilizarlos):\n{}", lines.join("\n"))
            }
            ContextPart::Similar => {
                let examples: Vec<_> = context
                    .similar
                    .iter()
                    .filter_map(|s| {
                        let mut text = format!("Ejemplo del proyecto {} ({}, rendimiento {}):", s.project, s.unit, s.productivity);
                        let measured = profile.reads(ContextPart::Measurements) && !s.quantities.is_empty();
                        let analysed = profile.reads(ContextPart::Acu) && !s.acu.is_empty();
                        if measured {
                            let _ = write!(text, "\nMetrado:\n{}", measurement_rows(&s.quantities));
                        }
                        if analysed {
                            let _ = write!(text, "\nACU:\n{}", acu_rows(&s.acu));
                        }
                        (measured || analysed).then_some(text)
                    })
                    .collect();
                if examples.is_empty() {
                    continue;
                }
                format!("La misma partida en tus otros proyectos:\n{}", examples.join("\n"))
            }
            // The whole sheet, other projects' prices and the schedule belong to the budget,
            // inputs and schedule assistants, not to one partida.
            ContextPart::Sheet | ContextPart::Prices | ContextPart::Schedule => continue,
        };
        parts.push(text);
    }
    parts.push(format!("Instrucción del usuario:\n{}", instruction.trim()));
    parts.join("\n\n")
}
