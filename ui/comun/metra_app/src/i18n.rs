use serde::{Deserialize, Serialize};

/// The words the core asks for (report titles, column names: `report.*`), in the language
/// chosen. The core holds none of its own (`metra_comun::Words`).
pub fn words(key: &'static str) -> std::borrow::Cow<'static, str> {
    rust_i18n::t!(key)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    Es,
    En,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::Es, Language::En];

    pub fn code(&self) -> &'static str {
        match self {
            Language::Es => "es",
            Language::En => "en",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Language::Es => "Español",
            Language::En => "English",
        }
    }

    pub fn from_code(code: &str) -> Self {
        match code.to_lowercase().as_str() {
            "en" | "en-us" | "en-gb" => Language::En,
            _ => Language::Es,
        }
    }
}

pub fn current_language() -> Language {
    Language::from_code(&rust_i18n::locale())
}

pub fn set_language(lang: Language) {
    rust_i18n::set_locale(lang.code());
}

pub fn init(saved_locale: Option<&str>) {
    let lang = saved_locale.map(Language::from_code).unwrap_or(Language::Es);
    set_language(lang);
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, path::Path};

    /// `section.key` of every entry in a locale file (two levels: `section:` then `  key: …`).
    fn keys_of(file: &str) -> BTreeSet<String> {
        let mut section = String::new();
        let mut keys = BTreeSet::new();
        for line in file.lines().filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#')) {
            let Some((name, _)) = line.split_once(':') else { continue };
            if line.starts_with(' ') {
                keys.insert(format!("{section}.{}", name.trim()));
            } else {
                section = name.trim().to_owned();
            }
        }
        keys
    }

    /// The keys the code asks the `t!` macro for, written as a literal.
    fn keys_used(folder: &Path, keys: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                keys_used(&path, keys);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let code = std::fs::read_to_string(&path).unwrap();
                for (at, _) in code.match_indices("t!(\"") {
                    // `format!(` and others end in `t!(` too: only the macro itself.
                    if code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let rest = &code[at + 4..];
                    keys.insert(rest[..rest.find('"').unwrap()].to_owned());
                }
            }
        }
    }

    /// Every text the screens ask for exists in Spanish and in English: a missing one would show
    /// on screen as its key (`budget.algo`), and the two files list the same texts.
    #[test]
    fn every_text_exists_in_both_languages() {
        let ui_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let locales = ui_root.join("comun/locales");
        let es = keys_of(&std::fs::read_to_string(locales.join("es.yml")).unwrap());
        let en = keys_of(&std::fs::read_to_string(locales.join("en.yml")).unwrap());
        assert_eq!(es.difference(&en).collect::<Vec<_>>(), Vec::<&String>::new(), "only in Spanish");
        assert_eq!(en.difference(&es).collect::<Vec<_>>(), Vec::<&String>::new(), "only in English");
        let mut used = BTreeSet::new();
        for crate_dir in ["comun/metra_app", "metra/ui_cronograma", "metra/ui_presupuesto", "metra/desktop"] {
            keys_used(&ui_root.join(crate_dir).join("src"), &mut used);
        }
        for mode in metra_conexion::conexion::AuthMode::ALL {
            used.insert(format!("auth.{}", mode.key()));
            used.insert(format!("auth.{}_hint", mode.key()));
        }
        for usage in metra_presupuesto::catalogs::Usage::ALL {
            used.insert(format!("catalogs.usage_{}", usage.key()));
            used.insert(format!("catalogs.empty_{}", usage.key()));
        }
        for issue in metra_presupuesto::review::Issue::ALL {
            used.insert(format!("review.{}", issue.key()));
            used.insert(format!("review.{}_hint", issue.key()));
        }
        let missing: Vec<_> = used.iter().filter(|key| !es.contains(*key)).collect();
        assert!(missing.is_empty(), "used but not translated: {missing:?}");
        for locale in ["es", "en"] {
            for key in &used {
                let text = rust_i18n::t!(key.as_str(), locale = locale);
                assert!(!text.is_empty() && !text.ends_with(key.as_str()), "{locale}: {key}");
            }
        }
    }
}
