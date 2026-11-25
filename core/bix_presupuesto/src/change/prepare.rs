//! `BudgetRepository::prepare`: each `BudgetChange` validated and turned into its query.

use super::validate::*;
use super::*;

/// Room left between the positions of new gastos generales and pie lines: an insert takes the
/// middle of a gap and writes nothing else (`save_overhead.surql`, `save_footer.surql`).
const POSITION_GAP: i64 = 1024;

impl BudgetRepository {
    /// Validates a change and builds its query, ready to send.
    pub(crate) async fn prepare(&self, change: BudgetChange) -> Result<Pending<'_>, DbError> {
        let query = match change {
            BudgetChange::Import { rows, mode } => return self.prepare_import(rows, mode).await,
            BudgetChange::CreateInput { name, unit, kind, price, index } => {
                input_text(&name, &unit)?;
                nonnegative(price)?;
                check_id(Some(&kind), "input_type")?;
                if InputType::is_subitem(&kind) {
                    return Err(Rule::WrongType.into());
                }
                let index = checked_index(index.as_deref())?;
                self.transaction(concat!(include_str!("../queries/catalog_input_lookup.surql"), include_str!("../queries/create_input.surql")))
                    .bind(("name", name.trim().to_owned()))
                    .bind(("unit", unit.trim().to_owned()))
                    .bind(("kind", kind))
                    .bind(("price", price))
                    .bind(("index", index))
            }
            BudgetChange::SetInputIndices(rows) => {
                if rows.is_empty() {
                    return Err(Rule::NoInputsToIndex.into());
                }
                let mut checked = Vec::with_capacity(rows.len());
                for row in rows {
                    check_id(Some(&row.input), "project_input")?;
                    checked.push(InputIndex { index: checked_index(row.index.as_deref())?, input: row.input });
                }
                self.transaction(include_str!("../queries/set_input_indices.surql")).bind(("rows", checked))
            }
            BudgetChange::AddAcu { item, input, kind, name, unit, price, quantity, crew, waste, index } => {
                if input.is_none() {
                    input_text(&name, &unit)?;
                }
                all_nonnegative([price, quantity, crew, waste])?;
                check_id(Some(&item), "project_item")?;
                check_id(input.as_ref(), "project_input")?;
                check_id(Some(&kind), "input_type")?;
                if InputType::is_subitem(&kind) {
                    return Err(Rule::WrongType.into());
                }
                let index = checked_index(index.as_deref())?;
                self.transaction(concat!(include_str!("../queries/catalog_input_lookup.surql"), include_str!("../queries/add_acu.surql")))
                    .bind(("item", item))
                    .bind(("input", input))
                    .bind(("kind", kind))
                    .bind(("name", name.trim().to_owned()))
                    .bind(("unit", unit.trim().to_owned()))
                    .bind(("price", price))
                    .bind(("quantity", quantity))
                    .bind(("crew", crew))
                    .bind(("waste", waste))
                    .bind(("index", index))
            }
            BudgetChange::SaveYield { item, productivity, hours } => {
                positive_yield(productivity)?;
                if !(hours > 0. && hours <= 24.) {
                    return Err(Rule::HoursPerDay.into());
                }
                check_id(Some(&item), "project_item")?;
                self.transaction(include_str!("../queries/save_yield.surql")).bind(("id", item)).bind(("productivity", productivity)).bind(("hours", hours))
            }
            BudgetChange::SaveItem { id, parent, kind, code, name, unit, productivity } => {
                item_text(&name, &unit)?;
                positive_yield(productivity)?;
                let code = code.map(|code| code.trim().to_owned());
                if let Some(bad) = code.as_deref().filter(|code| !valid_code(code)) {
                    return Err(Rule::BadCode(bad.to_owned()).into());
                }
                check_id(id.as_ref(), "project_item")?;
                check_id(parent.as_ref(), "project_item")?;
                let body = if kind == ItemKind::Subitem {
                    if code.is_some() || parent.is_some() {
                        return Err(Rule::SubitemHasCode.into());
                    }
                    concat!(include_str!("../queries/catalog_item_lookup.surql"), include_str!("../queries/save_subitem.surql"))
                } else {
                    concat!(
                        include_str!("../queries/catalog_item_lookup.surql"),
                        include_str!("../queries/save_item.surql"),
                        include_str!("../queries/close_gap.surql"),
                        include_str!("../queries/place_item.surql"),
                    )
                };
                self.transaction(body)
                    .bind(("id", id))
                    .bind(("new_id", None::<RecordId>))
                    .bind(("parent_item", parent))
                    .bind(("kind", kind.as_str().to_owned()))
                    .bind(("code", code))
                    .bind(("name", name.trim().to_owned()))
                    .bind(("unit", optional(&unit)))
                    .bind(("productivity", productivity))
            }
            BudgetChange::DeleteItem(id) => {
                check_id(Some(&id), "project_item")?;
                self.transaction(concat!(include_str!("../queries/delete_item.surql"), include_str!("../queries/release_inputs.surql"), include_str!("../queries/close_gap.surql"))).bind(("id", id))
            }
            BudgetChange::SwapItems { first, second, temp } => {
                check_id(Some(&first), "project_item")?;
                check_id(Some(&second), "project_item")?;
                if !valid_code(&temp) {
                    return Err(Rule::TempCode.into());
                }
                self.transaction(include_str!("../queries/swap_items.surql")).bind(("first", first)).bind(("second", second)).bind(("temp", temp))
            }
            BudgetChange::MergeInputs(merges) => {
                for merge in &merges {
                    check_id(Some(&merge.keep), "project_input")?;
                    check_id(Some(&merge.drop), "project_input")?;
                    if merge.keep == merge.drop {
                        return Err(Rule::SameInputMerge.into());
                    }
                }
                self.transaction(include_str!("../queries/merge_inputs.surql")).bind(("merges", merges))
            }
            BudgetChange::Measurements { item, rows, expected } => {
                check_id(Some(&item), "project_item")?;
                let mut total = 0.;
                for row in &rows {
                    row.validate()?;
                    total += row.total();
                }
                nonnegative(total)?;
                self.transaction(include_str!("../queries/measurements.surql")).bind(("id", item)).bind(("rows", rows)).bind(("expected", expected)).bind(("total", total))
            }
            BudgetChange::Steel { item, rows, expected } => {
                check_id(Some(&item), "project_item")?;
                for row in &rows {
                    within(&row.description, Field::Description, 255)?;
                    required(&row.bar, Field::BarName, 32)?;
                    row.validate()?;
                }
                let total = crate::metrados::steel::kilos(&rows);
                nonnegative(total)?;
                self.transaction(include_str!("../queries/steel.surql")).bind(("id", item)).bind(("rows", rows)).bind(("expected", expected)).bind(("total", total))
            }
            BudgetChange::SaveBar { id, name, diameter, weight, hook, splice } => {
                check_id(id.as_ref(), "steel_bar")?;
                bar_fields(&name, diameter, weight, hook, splice)?;
                self.transaction(SAVE_BAR).bind(("id", id)).bind(("name", name.trim().to_owned())).bind(("diameter", diameter)).bind(("weight", weight)).bind(("hook", hook)).bind(("splice", splice))
            }
            BudgetChange::DeleteBar(bar) => {
                check_id(Some(&bar), "steel_bar")?;
                self.transaction("DELETE $bar;").bind(("bar", bar))
            }
            BudgetChange::SaveInput { id, name, unit, price } => {
                input_text(&name, &unit)?;
                nonnegative(price)?;
                check_id(Some(&id), "project_input")?;
                self.transaction(concat!(include_str!("../queries/catalog_input_lookup.surql"), include_str!("../queries/save_input.surql")))
                    .bind(("id", id))
                    .bind(("name", name.trim().to_owned()))
                    .bind(("unit", unit.trim().to_owned()))
                    .bind(("price", price))
            }
            BudgetChange::SaveSpecs { item, text } => {
                within(&text, Field::Specs, 20_000)?;
                check_id(Some(&item), "project_item")?;
                self.transaction(include_str!("../queries/save_specs.surql")).bind(("id", item)).bind(("text", optional(&text)))
            }
            BudgetChange::DeleteInput(id) => {
                check_id(Some(&id), "project_input")?;
                self.transaction(include_str!("../queries/delete_input.surql")).bind(("id", id))
            }
            BudgetChange::DeleteInputs(ids) => {
                for id in &ids {
                    check_id(Some(id), "project_input")?;
                }
                self.transaction(concat!(include_str!("../queries/delete_inputs.surql"), include_str!("../queries/release_inputs.surql"))).bind(("ids", ids))
            }
            BudgetChange::SetInputType { id, kind } => {
                check_id(Some(&id), "project_input")?;
                check_id(Some(&kind), "input_type")?;
                if InputType::is_subitem(&kind) {
                    return Err(Rule::WrongType.into());
                }
                self.transaction(include_str!("../queries/retype_input.surql")).bind(("id", id)).bind(("kind", kind))
            }
            BudgetChange::DeleteUnusedInputs => self.transaction(concat!(
                "LET $freed = SELECT VALUE id FROM project_input WHERE project = $project;
",
                include_str!("../queries/release_inputs.surql")
            )),
            BudgetChange::SaveAcu { id, item, input, quantity, crew, waste } => {
                all_nonnegative([quantity, crew, waste])?;
                check_id(id.as_ref(), "project_acu")?;
                check_id(Some(&item), "project_item")?;
                check_id(Some(&input), "project_input")?;
                self.transaction(include_str!("../queries/save_acu.surql"))
                    .bind(("id", id))
                    .bind(("item", item))
                    .bind(("input", input))
                    .bind(("quantity", quantity))
                    .bind(("crew", crew))
                    .bind(("waste", waste))
            }
            BudgetChange::DeleteAcu(id) => {
                check_id(Some(&id), "project_acu")?;
                self.transaction(concat!(include_str!("../queries/delete_acu.surql"), include_str!("../queries/release_inputs.surql"))).bind(("id", id))
            }
            BudgetChange::CopyAcu { item, source } => {
                check_id(Some(&item), "project_item")?;
                check_id(Some(&source), "project_item")?;
                self.transaction(concat!(include_str!("../queries/copy_acu.surql"), include_str!("../queries/copy_into.surql"))).bind(("item", item)).bind(("source", source))
            }
            BudgetChange::PasteItem { source, into, parts } => {
                check_id(Some(&source), "project_item")?;
                let query = match into {
                    Paste::Over(item) => {
                        check_id(Some(&item), "project_item")?;
                        self.transaction(concat!(include_str!("../queries/paste_item.surql"), include_str!("../queries/copy_into.surql"), include_str!("../queries/release_inputs.surql")))
                            .bind(("over", item))
                    }
                    // What is copied is read first; the new row is made as a typed row would be,
                    // then filled, with what a title holds under it.
                    Paste::New { key, parent, code, kind, name, unit } => {
                        check_id(parent.as_ref(), "project_item")?;
                        if kind == ItemKind::Subitem {
                            return Err(Rule::SubitemHasCode.into());
                        }
                        if !valid_code(&code) {
                            return Err(Rule::BadCode(code).into());
                        }
                        self.transaction(concat!(
                            include_str!("../queries/paste_read.surql"),
                            include_str!("../queries/catalog_item_lookup.surql"),
                            include_str!("../queries/save_item.surql"),
                            include_str!("../queries/close_gap.surql"),
                            include_str!("../queries/place_item.surql"),
                            include_str!("../queries/paste_new.surql"),
                        ))
                        .bind(("id", None::<RecordId>))
                        .bind(("new_id", pasted_id(&key, "")))
                        .bind(("paste_key", key))
                        .bind(("parent_item", parent))
                        .bind(("kind", kind.as_str().to_owned()))
                        .bind(("code", Some(code)))
                        .bind(("name", name.trim().to_owned()))
                        .bind(("unit", optional(&unit)))
                        .bind(("productivity", 1.))
                    }
                };
                query.bind(("source", source)).bind(("acu", parts.acu)).bind(("takeoff", parts.takeoff)).bind(("specs", parts.specs))
            }
            BudgetChange::AddSub { item, sub, source, name, unit, quantity, waste } => {
                if sub.is_none() {
                    required(&name, Field::Description, 255)?;
                }
                within(&unit, Field::Unit, 32)?;
                all_nonnegative([quantity, waste])?;
                check_id(Some(&item), "project_item")?;
                check_id(sub.as_ref(), "project_item")?;
                if source.as_ref().is_some_and(|id| !matches!(id.table.as_str(), "project_item" | "item")) {
                    return Err(Rule::WrongType.into());
                }
                self.transaction(concat!(
                    include_str!("../queries/catalog_item_lookup.surql"),
                    include_str!("../queries/add_sub.surql"),
                    include_str!("../queries/copy_into.surql"),
                    include_str!("../queries/add_sub_relate.surql")
                ))
                .bind(("item", item))
                .bind(("sub", sub))
                .bind(("source", source))
                .bind(("name", name.trim().to_owned()))
                .bind(("unit", optional(&unit)))
                .bind(("quantity", quantity))
                .bind(("waste", waste))
            }
            BudgetChange::CreateSub { name, unit, source } => {
                item_text(&name, &unit)?;
                if source.as_ref().is_some_and(|id| !matches!(id.table.as_str(), "project_item" | "item")) {
                    return Err(Rule::WrongType.into());
                }
                self.transaction(concat!(include_str!("../queries/catalog_item_lookup.surql"), include_str!("../queries/create_sub.surql"), include_str!("../queries/copy_into.surql")))
                    .bind(("source", source))
                    .bind(("name", name.trim().to_owned()))
                    // No unit is NONE, as every other partida and subpartida keeps it.
                    .bind(("unit", optional(&unit)))
            }
            BudgetChange::SaveSub { id, item, quantity, waste } => {
                all_nonnegative([quantity, waste])?;
                check_id(Some(&id), "project_sub")?;
                check_id(Some(&item), "project_item")?;
                self.transaction(include_str!("../queries/save_sub.surql")).bind(("id", id)).bind(("item", item)).bind(("quantity", quantity)).bind(("waste", waste))
            }
            BudgetChange::DeleteSub(id) => {
                check_id(Some(&id), "project_sub")?;
                self.transaction(concat!(include_str!("../queries/delete_sub.surql"), include_str!("../queries/release_inputs.surql"))).bind(("id", id))
            }
            BudgetChange::SaveOverhead { id, section, at, kind, name, unit, quantity, months, share, price } => {
                item_text(&name, &unit)?;
                all_nonnegative([quantity, share, price].into_iter().chain(months))?;
                if share > 100. {
                    return Err(Rule::Share.into());
                }
                if months.is_some_and(|months| months > 1200.) {
                    return Err(Rule::Months.into());
                }
                position(at)?;
                check_id(id.as_ref(), "project_overhead")?;
                // A heading has only its name: its amount is what it holds.
                let heading = kind.is_heading();
                self.transaction(include_str!("../queries/save_overhead.surql"))
                    .bind(("gap", POSITION_GAP))
                    .bind(("id", id))
                    .bind(("section", section.as_str()))
                    .bind(("at", at))
                    .bind(("kind", kind.as_str()))
                    .bind(("name", name.trim().to_owned()))
                    .bind(("unit", optional(&unit).filter(|_| !heading)))
                    .bind(("quantity", if heading { 0. } else { quantity }))
                    .bind(("months", months.filter(|_| !heading)))
                    .bind(("share", if heading { 100. } else { share }))
                    .bind(("price", if heading { 0. } else { price }))
            }
            BudgetChange::DeleteOverheads(ids) => {
                for id in &ids {
                    check_id(Some(id), "project_overhead")?;
                }
                self.transaction(include_str!("../queries/delete_overheads.surql")).bind(("ids", ids))
            }
            BudgetChange::MoveOverheads(places) => {
                if places.is_empty() {
                    return Err(Rule::NothingToMove.into());
                }
                for place in &places {
                    check_id(Some(&place.id), "project_overhead")?;
                    nonnegative(place.position as f64)?;
                }
                self.transaction(include_str!("../queries/move_overheads.surql")).bind(("places", places))
            }
            BudgetChange::SaveFooter { id, at, alias, name, method, value, formula, highlight, index } => {
                let alias = normalize_alias(&alias)?;
                let index = checked_index(index.as_deref())?;
                required(&name, Field::LineName, 120)?;
                if !value.is_finite() {
                    return Err(Rule::NotNumber.into());
                }
                let formula = if method.uses_formula() { formula.trim().to_owned() } else { String::new() };
                if method == FooterMethod::Formula || !formula.is_empty() {
                    check_formula(&formula)?;
                }
                position(at)?;
                check_id(id.as_ref(), "project_footer")?;
                self.transaction(include_str!("../queries/save_footer.surql"))
                    .bind(("gap", POSITION_GAP))
                    .bind(("id", id))
                    .bind(("at", at))
                    .bind(("alias", alias))
                    .bind(("name", name.trim().to_owned()))
                    .bind(("method", method.as_str()))
                    .bind(("value", if method.uses_value() { value } else { 0. }))
                    .bind(("formula", formula))
                    .bind(("highlight", highlight))
                    .bind(("index", index))
            }
            BudgetChange::DeleteFooters(ids) => {
                for id in &ids {
                    check_id(Some(id), "project_footer")?;
                }
                self.transaction(include_str!("../queries/delete_footers.surql")).bind(("ids", ids))
            }
            BudgetChange::SwapFooter { first, second } => {
                check_id(Some(&first), "project_footer")?;
                check_id(Some(&second), "project_footer")?;
                self.transaction(include_str!("../queries/swap_footer.surql")).bind(("first", first)).bind(("second", second))
            }
            BudgetChange::SaveFooterTemplate { name } => self.transaction(include_str!("../queries/save_footer_template.surql")).bind(("name", template_name(&name)?)),
            BudgetChange::RenameFooterTemplate { template, name } => {
                check_id(Some(&template), "footer_template")?;
                self.transaction(include_str!("../queries/rename_footer_template.surql")).bind(("template", template)).bind(("name", template_name(&name)?))
            }
            BudgetChange::CopyOverheads { from, replace } => {
                check_id(Some(&from), "projects")?;
                self.transaction(include_str!("../queries/copy_overheads.surql")).bind(("gap", POSITION_GAP)).bind(("from", from)).bind(("replace", replace))
            }
            BudgetChange::SaveOverheadTemplate { name } => self.transaction(include_str!("../queries/save_overhead_template.surql")).bind(("name", template_name(&name)?)),
            BudgetChange::RenameOverheadTemplate { template, name } => {
                check_id(Some(&template), "overhead_template")?;
                self.transaction(include_str!("../queries/rename_overhead_template.surql")).bind(("template", template)).bind(("name", template_name(&name)?))
            }
            BudgetChange::ApplyOverheadTemplate { template, replace } => {
                check_id(Some(&template), "overhead_template")?;
                self.transaction(include_str!("../queries/apply_overhead_template.surql")).bind(("gap", POSITION_GAP)).bind(("template", template)).bind(("replace", replace))
            }
            BudgetChange::DeleteOverheadTemplate(template) => {
                check_id(Some(&template), "overhead_template")?;
                self.transaction("DELETE $template;").bind(("template", template))
            }
            BudgetChange::ApplyFooterTemplate { template, replace } => {
                check_id(Some(&template), "footer_template")?;
                self.transaction(include_str!("../queries/apply_footer_template.surql")).bind(("gap", POSITION_GAP)).bind(("template", template)).bind(("replace", replace))
            }
            BudgetChange::DeleteFooterTemplate(template) => {
                check_id(Some(&template), "footer_template")?;
                self.transaction("DELETE $template;").bind(("template", template))
            }
        };
        Ok(query)
    }
}
