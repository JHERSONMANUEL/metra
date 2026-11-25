//! The files the import guide hands out when the budget has nothing yet, in the user's language:
//! a sheet of titles and partidas and a price list, both as the core's import reads them back.

use metra_core::presupuesto::reportes::sheet::{inputs_header, sheet_header};
use metra_reports::excel::{Sheet, Value};
use rust_i18n::t;

use metra_app::i18n::words;

fn text(key: &'static str) -> Value {
    Value::Text(t!(key).into_owned())
}

/// Titles (no unit or quantity) at three levels and partidas under them.
pub(super) fn sheet_example() -> Sheet {
    let title = |code: &str, name: &'static str| vec![Value::Text(code.into()), text(name)];
    let item = |code: &str, name: &'static str, unit: &str, quantity: f64| vec![Value::Text(code.into()), text(name), Value::Text(unit.into()), Value::Number(quantity)];
    let rows = vec![
        title("1", "example.structures"),
        title("1.1", "example.earthworks"),
        item("1.1.1", "example.trench", "m3", 38.5),
        item("1.1.2", "example.disposal", "m3", 52.6),
        title("1.2", "example.concrete"),
        title("1.2.1", "example.footings"),
        item("1.2.1.1", "example.footing_concrete", "m3", 14.6),
        item("1.2.1.2", "example.footing_steel", "kg", 620.4),
        title("2", "example.architecture"),
        item("2.1", "example.plaster", "m2", 385.6),
    ];
    let mut header = sheet_header(words);
    header.truncate(4);
    Sheet { name: words("report.sheet_budget"), header, widths: vec![10., 50., 8., 12.], rows }
}

/// One input of each usual type, with its unified index.
pub(super) fn inputs_example() -> Sheet {
    let input = |name: &'static str, kind: &'static str, unit: &str, price: f64, index: &str| vec![text(name), text(kind), Value::Text(unit.into()), Value::Number(price), Value::Text(index.into())];
    let rows = vec![
        input("example.operator", "example.labor", "hh", 27.52, "47"),
        input("example.laborer", "example.labor", "hh", 19.6, "47"),
        input("example.cement", "example.materials", "bls", 28.5, "21"),
        input("example.sand", "example.materials", "m3", 55., "04"),
        input("example.mixer", "example.equipment", "hm", 25., "48"),
        input("example.tools", "example.equipment", "%mo", 0., "37"),
    ];
    Sheet { name: words("report.sheet_inputs"), header: inputs_header(words), widths: vec![40., 16., 8., 12., 6.], rows }
}

#[cfg(test)]
mod tests {
    use super::*;
    use metra_core::presupuesto::reportes::sheet::{parse_csv, parse_inputs_csv};

    /// The templates the import guide hands out are files Metra reads, in every language.
    #[test]
    fn the_examples_import_as_they_are() {
        let rows = parse_csv(&metra_reports::excel::to_csv(&sheet_example())).unwrap();
        assert_eq!(rows.len(), 10);
        assert_eq!(rows.iter().filter(|row| row.title).count(), 5);
        assert_eq!(rows.last().map(|row| (row.code.as_str(), row.quantity)), Some(("02.01", Some(385.6))));
        let inputs = parse_inputs_csv(&metra_reports::excel::to_csv(&inputs_example())).unwrap();
        assert_eq!(inputs.len(), 6);
        assert!(inputs.iter().all(|input| !input.kind.is_empty() && !input.unit.is_empty() && input.index.is_some()));
        // The types read back in every language (the locale is not switched: tests run at once).
        for language in metra_app::i18n::Language::ALL {
            for kind in ["example.labor", "example.materials", "example.equipment"] {
                let written = t!(kind, locale = language.code());
                assert!(metra_core::presupuesto::reportes::sheet::input_type_key(&written).is_some(), "{language:?}: {written}");
            }
        }
    }
}
