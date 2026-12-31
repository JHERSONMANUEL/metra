//! Errors of the connection layer, put in words only when shown. The core says which rule or
//! which database answer happened, with its data; this file says it in the user's language
//! (`t!`), so the app in English never shows Spanish or the database engine's English messages as they are.

use std::{borrow::Cow, fmt};

use metra_comun::error::Said;
use metra_comun::rule::{Edited, Field, Level, Rule, Thing};
use metra_comun::{DbError, DomainError};
use metra_conexion::conexion::{ConnectionError, Expiry, Notice, Refusal};

#[derive(Debug)]
pub enum SessionError {
    /// Metra's own words, already in the user's language.
    Said(String),
    /// What the database answered, or a rule Metra checked.
    Db(DbError),
}

impl Expiry for SessionError {
    fn expired(&self) -> bool {
        matches!(self, Self::Db(error) if error.expired())
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Said(text) => f.write_str(text),
            Self::Db(error) => f.write_str(&explain(error)),
        }
    }
}

impl std::error::Error for SessionError {}

/// A connection error on screen: it is already said in the user's language.
impl From<SessionError> for gpui_kit::SharedString {
    fn from(error: SessionError) -> Self {
        error.to_string().into()
    }
}

impl From<DbError> for SessionError {
    fn from(error: DbError) -> Self {
        Self::Db(error)
    }
}

impl From<Rule> for SessionError {
    fn from(rule: Rule) -> Self {
        Self::Db(DbError::Rule(rule))
    }
}

impl From<ConnectionError> for SessionError {
    fn from(error: ConnectionError) -> Self {
        match error {
            ConnectionError::Db(error) => Self::Db(error),
            other => Self::Said(connection_in_words(&other)),
        }
    }
}

impl From<String> for SessionError {
    fn from(text: String) -> Self {
        Self::Said(text)
    }
}

impl From<&str> for SessionError {
    fn from(text: &str) -> Self {
        Self::Said(text.to_owned())
    }
}

impl From<Cow<'_, str>> for SessionError {
    fn from(text: Cow<'_, str>) -> Self {
        Self::Said(text.into_owned())
    }
}

impl From<std::io::Error> for SessionError {
    fn from(error: std::io::Error) -> Self {
        Self::Said(error.to_string())
    }
}

impl From<serde_json::Error> for SessionError {
    fn from(error: serde_json::Error) -> Self {
        Self::Said(error.to_string())
    }
}

#[cfg(any(test, feature = "test-support"))]
impl PartialEq<Cow<'_, str>> for SessionError {
    fn eq(&self, other: &Cow<'_, str>) -> bool {
        self.to_string().as_str() == other.as_ref()
    }
}

/// A `DbError` in the user's language: the core's rules and the database's answers, said here.
pub fn explain(error: &DbError) -> String {
    match error {
        DbError::NoConfig => t!("db.no_config").into(),
        DbError::Rule(rule) => rule_in_words(rule),
        DbError::Partial { done, total, error } => t!("db.partial", done = done, total = total, error = explain(error)).into(),
        DbError::Db(text) => in_words(&Said::read(text)),
        DbError::Decode(detail) => in_words(&Said::Internal(detail.clone())),
    }
}

/// An error of a connection step (`metra_core::conexion`) in the user's language.
pub fn connection_in_words(error: &ConnectionError) -> String {
    match error {
        ConnectionError::Refused(refusal) => t!(refusal_key(*refusal)).into(),
        ConnectionError::Db(error) => explain(error),
        ConnectionError::Unreachable(url) => t!("session.unreachable", url = url).into(),
        ConnectionError::FolderNotCreated(error) => t!("session.folder_not_created", error = error).into(),
        ConnectionError::CreatedNotPrepared(error) => t!("session.created_not_prepared", error = connection_in_words(error)).into(),
        // The same version with another schema: a development build that changed it unbumped.
        ConnectionError::OtherVersion(Some(found)) if found == metra_comun::schema::VERSION => t!("session.other_schema", current = found).into(),
        ConnectionError::OtherVersion(Some(found)) => t!("session.other_version", found = found, current = metra_comun::schema::VERSION).into(),
        ConnectionError::OtherVersion(None) => t!("session.older_version", current = metra_comun::schema::VERSION).into(),
        ConnectionError::CloudApi(detail) => t!("session.cloud_api", detail = detail).into(),
        ConnectionError::Io(error) => error.to_string(),
        ConnectionError::Json(error) => error.to_string(),
    }
}

/// What a session tells once a step went through, in the user's language.
pub fn notice_in_words(notice: &Notice) -> String {
    match notice {
        Notice::LimitedScope => t!("session.limited_scope").into(),
        Notice::Viewer => t!("session.viewer").into(),
        Notice::CannotListDatabases(error) => t!("session.cannot_list_databases", error = explain(error)).into(),
        Notice::RecordReadOnly => t!("session.record_read_only").into(),
        Notice::Offline => t!("session.offline").into(),
    }
}

fn refusal_key(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::KeyNotPrepared => "session.key_not_prepared",
        Refusal::KeyIncomplete => "session.key_incomplete",
        Refusal::KeyInvalid => "session.key_invalid",
        Refusal::PathNotFound => "session.path_not_found",
        Refusal::NotAnExport => "session.not_an_export",
        Refusal::LegacySurrealSpace => "session.legacy_surreal_space",
        Refusal::InvalidTursoSpace => "session.invalid_turso_space",
        Refusal::FolderEmpty => "session.folder_empty",
        Refusal::LocalPathExists => "session.local_path_exists",
        Refusal::CannotListNamespaces => "session.cannot_list_namespaces",
        Refusal::WsAddress => "session.ws_address",
        Refusal::DatabaseNeedsNamespace => "session.database_needs_namespace",
        Refusal::ModeNeedsNamespace => "session.mode_needs_namespace",
        Refusal::ModeNeedsDatabase => "session.mode_needs_database",
        Refusal::UserAndPassword => "session.user_and_password",
        Refusal::KeyNotAccepted => "session.key_not_accepted",
        Refusal::TokenNeeded => "session.token_needed",
        Refusal::TokenInvalid => "session.token_invalid",
        Refusal::RecordAccessNeeded => "session.record_access_needed",
        Refusal::ParamsInvalidJson => "session.params_invalid_json",
        Refusal::ParamsNotObject => "session.params_not_object",
        Refusal::ParamsReserved => "session.params_reserved",
        Refusal::ReadOnly => "session.read_only",
        Refusal::NoAccessKey => "session.no_access_key",
        Refusal::NamespaceUnavailable => "session.namespace_unavailable",
        Refusal::PickNamespaceFirst => "session.pick_namespace_first",
        Refusal::DatabaseUnavailable => "session.database_unavailable",
        Refusal::PickDatabase => "session.pick_database",
        Refusal::SchemaUnreadable => "session.schema_unreadable",
        Refusal::NoDatabaseInfo => "session.no_database_info",
        Refusal::PreviousNamespaceGone => "session.previous_namespace_gone",
        Refusal::PreviousDatabaseGone => "session.previous_database_gone",
        Refusal::CannotManageNamespaces => "session.cannot_manage_namespaces",
        Refusal::NamespaceExists => "session.namespace_exists",
        Refusal::CannotCreateDatabases => "session.cannot_create_databases",
        Refusal::DatabaseExists => "session.database_exists",
        Refusal::NeedsSchemaRights => "session.needs_schema_rights",
        Refusal::ResourceName => "session.resource_name",
        Refusal::NotMetraDatabase => "session.not_metra_database",
        Refusal::MemberCannotCreate => "session.member_cannot_create",
        Refusal::ReadOnlyProject => "session.read_only_project",
        Refusal::ProjectGone => "session.project_gone",
        Refusal::MemberCannotDelete => "session.member_cannot_delete",
        Refusal::MemberCannotEditCatalogs => "session.member_cannot_edit_catalogs",
        Refusal::DatabaseNotPrepared => "session.database_not_prepared",
        Refusal::BadUserName => "users.bad_name",
        Refusal::ShortPassword => "users.short_password",
        Refusal::NotOwner => "users.not_owner",
        Refusal::UserExists => "users.exists",
        Refusal::UserGone => "users.gone",
        Refusal::PasswordNeeded => "users.password_needed",
        Refusal::NotYourself => "users.not_yourself",
    }
}

/// What the database answered, in the user's language.
pub fn in_words(said: &Said) -> String {
    match said {
        Said::ConnectionLost => t!("db.connection_lost").into(),
        Said::Rule(rule) => rule_in_words(rule),
        Said::BadCredentials => t!("db.bad_credentials").into(),
        Said::BadAccessData => t!("db.bad_access_data").into(),
        Said::NoSuchAccess => t!("db.no_such_access").into(),
        Said::AnonymousRefused => t!("db.anonymous_refused").into(),
        Said::SessionExpired => t!("db.session_expired").into(),
        Said::NoPermission => t!("db.no_permission").into(),
        Said::Repeated(index) => t!(match index.as_str() {
            "idx_projects_name" | "projects.name" => "db.repeated_project",
            "idx_project_item_code" | "project_item.project, project_item.code" => "db.repeated_code",
            "idx_proj_inp" | "project_input.project, project_input.input" => "db.repeated_input",
            "idx_project_acu_pair" | "project_acu.src, project_acu.dst" => "db.repeated_acu",
            "idx_project_sub_pair" | "project_sub.src, project_sub.dst" => "db.repeated_sub",
            "idx_footer_template_name" | "footer_template.name" | "idx_overhead_template_name" | "overhead_template.name" => "db.repeated_template",
            "idx_bix_member_name" | "bix_member.name" | "idx_bix_user_name" | "bix_user.name" => "users.exists",
            _ => "db.repeated_name",
        })
        .into(),
        Said::BadFormat(field) => t!("db.bad_format", field = field_label(field.as_deref())).into(),
        Said::OutOfRange(field) => t!("db.out_of_range", field = field_label(field.as_deref())).into(),
        Said::TimedOut => t!("db.timed_out").into(),
        Said::Internal(detail) => t!("db.internal", detail = detail).into(),
        Said::NothingSaved => t!("db.nothing_saved").into(),
        Said::Other(text) => t!("db.other", detail = text).into(),
    }
}

/// A rule Metra checked, in the user's language. Its data go into the sentence.
pub fn rule_in_words(rule: &Rule) -> String {
    match rule {
        Rule::AtRow { row, rule } => t!("rule.at_row", row = row, problem = rule_in_words(rule)).into(),
        Rule::Empty(field) => t!("rule.empty", field = field_in_words(*field)).into(),
        Rule::TooLong { field, max } => t!("rule.too_long", field = field_in_words(*field), max = max).into(),
        Rule::BadNumber(text) => t!("rule.bad_number", text = text).into(),
        Rule::NotNumber => t!("rule.not_number").into(),
        Rule::Negative => t!("rule.negative").into(),
        Rule::Position => t!("rule.position").into(),
        Rule::Area => t!("rule.area").into(),
        Rule::Months => t!("rule.months").into(),
        Rule::Share => t!("rule.share").into(),
        Rule::HoursPerDay => t!("rule.hours_per_day").into(),
        Rule::YieldZero => t!("rule.yield_zero").into(),
        Rule::BadCode(code) => t!("rule.bad_code", code = code).into(),
        Rule::TempCode => t!("rule.temp_code").into(),
        Rule::BadIndex(text) => t!("rule.bad_index", text = text).into(),
        Rule::IndexName(code) => t!("rule.index_name", code = code).into(),
        Rule::IndexValue { code, area, month } => t!("rule.index_value", code = code, area = area, month = month).into(),
        Rule::IndexRepeated { code, area, month } if month.is_empty() => t!("rule.index_repeated_any", code = code, area = area).into(),
        Rule::IndexRepeated { code, area, month } => t!("rule.index_repeated", code = code, area = area, month = month).into(),
        Rule::BadMonth(text) => t!("rule.bad_month", text = text).into(),
        Rule::BaseMonth => t!("rule.base_month").into(),
        Rule::MonthsMixed => t!("rule.months_mixed").into(),
        Rule::IndexCodeColumn => t!("rule.index_code_column").into(),
        Rule::NoIndices => t!("rule.no_indices").into(),
        Rule::MonomialSymbol => t!("rule.monomial_symbol").into(),
        Rule::MonomialRepeated(symbol) => t!("rule.monomial_repeated", symbol = symbol).into(),
        Rule::IndexInTwoMonomials(code) => t!("rule.index_in_two_monomials", code = code).into(),
        Rule::FormulaChar(c) => t!("rule.formula_char", char = c).into(),
        Rule::FormulaTrailing => t!("rule.formula_trailing").into(),
        Rule::FormulaMissingValue => t!("rule.formula_missing_value").into(),
        Rule::FormulaParen => t!("rule.formula_paren").into(),
        Rule::DivisionByZero => t!("rule.division_by_zero").into(),
        Rule::AliasFormat => t!("rule.alias_format").into(),
        Rule::AliasDirectCost => t!("rule.alias_direct_cost").into(),
        Rule::UnknownAlias(alias) => t!("rule.unknown_alias", alias = alias).into(),
        Rule::AliasBelow(alias) => t!("rule.alias_below", alias = alias).into(),
        Rule::FooterHasNoLines => t!("rule.footer_has_no_lines").into(),
        Rule::ProjectNotFound => t!("rule.project_not_found").into(),
        Rule::WrongType => t!("rule.wrong_type").into(),
        Rule::ParentOtherProject => t!("rule.parent_other_project").into(),
        Rule::AcuOtherProject => t!("rule.acu_other_project").into(),
        Rule::AcuOwnership => t!("rule.acu_ownership").into(),
        Rule::ItemOtherProject => t!("rule.item_other_project").into(),
        Rule::InputOtherProject => t!("rule.input_other_project").into(),
        Rule::SubOtherProject => t!("rule.sub_other_project").into(),
        Rule::SubNotOfItem => t!("rule.sub_not_of_item").into(),
        Rule::ReadOnly => t!("rule.read_only").into(),
        Rule::Gone(thing) => t!(gone_key(*thing)).into(),
        Rule::Changed(thing) => t!(changed_key(*thing)).into(),
        Rule::CatalogChangedDuringImport => t!("rule.catalog_changed_during_import").into(),
        Rule::CatalogChangedDuringReplace => t!("rule.catalog_changed_during_replace").into(),
        Rule::MessageNotSaved => t!("rule.message_not_saved").into(),
        Rule::NoRoomFor { last, number } => t!("rule.no_room_for", last = last, number = number).into(),
        Rule::CodeGap(next) => t!("rule.code_gap", next = metra_datos::format::display_code(next)).into(),
        Rule::NoParentTitle { parent, code } => t!("rule.no_parent_title", parent = parent, code = code).into(),
        Rule::PickParentTitle => t!("rule.pick_parent_title").into(),
        Rule::LevelFull => t!("rule.level_full").into(),
        Rule::TitleInsideItself => t!("rule.title_inside_itself").into(),
        Rule::SameLevel => t!("rule.same_level").into(),
        Rule::SubitemHasCode => t!("rule.subitem_has_code").into(),
        Rule::NotASubitem => t!("rule.not_a_subitem").into(),
        Rule::SubitemExists => t!("rule.subitem_exists").into(),
        Rule::CodeMustStartWithParent => t!("rule.code_must_start_with_parent").into(),
        Rule::OnlyTitlesContain => t!("rule.only_titles_contain").into(),
        Rule::TitleNoAcu => t!("rule.title_no_acu").into(),
        Rule::TitleNoMeasurements => t!("rule.title_no_measurements").into(),
        Rule::MeasuredByRows => t!("rule.measured_by_rows").into(),
        Rule::MeasuredAsSteel => t!("rule.measured_as_steel").into(),
        Rule::BarWithoutWeight => t!("rule.bar_without_weight").into(),
        Rule::TitleNoYield => t!("rule.title_no_yield").into(),
        Rule::TitleAsSub => t!("rule.title_as_sub").into(),
        Rule::SelfSub => t!("rule.self_sub").into(),
        Rule::SubMustBeItem => t!("rule.sub_must_be_item").into(),
        Rule::Cycle(item) => t!("rule.cycle", item = item).into(),
        Rule::UsedAsSub(item) => t!("rule.used_as_sub", item = item).into(),
        Rule::CycleCopy { item, uses } => t!("rule.cycle_copy", item = item, uses = uses).into(),
        Rule::SubInAcu => t!("rule.sub_in_acu").into(),
        Rule::InputInAcu => t!("rule.input_in_acu").into(),
        Rule::PickInputType => t!("rule.pick_input_type").into(),
        Rule::InputExists => t!("rule.input_exists").into(),
        Rule::InputNameTaken => t!("rule.input_name_taken").into(),
        Rule::InputInUse => t!("rule.input_in_use").into(),
        Rule::CatalogTaken => t!("rule.catalog_taken").into(),
        Rule::ReplaceSame => t!("rule.replace_same").into(),
        Rule::NotReplaceable => t!("rule.not_replaceable").into(),
        Rule::SameInputMerge => t!("rule.same_input_merge").into(),
        Rule::NoInputsToIndex => t!("rule.no_inputs_to_index").into(),
        Rule::NewInput(name) => t!("rule.new_input", name = name).into(),
        Rule::PickOtherItem => t!("rule.pick_other_item").into(),
        Rule::CopySameProject => t!("rule.copy_same_project").into(),
        Rule::SourceHasNoOverheads => t!("rule.source_has_no_overheads").into(),
        Rule::NothingToMove => t!("rule.nothing_to_move").into(),
        Rule::NotAType(text) => t!("rule.not_a_type", text = text).into(),
        Rule::ItemRepeated(code) => t!("rule.item_repeated", code = code).into(),
        Rule::ImportCodesMismatch { missing, extra } if missing.is_empty() => t!("rule.import_extra", extra = extra).into(),
        Rule::ImportCodesMismatch { missing, extra } if extra.is_empty() => t!("rule.import_missing", missing = missing).into(),
        Rule::ImportCodesMismatch { missing, extra } => t!("rule.import_codes_mismatch", missing = missing, extra = extra).into(),
        Rule::InputRepeated(name) => t!("rule.input_repeated", name = name).into(),
        Rule::KindChanged { code, stored, file } => t!("rule.kind_changed", code = code, stored = level_in_words(*stored), file = level_in_words(*file)).into(),
        Rule::NoContainer { code, parent } => t!("rule.no_container", code = code, parent = parent).into(),
        Rule::TitleWithQuantity(code) => t!("rule.title_with_quantity", code = code).into(),
        Rule::EmptyFile => t!("rule.empty_file").into(),
        Rule::NotProjectFile => t!("rule.not_project_file").into(),
        Rule::ProjectFileBroken => t!("rule.project_file_broken").into(),
        Rule::ProjectFileInconsistent(what) => t!("rule.project_file_inconsistent", what = what).into(),
        Rule::NoRows => t!("rule.no_rows").into(),
        Rule::ExcelRead(detail) => t!("rule.excel_read", detail = detail).into(),
        Rule::ExcelNoSheets => t!("rule.excel_no_sheets").into(),
        Rule::ExcelWrite(detail) => t!("rule.excel_write", detail = detail).into(),
        Rule::ServerInfo => t!("rule.server_info").into(),
        Rule::Project(error) => match error {
            DomainError::EmptyName => rule_in_words(&Rule::Empty(Field::ProjectName)),
            DomainError::NameTooLong { max } => rule_in_words(&Rule::TooLong { field: Field::ProjectName, max: *max }),
            DomainError::BadDate => t!("rule.domain_bad_date").into(),
            DomainError::TermDays { max } => t!("rule.domain_term_days", max = max).into(),
            DomainError::DateOrder => t!("rule.domain_date_order").into(),
        },
        Rule::NoWorkdays => t!("rule.no_workdays").into(),
        Rule::ScheduleDate(text) => t!("rule.schedule_date", text = text).into(),
        Rule::BadLink(text) => t!("rule.bad_link", text = text).into(),
        Rule::LinkTarget(code) => t!("rule.link_target", code = code).into(),
        Rule::ScheduleCycle(code) => t!("rule.schedule_cycle", code = code).into(),
        Rule::TaskDays { max } => t!("rule.task_days", max = max).into(),
        Rule::Crews { max } => t!("rule.crews", max = max).into(),
        Rule::Progress => t!("rule.progress").into(),
    }
}

/// What a field is called in a sentence, with its article.
fn field_in_words(field: Field) -> String {
    t!(match field {
        Field::Description => "rule.field_description",
        Field::InputName => "rule.field_input_name",
        Field::Unit => "rule.field_unit",
        Field::Specs => "rule.field_specs",
        Field::TemplateName => "rule.field_template_name",
        Field::LineName => "rule.field_line_name",
        Field::Formula => "rule.field_formula",
        Field::ProjectName => "rule.field_project_name",
        Field::IndexName => "rule.field_index_name",
        Field::BarName => "rule.field_bar_name",
        Field::Namespace => "rule.field_namespace",
        Field::Database => "rule.field_database",
    })
    .into()
}

fn level_in_words(level: Level) -> String {
    match level {
        Level::Title => t!("rule.level_title").into(),
        Level::Item => t!("rule.level_item").into(),
    }
}

/// The message of something gone (the view must be refreshed).
fn gone_key(thing: Thing) -> &'static str {
    match thing {
        Thing::Template => "rule.gone_template",
        Thing::FooterLine => "rule.gone_footer_line",
        Thing::FooterLines => "rule.gone_footer_lines",
        Thing::OverheadRow => "rule.gone_overhead_row",
        Thing::Input => "rule.gone_input",
        Thing::Item => "rule.gone_item",
        Thing::Project => "rule.gone_project",
        Thing::Bar => "rule.gone_bar",
        Thing::Unit => "rule.gone_unit",
        Thing::Index => "rule.gone_index",
    }
}

/// The message of something edited in another session.
fn changed_key(edited: Edited) -> &'static str {
    match edited {
        Edited::Measurements => "rule.changed_measurements",
        Edited::Steel => "rule.changed_steel",
        Edited::OverheadRows => "rule.changed_overhead_rows",
    }
}

/// What a field is called on screen; the schema's own name otherwise.
fn field_label(field: Option<&str>) -> String {
    let key = match field {
        None => "db.a_field",
        Some("name" | "item") => "db.field_name",
        Some("code") => "db.field_code",
        Some("unit") => "db.field_unit",
        Some("price") => "db.field_price",
        Some("quantity") => "db.field_quantity",
        Some("crew") => "db.field_crew",
        Some("waste") => "db.field_waste",
        Some("productivity") => "db.field_productivity",
        Some("hours_per_day") => "db.field_hours",
        Some("start_date") => "db.field_start",
        Some("end_date") => "db.field_end",
        Some(other) => return other.to_owned(),
    };
    t!(key).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_answers_are_said_in_the_chosen_language() {
        assert_eq!(in_words(&Said::read("The session has expired")), t!("db.session_expired"));
        let repeated = in_words(&Said::read("UNIQUE constraint failed: projects.name"));
        assert_eq!(repeated, t!("db.repeated_project"));
        let field = in_words(&Said::read("NOT NULL constraint failed: project_input.price"));
        assert_eq!(field, t!("db.bad_format", field = t!("db.field_price")));
        assert!(!SessionError::from("propio").expired());
        assert_eq!(SessionError::from("propio").to_string(), "propio");
    }

    #[test]
    fn rules_are_said_with_their_data() {
        assert_eq!(rule_in_words(&Rule::ItemOtherProject), t!("rule.item_other_project"));
        assert_eq!(rule_in_words(&Rule::Gone(Thing::Project)), t!("rule.gone_project"));
        assert_eq!(rule_in_words(&Rule::Changed(Edited::Steel)), t!("rule.changed_steel"));
        let row = rule_in_words(&Rule::TooLong { field: Field::Unit, max: 32 }.at_row(4));
        assert_eq!(row, t!("rule.at_row", row = 4, problem = t!("rule.too_long", field = t!("rule.field_unit"), max = 32)));
        assert_eq!(rule_in_words(&Rule::Cycle("Muro".into())), t!("rule.cycle", item = "Muro"),);
        let refused = SessionError::from(Rule::AcuOwnership).to_string();
        assert_eq!(refused, t!("rule.acu_ownership"));
    }

    #[test]
    fn a_query_refusal_is_said_as_its_rule() {
        let said = Said::read("rule:input_in_use");
        assert_eq!(in_words(&said), t!("rule.input_in_use"));
        assert_eq!(in_words(&Said::read("something new")), t!("db.other", detail = "something new"));
        assert_eq!(explain(&DbError::NoConfig), t!("db.no_config"));
    }
}
