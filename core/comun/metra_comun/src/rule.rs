//! The rules Metra checks, as data: `metra_core` never writes them in a language. The interface says
//! each one in the user's language (`explain` in desktop). A `THROW` of a query carries the same
//! code, `rule:<key>|<data>`, which `Rule::from_code` turns back into the rule.

use crate::DomainError;

use super::DbError;

/// A field a message names (the interface gives it its label, with its article).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Description,
    InputName,
    Unit,
    Specs,
    TemplateName,
    LineName,
    Formula,
    ProjectName,
    IndexName,
    BarName,
    Namespace,
    Database,
}

/// The kind of a row in an imported sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Title,
    Item,
}

/// What a change found gone (deleted in another session): `rule:gone:<key>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    Template,
    FooterLine,
    FooterLines,
    OverheadRow,
    Input,
    Item,
    Project,
    Bar,
    Unit,
    Index,
}

impl Thing {
    fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "template" => Self::Template,
            "footer_line" => Self::FooterLine,
            "footer_lines" => Self::FooterLines,
            "overhead_row" => Self::OverheadRow,
            "input" => Self::Input,
            "item" => Self::Item,
            "project" => Self::Project,
            "bar" => Self::Bar,
            "unit" => Self::Unit,
            "index" => Self::Index,
            _ => return None,
        })
    }
}

/// What a change found edited in another session since the view read it: `rule:changed:<key>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edited {
    Measurements,
    Steel,
    OverheadRows,
}

impl Edited {
    fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "measurements" => Self::Measurements,
            "steel" => Self::Steel,
            "overhead_rows" => Self::OverheadRows,
            _ => return None,
        })
    }
}

/// A rule Metra refuses, with the data its message needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    /// What is wrong with row `row` (1-based) of an imported file.
    AtRow {
        row: usize,
        rule: Box<Rule>,
    },
    Empty(Field),
    TooLong {
        field: Field,
        max: usize,
    },
    /// A value that is not a number, as typed.
    BadNumber(String),
    /// A value that is not a number at all (a footer amount left as nothing).
    NotNumber,
    Negative,
    Position,
    Area,
    Months,
    Share,
    HoursPerDay,
    YieldZero,
    BadCode(String),
    TempCode,
    BadIndex(String),
    IndexName(String),
    IndexValue {
        code: String,
        area: i64,
        month: String,
    },
    /// The index `code` already has a value for this area and month (empty: any month).
    IndexRepeated {
        code: String,
        area: i64,
        month: String,
    },
    BadMonth(String),
    BaseMonth,
    MonthsMixed,
    IndexCodeColumn,
    NoIndices,
    MonomialSymbol,
    MonomialRepeated(String),
    IndexInTwoMonomials(String),
    FormulaChar(char),
    FormulaTrailing,
    FormulaMissingValue,
    FormulaParen,
    DivisionByZero,
    AliasFormat,
    AliasDirectCost,
    UnknownAlias(String),
    AliasBelow(String),
    FooterHasNoLines,
    ProjectNotFound,
    WrongType,
    ParentOtherProject,
    AcuOtherProject,
    AcuOwnership,
    ItemOtherProject,
    InputOtherProject,
    SubOtherProject,
    SubNotOfItem,
    ReadOnly,
    /// Something a change points at is no longer there: refresh the view.
    Gone(Thing),
    /// Something changed in another session: refresh the view.
    Changed(Edited),
    CatalogChangedDuringImport,
    /// A unit leaving in a replace got a new entry while the replace was planned.
    CatalogChangedDuringReplace,
    MessageNotSaved,
    NoRoomFor {
        last: usize,
        number: usize,
    },
    /// A code past the next free one of its title would leave a gap: the next free one.
    CodeGap(String),
    NoParentTitle {
        parent: String,
        code: String,
    },
    PickParentTitle,
    LevelFull,
    TitleInsideItself,
    SameLevel,
    SubitemHasCode,
    NotASubitem,
    SubitemExists,
    CodeMustStartWithParent,
    OnlyTitlesContain,
    TitleNoAcu,
    TitleNoMeasurements,
    /// The partida has measurement rows, so it cannot be measured as steel too.
    MeasuredByRows,
    /// The partida is measured as steel, so it takes no measurement rows.
    MeasuredAsSteel,
    /// A steel bar needs a diameter and a weight.
    BarWithoutWeight,
    TitleNoYield,
    TitleAsSub,
    SelfSub,
    SubMustBeItem,
    /// `item` already uses the partida being added, so it would make a cycle.
    Cycle(String),
    /// `item` uses this partida in its ACU, so it cannot be deleted before that row goes.
    UsedAsSub(String),
    /// `item` already uses `uses`, so copying one into the other would make a cycle.
    CycleCopy {
        item: String,
        uses: String,
    },
    SubInAcu,
    InputInAcu,
    PickInputType,
    InputExists,
    InputNameTaken,
    InputInUse,
    /// The catalog already has an entry with that name (and unit and type, for an input).
    CatalogTaken,
    /// «Reemplazar» by the same entry.
    ReplaceSame,
    /// «Reemplazar» in a list that has no such thing (indices, bars).
    NotReplaceable,
    SameInputMerge,
    NoInputsToIndex,
    NewInput(String),
    PickOtherItem,
    CopySameProject,
    SourceHasNoOverheads,
    NothingToMove,
    NotAType(String),
    ItemRepeated(String),
    /// A metrado import needs the file and the budget to have the same partidas: what only one
    /// of them has, by code (empty when there is nothing on that side).
    ImportCodesMismatch {
        missing: String,
        extra: String,
    },
    InputRepeated(String),
    KindChanged {
        code: String,
        stored: Level,
        file: Level,
    },
    NoContainer {
        code: String,
        parent: String,
    },
    TitleWithQuantity(String),
    EmptyFile,
    /// Not a Metra project file: the magic is missing.
    NotProjectFile,
    /// Damaged: it does not decompress or read back.
    ProjectFileBroken,
    /// A row names what the file does not have (`what`: the row's name).
    ProjectFileInconsistent(String),
    NoRows,
    ExcelRead(String),
    ExcelNoSheets,
    ExcelWrite(String),
    ServerInfo,
    Project(DomainError),
    /// Cronograma: a week with no working day.
    NoWorkdays,
    /// A date of the schedule (a holiday, a «no antes de») that is not one, as typed.
    ScheduleDate(String),
    /// A predecessor that cannot be read, as typed.
    BadLink(String),
    /// A predecessor's code that is no partida of the budget.
    LinkTarget(String),
    /// The partida with this code already waits, through its predecessors, for the one edited.
    ScheduleCycle(String),
    TaskDays {
        max: u32,
    },
    Crews {
        max: u32,
    },
    Progress,
}

impl Rule {
    /// The row of an imported file this rule is about.
    pub fn at_row(self, row: usize) -> Self {
        Self::AtRow { row, rule: Box::new(self) }
    }

    /// The rule a query's `THROW` names: `rule:<key>|<data>`, without the `rule:` (the data is
    /// what follows the first `|`, and a second `|` separates two values, as `cycle_copy`).
    pub fn from_code(code: &str) -> Option<Self> {
        let (key, data) = match code.split_once('|') {
            Some((key, data)) => (key, data),
            None => (code, ""),
        };
        let text = || data.to_owned();
        let pair = || data.split_once('|').map(|(first, second)| (first.to_owned(), second.to_owned()));
        if let Some(thing) = key.strip_prefix("gone:") {
            return Thing::from_key(thing).map(Self::Gone);
        }
        if let Some(thing) = key.strip_prefix("changed:") {
            return Edited::from_key(thing).map(Self::Changed);
        }
        Some(match key {
            "item_other_project" => Self::ItemOtherProject,
            "input_other_project" => Self::InputOtherProject,
            "sub_other_project" => Self::SubOtherProject,
            "sub_not_of_item" => Self::SubNotOfItem,
            "parent_other_project" => Self::ParentOtherProject,
            "acu_other_project" => Self::AcuOtherProject,
            "acu_ownership" => Self::AcuOwnership,
            "wrong_type" => Self::WrongType,
            "only_titles_contain" => Self::OnlyTitlesContain,
            "code_must_start_with_parent" => Self::CodeMustStartWithParent,
            "title_no_acu" => Self::TitleNoAcu,
            "title_no_measurements" => Self::TitleNoMeasurements,
            "measured_by_rows" => Self::MeasuredByRows,
            "measured_as_steel" => Self::MeasuredAsSteel,
            "title_no_yield" => Self::TitleNoYield,
            "title_as_sub" => Self::TitleAsSub,
            "self_sub" => Self::SelfSub,
            "sub_must_be_item" => Self::SubMustBeItem,
            "cycle" => Self::Cycle(text()),
            "used_as_sub" => Self::UsedAsSub(text()),
            "cycle_copy" => {
                let (item, uses) = pair()?;
                Self::CycleCopy { item, uses }
            }
            "sub_in_acu" => Self::SubInAcu,
            "input_in_acu" => Self::InputInAcu,
            "pick_input_type" => Self::PickInputType,
            "input_exists" => Self::InputExists,
            "input_name_taken" => Self::InputNameTaken,
            "input_in_use" => Self::InputInUse,
            "catalog_taken" => Self::CatalogTaken,
            "replace_same" => Self::ReplaceSame,
            "not_replaceable" => Self::NotReplaceable,
            "same_input_merge" => Self::SameInputMerge,
            "pick_parent_title" => Self::PickParentTitle,
            "no_parent_title" => {
                let (parent, code) = pair()?;
                Self::NoParentTitle { parent, code }
            }
            "code_gap" => Self::CodeGap(text()),
            "level_full" => Self::LevelFull,
            "title_inside_itself" => Self::TitleInsideItself,
            "same_level" => Self::SameLevel,
            "subitem_has_code" => Self::SubitemHasCode,
            "not_a_subitem" => Self::NotASubitem,
            "subitem_exists" => Self::SubitemExists,
            "pick_other_item" => Self::PickOtherItem,
            "copy_same_project" => Self::CopySameProject,
            "source_has_no_overheads" => Self::SourceHasNoOverheads,
            "nothing_to_move" => Self::NothingToMove,
            "temp_code" => Self::TempCode,
            "footer_has_no_lines" => Self::FooterHasNoLines,
            "catalog_changed_during_import" => Self::CatalogChangedDuringImport,
            "catalog_changed_during_replace" => Self::CatalogChangedDuringReplace,
            _ => return None,
        })
    }
}

/// A week with no working day (`metra_calc`'s calendar), as the rule the user is shown.
impl From<metra_calc::calendario::NoWorkdays> for Rule {
    fn from(_: metra_calc::calendario::NoWorkdays) -> Self {
        Rule::NoWorkdays
    }
}

impl From<Rule> for DbError {
    fn from(rule: Rule) -> Self {
        DbError::Rule(rule)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_read_back_as_their_rule() {
        assert_eq!(Rule::from_code("item_other_project"), Some(Rule::ItemOtherProject));
        assert_eq!(Rule::from_code("gone:overhead_row"), Some(Rule::Gone(Thing::OverheadRow)));
        assert_eq!(Rule::from_code("changed:steel"), Some(Rule::Changed(Edited::Steel)));
        assert_eq!(Rule::from_code("changed:template"), None, "only edits are reported as changed");
        assert_eq!(Rule::from_code("gone:codes"), None);
        assert_eq!(Rule::from_code("cycle|Muro de ladrillo"), Some(Rule::Cycle("Muro de ladrillo".into())));
        assert_eq!(Rule::from_code("cycle_copy|01.01|02.03"), Some(Rule::CycleCopy { item: "01.01".into(), uses: "02.03".into() }));
        assert_eq!(Rule::from_code("no_parent_title|01|01.02"), Some(Rule::NoParentTitle { parent: "01".into(), code: "01.02".into() }));
        assert_eq!(Rule::from_code("unknown_rule"), None);
        assert_eq!(Rule::from_code("gone:nothing"), None);
        assert_eq!(Rule::from_code("cycle_copy|only_one"), None, "a pair needs both values");
    }

    #[test]
    fn a_row_wraps_its_rule() {
        assert_eq!(Rule::Negative.at_row(3), Rule::AtRow { row: 3, rule: Box::new(Rule::Negative) });
    }
}
