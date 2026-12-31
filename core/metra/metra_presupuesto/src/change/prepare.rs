//! `apply_change`: validates and executes each `BudgetChange` inside a Turso/SQLite transaction.

use metra_comun::{
    DbError, RecordId, Uuid,
    db::Conn,
    rule::{Edited, Field, Rule, Thing},
    texto,
};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};

use super::{helpers::*, validate::*, *};

/// Room left between the positions of new gastos generales and pie lines: an insert takes the
/// middle of a gap and writes nothing else.
const POSITION_GAP: i64 = 1024;

/// Creates (`id` none) or updates a steel bar of the catalog. Shared by the budget's bars
/// catalog and the catalogs screen.
pub async fn save_bar(
    conn: &Conn,
    id: Option<&RecordId>,
    name: &str,
    diameter: f64,
    weight: f64,
    hook: f64,
    splice: f64,
) -> Result<(), DbError> {
    check_id(id, "steel_bar")?;
    bar_fields(name, diameter, weight, hook, splice)?;
    let clean = name.trim();
    if let Some(bar_id) = id {
        if !conn.sql("SELECT 1 FROM steel_bar WHERE id = :id").bind("id", bar_id).exists().await? {
            return Err(Rule::Gone(Thing::Bar).into());
        }
        conn.sql("UPDATE steel_bar SET name = :name, diameter = :diameter, weight = :weight, hook = :hook, splice = :splice WHERE id = :id")
            .bind("name", clean)
            .bind("diameter", diameter)
            .bind("weight", weight)
            .bind("hook", hook)
            .bind("splice", splice)
            .bind("id", bar_id)
            .run()
            .await?;
    } else {
        let new_id = RecordId::new("steel_bar", Uuid::new_v4());
        conn.sql("INSERT INTO steel_bar(id, name, diameter, weight, hook, splice) VALUES (:id, :name, :diameter, :weight, :hook, :splice)")
            .bind("id", &new_id)
            .bind("name", clean)
            .bind("diameter", diameter)
            .bind("weight", weight)
            .bind("hook", hook)
            .bind("splice", splice)
            .run()
            .await?;
    }
    Ok(())
}

/// Validates and applies one `BudgetChange` to `project` inside a transaction (checking that
/// `project` still exists).
pub async fn apply_change(conn: &Conn, project: &RecordId, change: BudgetChange) -> Result<(), DbError> {
    match change {
        BudgetChange::Import { rows, mode } => {
            crate::reportes::import::apply_import(conn, project, rows, mode).await
        }
        BudgetChange::CreateInput { name, unit, kind, price, index } => {
            input_text(&name, &unit)?;
            nonnegative(price)?;
            check_id(Some(&kind), "input_type")?;
            if InputType::is_subitem(&kind) {
                return Err(Rule::WrongType.into());
            }
            let index = checked_index(index.as_deref())?;
            let clean_name = name.trim().to_owned();
            let clean_unit = unit.trim().to_owned();
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                check_input_type(conn, &kind).await?;
                if find_project_input_by_name(conn, project, &clean_name, None).await?.is_some() {
                    return Err(Rule::InputExists.into());
                }
                let cat_id = catalog_input(conn, &clean_name, &clean_unit, &kind).await?;
                let pi_id = RecordId::new("project_input", Uuid::new_v4());
                conn.sql("INSERT INTO project_input(id, project, input, price) VALUES (:id, :project, :input, :price)")
                    .bind("id", &pi_id)
                    .bind("project", project)
                    .bind("input", &cat_id)
                    .bind("price", price)
                    .run()
                    .await?;
                if let Some(ref iu) = index {
                    conn.sql("UPDATE input SET iu = :iu WHERE id = :id").bind("iu", iu).bind("id", &cat_id).run().await?;
                }
                Ok(())
            })
            .await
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
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                for row in &checked {
                    let cat: Option<RecordId> = conn
                        .sql("SELECT input FROM project_input WHERE id = :id AND project = :project")
                        .bind("id", &row.input)
                        .bind("project", project)
                        .one()
                        .await?;
                    let Some(cat) = cat else {
                        return Err(Rule::Gone(Thing::Input).into());
                    };
                    conn.sql("UPDATE input SET iu = :iu WHERE id = :id").bind("iu", &row.index).bind("id", &cat).run().await?;
                }
                Ok(())
            })
            .await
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
            let clean_name = name.trim().to_owned();
            let clean_unit = unit.trim().to_owned();
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let item_row: Option<(RecordId, String)> = conn
                    .sql("SELECT project, kind FROM project_item WHERE id = :id")
                    .bind("id", &item)
                    .one()
                    .await?;
                match item_row {
                    Some((p, _)) if p != *project => return Err(Rule::ItemOtherProject.into()),
                    None => return Err(Rule::ItemOtherProject.into()),
                    Some((_, k)) if k == "title" => return Err(Rule::TitleNoAcu.into()),
                    Some(_) => {}
                }
                let linked = if let Some(ref inp) = input {
                    let ok = conn
                        .sql("SELECT 1 FROM project_input WHERE id = :id AND project = :project")
                        .bind("id", inp)
                        .bind("project", project)
                        .exists()
                        .await?;
                    if !ok {
                        return Err(Rule::InputOtherProject.into());
                    }
                    Some(inp.clone())
                } else {
                    find_project_input_by_name(conn, project, &clean_name, None).await?
                };
                if let Some(ref inp) = linked {
                    let dup = conn
                        .sql("SELECT 1 FROM project_acu WHERE src = :item AND dst = :inp LIMIT 1")
                        .bind("item", &item)
                        .bind("inp", inp)
                        .exists()
                        .await?;
                    if dup {
                        return Err(Rule::InputInAcu.into());
                    }
                }
                let project_input = if let Some(inp) = linked {
                    inp
                } else {
                    check_input_type(conn, &kind).await?;
                    let cat_id = catalog_input(conn, &clean_name, &clean_unit, &kind).await?;
                    let pi_id = RecordId::new("project_input", Uuid::new_v4());
                    conn.sql("INSERT INTO project_input(id, project, input, price) VALUES (:id, :project, :input, :price)")
                        .bind("id", &pi_id)
                        .bind("project", project)
                        .bind("input", &cat_id)
                        .bind("price", price)
                        .run()
                        .await?;
                    pi_id
                };
                let acu_id = RecordId::new("project_acu", Uuid::new_v4());
                conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity, crew_size, waste) VALUES (:id, :src, :dst, :project, :quantity, :crew, :waste)")
                    .bind("id", &acu_id)
                    .bind("src", &item)
                    .bind("dst", &project_input)
                    .bind("project", project)
                    .bind("quantity", quantity)
                    .bind("crew", crew)
                    .bind("waste", waste)
                    .run()
                    .await?;
                if let Some(ref iu) = index
                    && let Some(cat_id) = conn
                        .sql("SELECT input FROM project_input WHERE id = :id")
                        .bind("id", &project_input)
                        .one::<RecordId>()
                        .await?
                {
                    conn.sql("UPDATE input SET iu = :iu WHERE id = :id").bind("iu", iu).bind("id", &cat_id).run().await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::SaveYield { item, productivity, hours } => {
            positive_yield(productivity)?;
            if !(hours > 0. && hours <= 24.) {
                return Err(Rule::HoursPerDay.into());
            }
            check_id(Some(&item), "project_item")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let row: Option<(RecordId, String)> = conn
                    .sql("SELECT project, kind FROM project_item WHERE id = :id")
                    .bind("id", &item)
                    .one()
                    .await?;
                match row {
                    Some((p, _)) if p != *project => return Err(Rule::ItemOtherProject.into()),
                    None => return Err(Rule::ItemOtherProject.into()),
                    Some((_, k)) if k == "title" => return Err(Rule::TitleNoYield.into()),
                    Some(_) => {}
                }
                conn.sql("UPDATE project_item SET productivity = :prod, hours_per_day = :hours WHERE id = :id")
                    .bind("prod", productivity)
                    .bind("hours", hours)
                    .bind("id", &item)
                    .run()
                    .await?;
                Ok(())
            })
            .await
        }
        BudgetChange::SaveItem { id, parent, kind, code, name, unit, productivity } => {
            item_text(&name, &unit)?;
            positive_yield(productivity)?;
            let code = code.map(|c| c.trim().to_owned());
            if let Some(bad) = code.as_deref().filter(|c| !valid_code(c)) {
                return Err(Rule::BadCode(bad.to_owned()).into());
            }
            check_id(id.as_ref(), "project_item")?;
            check_id(parent.as_ref(), "project_item")?;
            let clean_name = name.trim().to_owned();
            let clean_unit = optional(&unit);
            if kind == ItemKind::Subitem {
                if code.is_some() || parent.is_some() {
                    return Err(Rule::SubitemHasCode.into());
                }
                conn.tx(async |conn| {
                    check_project(conn, project).await?;
                    let key = texto::key(&clean_name);
                    if let Some(ref item_id) = id {
                        let row: Option<(RecordId, String)> = conn
                            .sql("SELECT project, kind FROM project_item WHERE id = :id")
                            .bind("id", item_id)
                            .one()
                            .await?;
                        match row {
                            Some((p, _)) if p != *project => return Err(Rule::ItemOtherProject.into()),
                            None => return Err(Rule::ItemOtherProject.into()),
                            Some((_, k)) if k != "subitem" => return Err(Rule::NotASubitem.into()),
                            Some(_) => {}
                        }
                        let catalog = catalog_of(conn, item_id, &clean_name, clean_unit.as_deref()).await?;
                        conn.sql("UPDATE project_item SET item = :name, key = :key, unit = :unit, productivity = :prod, catalog = :catalog WHERE id = :id")
                            .bind("name", &clean_name)
                            .bind("key", &key)
                            .bind("unit", &clean_unit)
                            .bind("prod", productivity)
                            .bind("catalog", &catalog)
                            .bind("id", item_id)
                            .run()
                            .await?;
                    } else {
                        let catalog = catalog_item(conn, &clean_name, clean_unit.as_deref()).await?;
                        let new_id = RecordId::new("project_item", Uuid::new_v4());
                        conn.sql(
                            "INSERT INTO project_item(id, project, kind, item, key, unit, productivity, catalog)
                             VALUES (:id, :project, 'subitem', :name, :key, :unit, :prod, :catalog)",
                        )
                        .bind("id", &new_id)
                        .bind("project", project)
                        .bind("name", &clean_name)
                        .bind("key", &key)
                        .bind("unit", &clean_unit)
                        .bind("prod", productivity)
                        .bind("catalog", &catalog)
                        .run()
                        .await?;
                    }
                    Ok(())
                })
                .await
            } else {
                conn.tx(async |conn| {
                    check_project(conn, project).await?;
                    save_and_place_item(conn, project, id, None, parent, kind, code, &clean_name, clean_unit, productivity).await?;
                    Ok(())
                })
                .await
            }
        }
        BudgetChange::DeleteItem(id) => {
            check_id(Some(&id), "project_item")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let row: Option<(RecordId, Option<String>)> = conn
                    .sql("SELECT project, code FROM project_item WHERE id = :id")
                    .bind("id", &id)
                    .one()
                    .await?;
                let Some((p, code)) = row else {
                    return Err(Rule::ItemOtherProject.into());
                };
                if p != *project {
                    return Err(Rule::ItemOtherProject.into());
                }
                let ids: Vec<RecordId> = if let Some(ref c) = code {
                    let end = format!("{c}/");
                    conn.sql("SELECT id FROM project_item WHERE project = :project AND code >= :code AND code < :end")
                        .bind("project", project)
                        .bind("code", c)
                        .bind("end", &end)
                        .all()
                        .await?
                } else {
                    vec![id.clone()]
                };
                let caller: Option<String> = conn
                    .sql(
                        "SELECT i.item FROM project_sub s
                         JOIN project_item i ON i.id = s.src
                         WHERE s.dst IN (SELECT value FROM json_each(:ids))
                           AND s.src NOT IN (SELECT value FROM json_each(:ids))
                         LIMIT 1",
                    )
                    .bind_json("ids", &ids)
                    .one()
                    .await?;
                if let Some(caller_name) = caller {
                    return Err(Rule::UsedAsSub(caller_name).into());
                }
                conn.sql("DELETE FROM project_sub WHERE src IN (SELECT value FROM json_each(:ids)) OR dst IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &ids)
                    .run()
                    .await?;
                let freed: Vec<RecordId> = conn
                    .sql("SELECT DISTINCT dst FROM project_acu WHERE src IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &ids)
                    .all()
                    .await?;
                conn.sql("DELETE FROM project_acu WHERE src IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &ids)
                    .run()
                    .await?;
                conn.sql("DELETE FROM project_task WHERE item IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &ids)
                    .run()
                    .await?;
                conn.sql("DELETE FROM project_item WHERE id IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &ids)
                    .run()
                    .await?;
                release_inputs(conn, &freed).await?;
                if let Some(ref c) = code {
                    close_gap(conn, project, c).await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::ClearParts { items, parts } => {
            for id in &items {
                check_id(Some(id), "project_item")?;
            }
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                if items.is_empty() {
                    return Ok(());
                }
                let unique: Vec<RecordId> = {
                    let mut seen = FxHashSet::default();
                    items.iter().filter(|id| seen.insert(*id)).cloned().collect()
                };
                let valid_count: i64 = conn
                    .sql("SELECT COUNT(*) FROM project_item WHERE project = :project AND id IN (SELECT value FROM json_each(:ids))")
                    .bind("project", project)
                    .bind_json("ids", &unique)
                    .one()
                    .await?
                    .unwrap_or(0);
                if valid_count as usize != unique.len() {
                    return Err(Rule::ItemOtherProject.into());
                }
                if parts.acu {
                    conn.sql("DELETE FROM project_sub WHERE src IN (SELECT value FROM json_each(:ids))")
                        .bind_json("ids", &unique)
                        .run()
                        .await?;
                    let freed: Vec<RecordId> = conn
                        .sql("SELECT DISTINCT dst FROM project_acu WHERE src IN (SELECT value FROM json_each(:ids))")
                        .bind_json("ids", &unique)
                        .all()
                        .await?;
                    conn.sql("DELETE FROM project_acu WHERE src IN (SELECT value FROM json_each(:ids))")
                        .bind_json("ids", &unique)
                        .run()
                        .await?;
                    release_inputs(conn, &freed).await?;
                }
                if parts.takeoff {
                    conn.sql("UPDATE project_item SET quantities = '[]', steel = '[]', total_quantity = 0 WHERE kind = 'item' AND id IN (SELECT value FROM json_each(:ids))")
                        .bind_json("ids", &unique)
                        .run()
                        .await?;
                }
                if parts.specs {
                    conn.sql("UPDATE project_item SET specs = NULL WHERE id IN (SELECT value FROM json_each(:ids))")
                        .bind_json("ids", &unique)
                        .run()
                        .await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::SwapItems { first, second, temp } => {
            check_id(Some(&first), "project_item")?;
            check_id(Some(&second), "project_item")?;
            if !valid_code(&temp) {
                return Err(Rule::TempCode.into());
            }
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let first_row: Option<(RecordId, Option<RecordId>, Option<String>)> = conn
                    .sql("SELECT project, parent, code FROM project_item WHERE id = :id")
                    .bind("id", &first)
                    .one()
                    .await?;
                let second_row: Option<(RecordId, Option<RecordId>, Option<String>)> = conn
                    .sql("SELECT project, parent, code FROM project_item WHERE id = :id")
                    .bind("id", &second)
                    .one()
                    .await?;
                let (Some((p1, par1, Some(a))), Some((p2, par2, Some(b)))) = (first_row, second_row) else {
                    return Err(Rule::ItemOtherProject.into());
                };
                if p1 != *project || p2 != *project {
                    return Err(Rule::ItemOtherProject.into());
                }
                if par1 != par2 {
                    return Err(Rule::SameLevel.into());
                }
                let prefix = match &par1 {
                    None => String::new(),
                    Some(par) => {
                        let pcode: String = conn.sql("SELECT code FROM project_item WHERE id = :id").bind("id", par).one::<String>().await?.unwrap_or_default();
                        format!("{pcode}.")
                    }
                };
                if !temp.starts_with(&prefix) || temp.len() != prefix.len() + 2 {
                    return Err(Rule::TempCode.into());
                }
                for (from, to) in [(&a, &temp), (&b, &a), (&temp, &b)] {
                    let end = format!("{from}/");
                    let rows: Vec<(RecordId, String)> = conn
                        .sql("SELECT id, code FROM project_item WHERE project = :project AND code >= :from AND code < :end ORDER BY code ASC")
                        .bind("project", project)
                        .bind("from", from)
                        .bind("end", &end)
                        .all()
                        .await?;
                    for (rid, rcode) in rows {
                        let renamed = format!("{to}{}", &rcode[from.len()..]);
                        conn.sql("UPDATE project_item SET code = :code WHERE id = :id")
                            .bind("code", &renamed)
                            .bind("id", &rid)
                            .run()
                            .await?;
                    }
                }
                Ok(())
            })
            .await
        }
        BudgetChange::MergeInputs(merges) => {
            for merge in &merges {
                check_id(Some(&merge.keep), "project_input")?;
                check_id(Some(&merge.drop), "project_input")?;
                if merge.keep == merge.drop {
                    return Err(Rule::SameInputMerge.into());
                }
            }
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                for merge in &merges {
                    let p_keep: Option<RecordId> = conn.sql("SELECT project FROM project_input WHERE id = :id").bind("id", &merge.keep).one().await?;
                    let p_drop: Option<RecordId> = conn.sql("SELECT project FROM project_input WHERE id = :id").bind("id", &merge.drop).one().await?;
                    if p_keep.as_ref() != Some(project) || p_drop.as_ref() != Some(project) {
                        return Err(Rule::InputOtherProject.into());
                    }
                    let rows: Vec<(RecordId, f64, f64, Option<f64>)> = conn
                        .sql("SELECT src, quantity, crew_size, waste FROM project_acu WHERE dst = :drop")
                        .bind("drop", &merge.drop)
                        .all()
                        .await?;
                    for (src, quantity, crew_size, waste) in rows {
                        join_acu_row(conn, &src, &merge.keep, quantity, crew_size, waste).await?;
                    }
                    conn.sql("DELETE FROM project_acu WHERE dst = :drop").bind("drop", &merge.drop).run().await?;
                    conn.sql("DELETE FROM project_input WHERE id = :drop").bind("drop", &merge.drop).run().await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::Measurements { item, rows, expected } => {
            check_id(Some(&item), "project_item")?;
            let mut total = 0.;
            for row in &rows {
                row.validate()?;
                total += row.total();
            }
            let total = crate::format::rounded(total, crate::format::MONEY);
            nonnegative(total)?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                #[derive(Deserialize)]
                struct Row {
                    project: RecordId,
                    kind: String,
                    quantities: Vec<Measurement>,
                    steel: Vec<SteelRow>,
                }
                let stored = conn
                    .sql("SELECT project, kind, quantities, steel FROM project_item WHERE id = :id")
                    .bind("id", &item)
                    .one::<Row>()
                    .await?;
                let Some(stored) = stored else {
                    return Err(Rule::ItemOtherProject.into());
                };
                if stored.project != *project {
                    return Err(Rule::ItemOtherProject.into());
                }
                if stored.kind == "title" {
                    return Err(Rule::TitleNoMeasurements.into());
                }
                if !stored.steel.is_empty() {
                    return Err(Rule::MeasuredAsSteel.into());
                }
                if stored.quantities != expected {
                    return Err(Rule::Changed(Edited::Measurements).into());
                }
                conn.sql("UPDATE project_item SET quantities = :rows, total_quantity = :total WHERE id = :id")
                    .bind_json("rows", &rows)
                    .bind("total", total)
                    .bind("id", &item)
                    .run()
                    .await?;
                Ok(())
            })
            .await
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
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                #[derive(Deserialize)]
                struct Row {
                    project: RecordId,
                    kind: String,
                    quantities: Vec<Measurement>,
                    steel: Vec<SteelRow>,
                }
                let stored = conn
                    .sql("SELECT project, kind, quantities, steel FROM project_item WHERE id = :id")
                    .bind("id", &item)
                    .one::<Row>()
                    .await?;
                let Some(stored) = stored else {
                    return Err(Rule::ItemOtherProject.into());
                };
                if stored.project != *project {
                    return Err(Rule::ItemOtherProject.into());
                }
                if stored.kind == "title" {
                    return Err(Rule::TitleNoMeasurements.into());
                }
                if !stored.quantities.is_empty() {
                    return Err(Rule::MeasuredByRows.into());
                }
                if stored.steel != expected {
                    return Err(Rule::Changed(Edited::Steel).into());
                }
                conn.sql("UPDATE project_item SET steel = :rows, total_quantity = :total WHERE id = :id")
                    .bind_json("rows", &rows)
                    .bind("total", total)
                    .bind("id", &item)
                    .run()
                    .await?;
                Ok(())
            })
            .await
        }
        BudgetChange::SaveBar { id, name, diameter, weight, hook, splice } => {
            check_id(id.as_ref(), "steel_bar")?;
            bar_fields(&name, diameter, weight, hook, splice)?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                save_bar(conn, id.as_ref(), &name, diameter, weight, hook, splice).await
            })
            .await
        }
        BudgetChange::DeleteBar(bar) => {
            check_id(Some(&bar), "steel_bar")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                conn.sql("DELETE FROM steel_bar WHERE id = :id").bind("id", &bar).run().await?;
                Ok(())
            })
            .await
        }
        BudgetChange::SaveInput { id, name, unit, price } => {
            input_text(&name, &unit)?;
            nonnegative(price)?;
            check_id(Some(&id), "project_input")?;
            let clean_name = name.trim().to_owned();
            let clean_unit = unit.trim().to_owned();
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let row: Option<(RecordId, RecordId)> = conn
                    .sql("SELECT project, input FROM project_input WHERE id = :id")
                    .bind("id", &id)
                    .one()
                    .await?;
                let Some((p, old_input)) = row else {
                    return Err(Rule::InputOtherProject.into());
                };
                if p != *project {
                    return Err(Rule::InputOtherProject.into());
                }
                if find_project_input_by_name(conn, project, &clean_name, Some(&id)).await?.is_some() {
                    return Err(Rule::InputNameTaken.into());
                }
                let (input_type, old_iu): (RecordId, Option<String>) = conn
                    .sql("SELECT input_type, iu FROM input WHERE id = :id")
                    .bind("id", &old_input)
                    .one()
                    .await?
                    .ok_or(Rule::InputOtherProject)?;
                let new_cat = catalog_input(conn, &clean_name, &clean_unit, &input_type).await?;
                conn.sql("UPDATE project_input SET input = :input, price = :price WHERE id = :id")
                    .bind("input", &new_cat)
                    .bind("price", price)
                    .bind("id", &id)
                    .run()
                    .await?;
                if new_cat != old_input
                    && let Some(ref iu) = old_iu
                {
                    conn.sql("UPDATE input SET iu = :iu WHERE id = :id AND iu IS NULL")
                        .bind("iu", iu)
                        .bind("id", &new_cat)
                        .run()
                        .await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::SaveSpecs { item, text } => {
            within(&text, Field::Specs, 20_000)?;
            check_id(Some(&item), "project_item")?;
            let specs = optional(&text);
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let p: Option<RecordId> = conn.sql("SELECT project FROM project_item WHERE id = :id").bind("id", &item).one().await?;
                if p.as_ref() != Some(project) {
                    return Err(Rule::ItemOtherProject.into());
                }
                conn.sql("UPDATE project_item SET specs = :specs WHERE id = :id")
                    .bind("specs", &specs)
                    .bind("id", &item)
                    .run()
                    .await?;
                Ok(())
            })
            .await
        }
        BudgetChange::DeleteInput(id) => {
            check_id(Some(&id), "project_input")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let p: Option<RecordId> = conn.sql("SELECT project FROM project_input WHERE id = :id").bind("id", &id).one().await?;
                if p.as_ref() != Some(project) {
                    return Err(Rule::InputOtherProject.into());
                }
                if conn.sql("SELECT 1 FROM project_acu WHERE dst = :id LIMIT 1").bind("id", &id).exists().await? {
                    return Err(Rule::InputInUse.into());
                }
                conn.sql("DELETE FROM project_input WHERE id = :id").bind("id", &id).run().await?;
                Ok(())
            })
            .await
        }
        BudgetChange::DeleteInputs(ids) => {
            for id in &ids {
                check_id(Some(id), "project_input")?;
            }
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let unique: Vec<RecordId> = {
                    let mut seen = FxHashSet::default();
                    ids.iter().filter(|id| seen.insert(*id)).cloned().collect()
                };
                if unique.is_empty() {
                    return Ok(());
                }
                let valid_count: i64 = conn
                    .sql("SELECT COUNT(*) FROM project_input WHERE project = :project AND id IN (SELECT value FROM json_each(:ids))")
                    .bind("project", project)
                    .bind_json("ids", &unique)
                    .one()
                    .await?
                    .unwrap_or(0);
                if valid_count as usize != unique.len() {
                    return Err(Rule::InputOtherProject.into());
                }
                conn.sql("DELETE FROM project_acu WHERE dst IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &unique)
                    .run()
                    .await?;
                release_inputs(conn, &unique).await?;
                Ok(())
            })
            .await
        }
        BudgetChange::SetInputType { id, kind } => {
            check_id(Some(&id), "project_input")?;
            check_id(Some(&kind), "input_type")?;
            if InputType::is_subitem(&kind) {
                return Err(Rule::WrongType.into());
            }
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let row: Option<(RecordId, RecordId)> = conn
                    .sql("SELECT project, input FROM project_input WHERE id = :id")
                    .bind("id", &id)
                    .one()
                    .await?;
                let Some((p, old_cat)) = row else {
                    return Err(Rule::InputOtherProject.into());
                };
                if p != *project {
                    return Err(Rule::InputOtherProject.into());
                }
                check_input_type(conn, &kind).await?;
                #[derive(Deserialize)]
                struct OldCat {
                    name: String,
                    key: String,
                    folded: String,
                    unit: RecordId,
                    iu: Option<String>,
                }
                let old: OldCat = conn
                    .sql("SELECT name, key, folded, unit, iu FROM input WHERE id = :id")
                    .bind("id", &old_cat)
                    .one()
                    .await?
                    .ok_or(Rule::InputOtherProject)?;
                let new_cat = match conn
                    .sql("SELECT id FROM input WHERE key = :key AND unit = :unit AND input_type = :kind LIMIT 1")
                    .bind("key", &old.key)
                    .bind("unit", &old.unit)
                    .bind("kind", &kind)
                    .one::<RecordId>()
                    .await?
                {
                    Some(hit) => hit,
                    None => {
                        let new_id = RecordId::new("input", Uuid::new_v4());
                        conn.sql("INSERT INTO input(id, name, unit, input_type, key, folded, iu) VALUES (:id, :name, :unit, :kind, :key, :folded, :iu)")
                            .bind("id", &new_id)
                            .bind("name", &old.name)
                            .bind("unit", &old.unit)
                            .bind("kind", &kind)
                            .bind("key", &old.key)
                            .bind("folded", &old.folded)
                            .bind("iu", &old.iu)
                            .run()
                            .await?;
                        new_id
                    }
                };
                let dup = conn
                    .sql("SELECT 1 FROM project_input WHERE project = :project AND id <> :id AND input = :input LIMIT 1")
                    .bind("project", project)
                    .bind("id", &id)
                    .bind("input", &new_cat)
                    .exists()
                    .await?;
                if dup {
                    return Err(Rule::InputNameTaken.into());
                }
                conn.sql("UPDATE project_input SET input = :input WHERE id = :id")
                    .bind("input", &new_cat)
                    .bind("id", &id)
                    .run()
                    .await?;
                Ok(())
            })
            .await
        }
        BudgetChange::DeleteUnusedInputs => {
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let freed: Vec<RecordId> = conn
                    .sql("SELECT id FROM project_input WHERE project = :project")
                    .bind("project", project)
                    .all()
                    .await?;
                release_inputs(conn, &freed).await?;
                Ok(())
            })
            .await
        }
        BudgetChange::SaveAcu { id, item, input, quantity, crew, waste } => {
            all_nonnegative([quantity, crew, waste])?;
            check_id(id.as_ref(), "project_acu")?;
            check_id(Some(&item), "project_item")?;
            check_id(Some(&input), "project_input")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let p_item: Option<RecordId> = conn.sql("SELECT project FROM project_item WHERE id = :id").bind("id", &item).one().await?;
                let p_input: Option<RecordId> = conn.sql("SELECT project FROM project_input WHERE id = :id").bind("id", &input).one().await?;
                if p_item.as_ref() != Some(project) || p_input.as_ref() != Some(project) {
                    return Err(Rule::AcuOtherProject.into());
                }
                let dup = match &id {
                    None => conn
                        .sql("SELECT 1 FROM project_acu WHERE src = :item AND dst = :input LIMIT 1")
                        .bind("item", &item)
                        .bind("input", &input)
                        .exists()
                        .await?,
                    Some(acu_id) => conn
                        .sql("SELECT 1 FROM project_acu WHERE src = :item AND dst = :input AND id <> :id LIMIT 1")
                        .bind("item", &item)
                        .bind("input", &input)
                        .bind("id", acu_id)
                        .exists()
                        .await?,
                };
                if dup {
                    return Err(Rule::InputInAcu.into());
                }
                if let Some(ref acu_id) = id {
                    let row: Option<(RecordId, RecordId)> = conn
                        .sql("SELECT a.src, pi.project FROM project_acu a JOIN project_input pi ON pi.id = a.dst WHERE a.id = :id")
                        .bind("id", acu_id)
                        .one()
                        .await?;
                    match row {
                        Some((src, out_proj)) if src == item && out_proj == *project => {}
                        _ => return Err(Rule::AcuOwnership.into()),
                    }
                    conn.sql("UPDATE project_acu SET dst = :input, quantity = :quantity, crew_size = :crew, waste = :waste WHERE id = :id")
                        .bind("input", &input)
                        .bind("quantity", quantity)
                        .bind("crew", crew)
                        .bind("waste", waste)
                        .bind("id", acu_id)
                        .run()
                        .await?;
                } else {
                    let new_id = RecordId::new("project_acu", Uuid::new_v4());
                    conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity, crew_size, waste) VALUES (:id, :src, :dst, :project, :quantity, :crew, :waste)")
                        .bind("id", &new_id)
                        .bind("src", &item)
                        .bind("dst", &input)
                        .bind("project", project)
                        .bind("quantity", quantity)
                        .bind("crew", crew)
                        .bind("waste", waste)
                        .run()
                        .await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::DeleteAcu(id) => {
            check_id(Some(&id), "project_acu")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let row: Option<(RecordId, RecordId, RecordId)> = conn
                    .sql(
                        "SELECT i.project, pi.project, a.dst
                         FROM project_acu a
                         JOIN project_item i ON i.id = a.src
                         JOIN project_input pi ON pi.id = a.dst
                         WHERE a.id = :id",
                    )
                    .bind("id", &id)
                    .one()
                    .await?;
                let Some((src_proj, dst_proj, dst)) = row else {
                    return Err(Rule::AcuOwnership.into());
                };
                if src_proj != *project || dst_proj != *project {
                    return Err(Rule::AcuOwnership.into());
                }
                conn.sql("DELETE FROM project_acu WHERE id = :id").bind("id", &id).run().await?;
                release_inputs(conn, &[dst]).await?;
                Ok(())
            })
            .await
        }
        BudgetChange::CopyAcu { item, source } => {
            check_id(Some(&item), "project_item")?;
            check_id(Some(&source), "project_item")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let item_row: Option<(RecordId, String)> = conn.sql("SELECT project, kind FROM project_item WHERE id = :id").bind("id", &item).one().await?;
                let src_kind: Option<String> = conn.sql("SELECT kind FROM project_item WHERE id = :id").bind("id", &source).one().await?;
                let Some((p, item_kind)) = item_row else {
                    return Err(Rule::ItemOtherProject.into());
                };
                if p != *project {
                    return Err(Rule::ItemOtherProject.into());
                }
                if item_kind == "title" || src_kind.as_deref() == Some("title") {
                    return Err(Rule::TitleNoAcu.into());
                }
                if source == item {
                    return Err(Rule::PickOtherItem.into());
                }
                copy_into(conn, project, &source, &item, None).await
            })
            .await
        }
        BudgetChange::PasteItem { source, into, parts } => {
            check_id(Some(&source), "project_item")?;
            match into {
                Paste::Over(over) => {
                    check_id(Some(&over), "project_item")?;
                    conn.tx(async |conn| {
                        check_project(conn, project).await?;
                        #[derive(Deserialize)]
                        struct SrcRow {
                            project: RecordId,
                            kind: String,
                            quantities: String,
                            steel: String,
                            total_quantity: f64,
                            specs: Option<String>,
                        }
                        let src = conn
                            .sql("SELECT project, kind, quantities, steel, total_quantity, specs FROM project_item WHERE id = :id")
                            .bind("id", &source)
                            .one::<SrcRow>()
                            .await?;
                        let dst: Option<(RecordId, String)> = conn
                            .sql("SELECT project, kind FROM project_item WHERE id = :id")
                            .bind("id", &over)
                            .one()
                            .await?;
                        let (Some(src), Some((dst_proj, dst_kind))) = (src, dst) else {
                            return Err(Rule::ItemOtherProject.into());
                        };
                        if src.project != *project || dst_proj != *project {
                            return Err(Rule::ItemOtherProject.into());
                        }
                        if src.kind != "item" || dst_kind != "item" {
                            return Err(Rule::TitleNoAcu.into());
                        }
                        if source == over {
                            return Err(Rule::PickOtherItem.into());
                        }
                        let freed: Vec<RecordId> = conn.sql("SELECT dst FROM project_acu WHERE src = :id").bind("id", &over).all().await?;
                        if parts.acu {
                            conn.sql("DELETE FROM project_acu WHERE src = :id").bind("id", &over).run().await?;
                            conn.sql("DELETE FROM project_sub WHERE src = :id").bind("id", &over).run().await?;
                        }
                        if parts.takeoff {
                            conn.sql("UPDATE project_item SET quantities = :q, steel = :s, total_quantity = :t WHERE id = :id")
                                .bind("q", &src.quantities)
                                .bind("s", &src.steel)
                                .bind("t", src.total_quantity)
                                .bind("id", &over)
                                .run()
                                .await?;
                        }
                        if parts.specs {
                            conn.sql("UPDATE project_item SET specs = :specs WHERE id = :id")
                                .bind("specs", &src.specs)
                                .bind("id", &over)
                                .run()
                                .await?;
                        }
                        if parts.acu {
                            copy_into(conn, project, &source, &over, None).await?;
                        }
                        release_inputs(conn, &freed).await?;
                        Ok(())
                    })
                    .await
                }
                Paste::New { key, parent, code, kind, name, unit } => {
                    check_id(parent.as_ref(), "project_item")?;
                    if kind == ItemKind::Subitem {
                        return Err(Rule::SubitemHasCode.into());
                    }
                    if !valid_code(&code) {
                        return Err(Rule::BadCode(code).into());
                    }
                    let clean_name = name.trim().to_owned();
                    let clean_unit = optional(&unit);
                    conn.tx(async |conn| {
                        check_project(conn, project).await?;
                        #[derive(Deserialize)]
                        struct SourceNode {
                            id: RecordId,
                            project: RecordId,
                            code: Option<String>,
                            kind: String,
                            item: String,
                            unit: Option<String>,
                            catalog: Option<RecordId>,
                            productivity: f64,
                            hours_per_day: Option<f64>,
                            quantities: String,
                            steel: String,
                            total_quantity: f64,
                            specs: Option<String>,
                        }
                        let src = conn
                            .sql(
                                "SELECT id, project, code, kind, item, unit, catalog, productivity, hours_per_day, quantities, steel, total_quantity, specs
                                 FROM project_item WHERE id = :id",
                            )
                            .bind("id", &source)
                            .one::<SourceNode>()
                            .await?;
                        let Some(src) = src else {
                            return Err(Rule::ItemOtherProject.into());
                        };
                        let Some(ref paste_from) = src.code else {
                            return Err(Rule::ItemOtherProject.into());
                        };
                        if src.project != *project {
                            return Err(Rule::ItemOtherProject.into());
                        }
                        let paste_cut = paste_from.len();
                        let paste_end = format!("{paste_from}/");
                        let children: Vec<SourceNode> = conn
                            .sql(
                                "SELECT id, project, code, kind, item, unit, catalog, productivity, hours_per_day, quantities, steel, total_quantity, specs
                                 FROM project_item
                                 WHERE project = :project AND code > :from AND code < :end
                                 ORDER BY code ASC",
                            )
                            .bind("project", project)
                            .bind("from", paste_from)
                            .bind("end", &paste_end)
                            .all()
                            .await?;
                        let mut paste_ids: Vec<RecordId> = Vec::with_capacity(1 + children.len());
                        paste_ids.push(source.clone());
                        paste_ids.extend(children.iter().map(|c| c.id.clone()));

                        #[derive(Deserialize)]
                        struct PasteAcu {
                            dst: RecordId,
                            quantity: f64,
                            crew_size: f64,
                            waste: Option<f64>,
                            src_code: String,
                        }
                        #[derive(Deserialize)]
                        struct PasteSub {
                            dst: RecordId,
                            quantity: f64,
                            waste: Option<f64>,
                            src_code: String,
                        }
                        let paste_acu: Vec<PasteAcu> = if parts.acu {
                            conn.sql(
                                "SELECT a.dst, a.quantity, a.crew_size, a.waste, i.code AS src_code
                                 FROM project_acu a
                                 JOIN project_item i ON i.id = a.src
                                 WHERE a.src IN (SELECT value FROM json_each(:ids))",
                            )
                            .bind_json("ids", &paste_ids)
                            .all()
                            .await?
                        } else {
                            Vec::new()
                        };
                        let paste_subs: Vec<PasteSub> = if parts.acu {
                            conn.sql(
                                "SELECT s.dst, s.quantity, s.waste, i.code AS src_code
                                 FROM project_sub s
                                 JOIN project_item i ON i.id = s.src
                                 WHERE s.src IN (SELECT value FROM json_each(:ids))",
                            )
                            .bind_json("ids", &paste_ids)
                            .all()
                            .await?
                        } else {
                            Vec::new()
                        };

                        let new_root = pasted_id(&key, "");
                        save_and_place_item(
                            conn,
                            project,
                            None,
                            Some(new_root.clone()),
                            parent,
                            kind,
                            Some(code),
                            &clean_name,
                            clean_unit,
                            1.0,
                        )
                        .await?;

                        if parts.acu {
                            conn.sql("UPDATE project_item SET productivity = :prod, hours_per_day = :hours WHERE id = :id")
                                .bind("prod", src.productivity)
                                .bind("hours", src.hours_per_day)
                                .bind("id", &new_root)
                                .run()
                                .await?;
                        }
                        if parts.takeoff {
                            conn.sql("UPDATE project_item SET quantities = :q, steel = :s, total_quantity = :t WHERE id = :id")
                                .bind("q", &src.quantities)
                                .bind("s", &src.steel)
                                .bind("t", src.total_quantity)
                                .bind("id", &new_root)
                                .run()
                                .await?;
                        }
                        if parts.specs {
                            conn.sql("UPDATE project_item SET specs = :specs WHERE id = :id")
                                .bind("specs", &src.specs)
                                .bind("id", &new_root)
                                .run()
                                .await?;
                        }

                        let paste_code: String = conn
                            .sql("SELECT code FROM project_item WHERE id = :id")
                            .bind("id", &new_root)
                            .one::<String>()
                            .await?
                            .unwrap_or_default();

                        for child in &children {
                            let suffix = &child.code.as_deref().unwrap_or("")[paste_cut..];
                            let child_id = pasted_id(&key, suffix);
                            let parent_suffix = &suffix[..suffix.len().saturating_sub(3)];
                            let child_parent = pasted_id(&key, parent_suffix);
                            let child_code = format!("{paste_code}{suffix}");
                            let child_key = texto::key(&child.item);
                            conn.sql(
                                "INSERT INTO project_item(id, project, parent, kind, code, item, key, unit, catalog, productivity, hours_per_day, quantities, steel, total_quantity, specs)
                                 VALUES (:id, :project, :parent, :kind, :code, :item, :key, :unit, :catalog, :prod, :hours, :q, :s, :t, :specs)",
                            )
                            .bind("id", &child_id)
                            .bind("project", project)
                            .bind("parent", &child_parent)
                            .bind("kind", &child.kind)
                            .bind("code", &child_code)
                            .bind("item", &child.item)
                            .bind("key", &child_key)
                            .bind("unit", &child.unit)
                            .bind("catalog", &child.catalog)
                            .bind("prod", if parts.acu { child.productivity } else { 1.0 })
                            .bind("hours", if parts.acu { child.hours_per_day } else { None })
                            .bind("q", if parts.takeoff { child.quantities.as_str() } else { "[]" })
                            .bind("s", if parts.takeoff { child.steel.as_str() } else { "[]" })
                            .bind("t", if parts.takeoff { child.total_quantity } else { 0.0 })
                            .bind("specs", if parts.specs { child.specs.as_deref() } else { None })
                            .run()
                            .await?;
                        }

                        for row in &paste_acu {
                            let suffix = &row.src_code[paste_cut..];
                            let src_id = pasted_id(&key, suffix);
                            let acu_id = RecordId::new("project_acu", Uuid::new_v4());
                            conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity, crew_size, waste) VALUES (:id, :src, :dst, :project, :q, :c, :w)")
                                .bind("id", &acu_id)
                                .bind("src", &src_id)
                                .bind("dst", &row.dst)
                                .bind("project", project)
                                .bind("q", row.quantity)
                                .bind("c", row.crew_size)
                                .bind("w", row.waste)
                                .run()
                                .await?;
                        }
                        for row in &paste_subs {
                            let suffix = &row.src_code[paste_cut..];
                            let src_id = pasted_id(&key, suffix);
                            let sub_id = RecordId::new("project_sub", Uuid::new_v4());
                            conn.sql("INSERT INTO project_sub(id, src, dst, project, quantity, waste) VALUES (:id, :src, :dst, :project, :q, :w)")
                                .bind("id", &sub_id)
                                .bind("src", &src_id)
                                .bind("dst", &row.dst)
                                .bind("project", project)
                                .bind("q", row.quantity)
                                .bind("w", row.waste)
                                .run()
                                .await?;
                        }
                        Ok(())
                    })
                    .await
                }
            }
        }
        BudgetChange::InsertFromDb { key, parent, code, name, unit, source, parts } => {
            item_text(&name, &unit)?;
            check_id(parent.as_ref(), "project_item")?;
            check_id(source.as_ref(), "project_item")?;
            if !valid_code(&code) {
                return Err(Rule::BadCode(code).into());
            }
            let clean_name = name.trim().to_owned();
            let clean_unit = optional(&unit);
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let new_id = pasted_id(&key, "");
                save_and_place_item(
                    conn,
                    project,
                    None,
                    Some(new_id.clone()),
                    parent,
                    ItemKind::Item,
                    Some(code),
                    &clean_name,
                    clean_unit,
                    1.0,
                )
                .await?;
                if let Some(ref src_id) = source {
                    #[derive(Deserialize)]
                    struct SrcRow {
                        kind: String,
                        quantities: String,
                        steel: String,
                        total_quantity: f64,
                        specs: Option<String>,
                    }
                    let src = conn
                        .sql("SELECT kind, quantities, steel, total_quantity, specs FROM project_item WHERE id = :id")
                        .bind("id", src_id)
                        .one::<SrcRow>()
                        .await?;
                    let Some(src) = src else {
                        return Err(Rule::TitleNoAcu.into());
                    };
                    if src.kind != "item" {
                        return Err(Rule::TitleNoAcu.into());
                    }
                    if parts.takeoff {
                        conn.sql("UPDATE project_item SET quantities = :q, steel = :s, total_quantity = :t WHERE id = :id")
                            .bind("q", &src.quantities)
                            .bind("s", &src.steel)
                            .bind("t", src.total_quantity)
                            .bind("id", &new_id)
                            .run()
                            .await?;
                    }
                    if parts.specs
                        && let Some(ref specs) = src.specs
                    {
                        conn.sql("UPDATE project_item SET specs = :specs WHERE id = :id")
                            .bind("specs", specs)
                            .bind("id", &new_id)
                            .run()
                            .await?;
                    }
                    if parts.acu {
                        copy_into(conn, project, src_id, &new_id, None).await?;
                    }
                }
                Ok(())
            })
            .await
        }
        BudgetChange::ApplyFromDb { item, source, parts } => {
            check_id(Some(&item), "project_item")?;
            check_id(Some(&source), "project_item")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                #[derive(Deserialize)]
                struct SrcRow {
                    kind: String,
                    quantities: String,
                    steel: String,
                    total_quantity: f64,
                    specs: Option<String>,
                }
                let dst: Option<(RecordId, String)> = conn.sql("SELECT project, kind FROM project_item WHERE id = :id").bind("id", &item).one().await?;
                let Some((dst_proj, dst_kind)) = dst else {
                    return Err(Rule::ItemOtherProject.into());
                };
                if dst_proj != *project {
                    return Err(Rule::ItemOtherProject.into());
                }
                let src = conn
                    .sql("SELECT kind, quantities, steel, total_quantity, specs FROM project_item WHERE id = :id")
                    .bind("id", &source)
                    .one::<SrcRow>()
                    .await?;
                let Some(src) = src else {
                    return Err(Rule::TitleNoAcu.into());
                };
                if src.kind != "item" || dst_kind != "item" {
                    return Err(Rule::TitleNoAcu.into());
                }
                if source == item {
                    return Err(Rule::PickOtherItem.into());
                }
                let freed: Vec<RecordId> = conn.sql("SELECT dst FROM project_acu WHERE src = :id").bind("id", &item).all().await?;
                if parts.acu {
                    conn.sql("DELETE FROM project_acu WHERE src = :id").bind("id", &item).run().await?;
                    conn.sql("DELETE FROM project_sub WHERE src = :id").bind("id", &item).run().await?;
                }
                if parts.takeoff {
                    conn.sql("UPDATE project_item SET quantities = :q, steel = :s, total_quantity = :t WHERE id = :id")
                        .bind("q", &src.quantities)
                        .bind("s", &src.steel)
                        .bind("t", src.total_quantity)
                        .bind("id", &item)
                        .run()
                        .await?;
                }
                if parts.specs {
                    conn.sql("UPDATE project_item SET specs = :specs WHERE id = :id")
                        .bind("specs", &src.specs)
                        .bind("id", &item)
                        .run()
                        .await?;
                }
                if parts.acu {
                    copy_into(conn, project, &source, &item, None).await?;
                }
                release_inputs(conn, &freed).await?;
                Ok(())
            })
            .await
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
            let clean_name = name.trim().to_owned();
            let clean_unit = optional(&unit);
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let item_row: Option<(RecordId, String)> = conn.sql("SELECT project, kind FROM project_item WHERE id = :id").bind("id", &item).one().await?;
                match item_row {
                    Some((p, _)) if p != *project => return Err(Rule::ItemOtherProject.into()),
                    None => return Err(Rule::ItemOtherProject.into()),
                    Some((_, k)) if k == "title" => return Err(Rule::TitleNoAcu.into()),
                    Some(_) => {}
                }
                let from = resolve_sub_source(conn, source.as_ref(), Some(&item)).await?;
                if let Some(ref f) = from {
                    let f_kind: Option<String> = conn.sql("SELECT kind FROM project_item WHERE id = :id").bind("id", f).one().await?;
                    if f_kind.as_deref() == Some("title") {
                        return Err(Rule::TitleNoAcu.into());
                    }
                }
                let found = if let Some(ref sub_id) = sub {
                    let s_row: Option<(RecordId, String)> = conn.sql("SELECT project, kind FROM project_item WHERE id = :id").bind("id", sub_id).one().await?;
                    match s_row {
                        Some((p, _)) if p != *project => return Err(Rule::SubMustBeItem.into()),
                        None => return Err(Rule::SubMustBeItem.into()),
                        Some((_, k)) if k == "title" => return Err(Rule::TitleAsSub.into()),
                        Some(_) => Some(sub_id.clone()),
                    }
                } else {
                    let key = texto::key(&clean_name);
                    conn.sql(
                        "SELECT id FROM project_item
                         WHERE key = :key AND project = :project AND kind = 'subitem'
                           AND ifnull(unit, '') = ifnull(:unit, '')
                         LIMIT 1",
                    )
                    .bind("key", &key)
                    .bind("project", project)
                    .bind("unit", &clean_unit)
                    .one::<RecordId>()
                    .await?
                };
                let created_fresh = found.is_none();
                let target = if let Some(existing) = found {
                    existing
                } else {
                    let catalog = catalog_item(conn, &clean_name, clean_unit.as_deref()).await?;
                    let new_id = RecordId::new("project_item", Uuid::new_v4());
                    let key = texto::key(&clean_name);
                    conn.sql(
                        "INSERT INTO project_item(id, project, kind, item, key, unit, catalog)
                         VALUES (:id, :project, 'subitem', :name, :key, :unit, :catalog)",
                    )
                    .bind("id", &new_id)
                    .bind("project", project)
                    .bind("name", &clean_name)
                    .bind("key", &key)
                    .bind("unit", &clean_unit)
                    .bind("catalog", &catalog)
                    .run()
                    .await?;
                    new_id
                };
                if target == item {
                    return Err(Rule::SelfSub.into());
                }
                if reachable_subs(conn, &target).await?.contains(&item) {
                    let t_name: String = conn.sql("SELECT item FROM project_item WHERE id = :id").bind("id", &target).one::<String>().await?.unwrap_or_default();
                    return Err(Rule::Cycle(t_name).into());
                }
                if conn
                    .sql("SELECT 1 FROM project_sub WHERE src = :item AND dst = :target LIMIT 1")
                    .bind("item", &item)
                    .bind("target", &target)
                    .exists()
                    .await?
                {
                    return Err(Rule::SubInAcu.into());
                }
                if created_fresh
                    && let Some(ref f) = from
                {
                    copy_into(conn, project, f, &target, Some(&target)).await?;
                    if reachable_subs(conn, &target).await?.contains(&item) {
                        let t_name: String = conn.sql("SELECT item FROM project_item WHERE id = :id").bind("id", &target).one::<String>().await?.unwrap_or_default();
                        return Err(Rule::Cycle(t_name).into());
                    }
                }
                let sub_row_id = RecordId::new("project_sub", Uuid::new_v4());
                conn.sql("INSERT INTO project_sub(id, src, dst, project, quantity, waste) VALUES (:id, :src, :dst, :project, :quantity, :waste)")
                    .bind("id", &sub_row_id)
                    .bind("src", &item)
                    .bind("dst", &target)
                    .bind("project", project)
                    .bind("quantity", quantity)
                    .bind("waste", waste)
                    .run()
                    .await?;
                Ok(())
            })
            .await
        }
        BudgetChange::CreateSub { name, unit, source } => {
            item_text(&name, &unit)?;
            if source.as_ref().is_some_and(|id| !matches!(id.table.as_str(), "project_item" | "item")) {
                return Err(Rule::WrongType.into());
            }
            let clean_name = name.trim().to_owned();
            let clean_unit = optional(&unit);
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                if let Some(ref src) = source {
                    let table = src.table.as_str();
                    let exists = conn.sql(format!("SELECT 1 FROM {table} WHERE id = :id")).bind("id", src).exists().await?;
                    if !exists {
                        return Err(Rule::Gone(Thing::Item).into());
                    }
                    if table == "project_item" {
                        let kind: Option<String> = conn.sql("SELECT kind FROM project_item WHERE id = :id").bind("id", src).one().await?;
                        if kind.as_deref() == Some("title") {
                            return Err(Rule::TitleNoAcu.into());
                        }
                    }
                }
                let from = resolve_sub_source(conn, source.as_ref(), None).await?;
                let key = texto::key(&clean_name);
                let exists = conn
                    .sql(
                        "SELECT 1 FROM project_item
                         WHERE key = :key AND project = :project AND kind = 'subitem'
                           AND ifnull(unit, '') = ifnull(:unit, '')
                         LIMIT 1",
                    )
                    .bind("key", &key)
                    .bind("project", project)
                    .bind("unit", &clean_unit)
                    .exists()
                    .await?;
                if exists {
                    return Err(Rule::SubitemExists.into());
                }
                let catalog = catalog_item(conn, &clean_name, clean_unit.as_deref()).await?;
                let made = RecordId::new("project_item", Uuid::new_v4());
                conn.sql(
                    "INSERT INTO project_item(id, project, kind, item, key, unit, productivity, catalog)
                     VALUES (:id, :project, 'subitem', :name, :key, :unit, 1, :catalog)",
                )
                .bind("id", &made)
                .bind("project", project)
                .bind("name", &clean_name)
                .bind("key", &key)
                .bind("unit", &clean_unit)
                .bind("catalog", &catalog)
                .run()
                .await?;
                if let Some(ref f) = from {
                    copy_into(conn, project, f, &made, Some(&made)).await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::SaveSub { id, item, quantity, waste } => {
            all_nonnegative([quantity, waste])?;
            check_id(Some(&id), "project_sub")?;
            check_id(Some(&item), "project_item")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let ok = conn
                    .sql("SELECT 1 FROM project_sub WHERE id = :id AND project = :project AND src = :item")
                    .bind("id", &id)
                    .bind("project", project)
                    .bind("item", &item)
                    .exists()
                    .await?;
                if !ok {
                    return Err(Rule::SubNotOfItem.into());
                }
                conn.sql("UPDATE project_sub SET quantity = :quantity, waste = :waste WHERE id = :id")
                    .bind("quantity", quantity)
                    .bind("waste", waste)
                    .bind("id", &id)
                    .run()
                    .await?;
                Ok(())
            })
            .await
        }
        BudgetChange::DeleteSub(id) => {
            check_id(Some(&id), "project_sub")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let row: Option<(RecordId, RecordId)> = conn
                    .sql("SELECT project, dst FROM project_sub WHERE id = :id")
                    .bind("id", &id)
                    .one()
                    .await?;
                let Some((p, sub)) = row else {
                    return Err(Rule::SubOtherProject.into());
                };
                if p != *project {
                    return Err(Rule::SubOtherProject.into());
                }
                conn.sql("DELETE FROM project_sub WHERE id = :id").bind("id", &id).run().await?;
                let sub_kind: Option<String> = conn.sql("SELECT kind FROM project_item WHERE id = :id").bind("id", &sub).one().await?;
                let still_used = conn.sql("SELECT 1 FROM project_sub WHERE dst = :sub LIMIT 1").bind("sub", &sub).exists().await?;
                if sub_kind.as_deref() == Some("subitem") && !still_used {
                    conn.sql("DELETE FROM project_sub WHERE src = :sub").bind("sub", &sub).run().await?;
                    let freed: Vec<RecordId> = conn.sql("SELECT DISTINCT dst FROM project_acu WHERE src = :sub").bind("sub", &sub).all().await?;
                    conn.sql("DELETE FROM project_acu WHERE src = :sub").bind("sub", &sub).run().await?;
                    conn.sql("DELETE FROM project_item WHERE id = :sub").bind("sub", &sub).run().await?;
                    release_inputs(conn, &freed).await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::SaveOverhead { id, section, at, kind, name, unit, quantity, months, share, price } => {
            item_text(&name, &unit)?;
            all_nonnegative([quantity, share, price].into_iter().chain(months))?;
            if share > 100. {
                return Err(Rule::Share.into());
            }
            if months.is_some_and(|m| m > 1200.) {
                return Err(Rule::Months.into());
            }
            position(at)?;
            check_id(id.as_ref(), "project_overhead")?;
            let heading = kind.is_heading();
            let clean_name = name.trim().to_owned();
            let clean_unit = optional(&unit).filter(|_| !heading);
            let quantity = if heading { 0. } else { quantity };
            let months = months.filter(|_| !heading);
            let share = if heading { 100. } else { share };
            let price = if heading { 0. } else { price };
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                if let Some(ref row_id) = id {
                    let p: Option<RecordId> = conn.sql("SELECT project FROM project_overhead WHERE id = :id").bind("id", row_id).one().await?;
                    if p.as_ref() != Some(project) {
                        return Err(Rule::Gone(Thing::OverheadRow).into());
                    }
                    conn.sql(
                        "UPDATE project_overhead SET name = :name, unit = :unit, quantity = :q, months = :m, share = :s, price = :p WHERE id = :id",
                    )
                    .bind("name", &clean_name)
                    .bind("unit", &clean_unit)
                    .bind("q", quantity)
                    .bind("m", months)
                    .bind("s", share)
                    .bind("p", price)
                    .bind("id", row_id)
                    .run()
                    .await?;
                } else {
                    let sec = section.as_str();
                    let last: Option<i64> = conn
                        .sql("SELECT position FROM project_overhead WHERE project = :project AND section = :section ORDER BY position DESC LIMIT 1")
                        .bind("project", project)
                        .bind("section", sec)
                        .one()
                        .await?;
                    let next: Option<i64> = match at {
                        None => None,
                        Some(at_pos) => conn
                            .sql("SELECT position FROM project_overhead WHERE project = :project AND section = :section AND position >= :at ORDER BY position ASC LIMIT 1")
                            .bind("project", project)
                            .bind("section", sec)
                            .bind("at", at_pos)
                            .one()
                            .await?,
                    };
                    let place = match (at, next) {
                        (None, _) => last.unwrap_or(-POSITION_GAP) + POSITION_GAP,
                        (Some(at_pos), None) => at_pos - 1 + POSITION_GAP,
                        (Some(at_pos), Some(n)) if n > at_pos => at_pos - 1 + (n - at_pos + 1) / 2,
                        (Some(at_pos), Some(_)) => {
                            conn.sql("UPDATE project_overhead SET position = position + :gap WHERE project = :project AND section = :section AND position >= :at")
                                .bind("gap", POSITION_GAP)
                                .bind("project", project)
                                .bind("section", sec)
                                .bind("at", at_pos)
                                .run()
                                .await?;
                            at_pos
                        }
                    };
                    let new_id = RecordId::new("project_overhead", Uuid::new_v4());
                    conn.sql(
                        "INSERT INTO project_overhead(id, project, section, position, kind, name, unit, quantity, months, share, price)
                         VALUES (:id, :project, :section, :pos, :kind, :name, :unit, :q, :m, :s, :p)",
                    )
                    .bind("id", &new_id)
                    .bind("project", project)
                    .bind("section", sec)
                    .bind("pos", place)
                    .bind("kind", kind.as_str())
                    .bind("name", &clean_name)
                    .bind("unit", &clean_unit)
                    .bind("q", quantity)
                    .bind("m", months)
                    .bind("s", share)
                    .bind("p", price)
                    .run()
                    .await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::DeleteOverheads(ids) => {
            for id in &ids {
                check_id(Some(id), "project_overhead")?;
            }
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                if !ids.is_empty() {
                    conn.sql("DELETE FROM project_overhead WHERE project = :project AND id IN (SELECT value FROM json_each(:ids))")
                        .bind("project", project)
                        .bind_json("ids", &ids)
                        .run()
                        .await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::MoveOverheads(places) => {
            if places.is_empty() {
                return Err(Rule::NothingToMove.into());
            }
            for place in &places {
                check_id(Some(&place.id), "project_overhead")?;
                nonnegative(place.position as f64)?;
            }
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let first_sec: Option<String> = conn
                    .sql("SELECT section FROM project_overhead WHERE id = :id AND project = :project")
                    .bind("id", &places[0].id)
                    .bind("project", project)
                    .one()
                    .await?;
                let Some(section) = first_sec else {
                    return Err(Rule::Changed(Edited::OverheadRows).into());
                };
                for place in &places {
                    let ok = conn
                        .sql("SELECT 1 FROM project_overhead WHERE id = :id AND project = :project AND section = :section")
                        .bind("id", &place.id)
                        .bind("project", project)
                        .bind("section", &section)
                        .exists()
                        .await?;
                    if !ok {
                        return Err(Rule::Changed(Edited::OverheadRows).into());
                    }
                    conn.sql("UPDATE project_overhead SET position = :pos WHERE id = :id")
                        .bind("pos", place.position)
                        .bind("id", &place.id)
                        .run()
                        .await?;
                }
                Ok(())
            })
            .await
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
            let clean_name = name.trim().to_owned();
            let value = if method.uses_value() { value } else { 0. };
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                if let Some(ref line_id) = id {
                    let p: Option<RecordId> = conn.sql("SELECT project FROM project_footer WHERE id = :id").bind("id", line_id).one().await?;
                    if p.as_ref() != Some(project) {
                        return Err(Rule::Gone(Thing::FooterLine).into());
                    }
                    conn.sql(
                        "UPDATE project_footer SET alias = :alias, name = :name, method = :method, value = :val, formula = :formula, highlight = :hl, iu = :iu WHERE id = :id",
                    )
                    .bind("alias", &alias)
                    .bind("name", &clean_name)
                    .bind("method", method.as_str())
                    .bind("val", value)
                    .bind("formula", &formula)
                    .bind("hl", highlight)
                    .bind("iu", &index)
                    .bind("id", line_id)
                    .run()
                    .await?;
                } else {
                    let last: Option<i64> = conn
                        .sql("SELECT position FROM project_footer WHERE project = :project ORDER BY position DESC LIMIT 1")
                        .bind("project", project)
                        .one()
                        .await?;
                    let next: Option<i64> = match at {
                        None => None,
                        Some(at_pos) => conn
                            .sql("SELECT position FROM project_footer WHERE project = :project AND position >= :at ORDER BY position ASC LIMIT 1")
                            .bind("project", project)
                            .bind("at", at_pos)
                            .one()
                            .await?,
                    };
                    let place = match (at, next) {
                        (None, _) => last.unwrap_or(-POSITION_GAP) + POSITION_GAP,
                        (Some(at_pos), None) => at_pos - 1 + POSITION_GAP,
                        (Some(at_pos), Some(n)) if n > at_pos => at_pos - 1 + (n - at_pos + 1) / 2,
                        (Some(at_pos), Some(_)) => {
                            conn.sql("UPDATE project_footer SET position = position + :gap WHERE project = :project AND position >= :at")
                                .bind("gap", POSITION_GAP)
                                .bind("project", project)
                                .bind("at", at_pos)
                                .run()
                                .await?;
                            at_pos
                        }
                    };
                    let new_id = RecordId::new("project_footer", Uuid::new_v4());
                    conn.sql(
                        "INSERT INTO project_footer(id, project, position, alias, name, method, value, formula, highlight, iu)
                         VALUES (:id, :project, :pos, :alias, :name, :method, :val, :formula, :hl, :iu)",
                    )
                    .bind("id", &new_id)
                    .bind("project", project)
                    .bind("pos", place)
                    .bind("alias", &alias)
                    .bind("name", &clean_name)
                    .bind("method", method.as_str())
                    .bind("val", value)
                    .bind("formula", &formula)
                    .bind("hl", highlight)
                    .bind("iu", &index)
                    .run()
                    .await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::DeleteFooters(ids) => {
            for id in &ids {
                check_id(Some(id), "project_footer")?;
            }
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                if !ids.is_empty() {
                    conn.sql("DELETE FROM project_footer WHERE project = :project AND id IN (SELECT value FROM json_each(:ids))")
                        .bind("project", project)
                        .bind_json("ids", &ids)
                        .run()
                        .await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::SwapFooter { first, second } => {
            check_id(Some(&first), "project_footer")?;
            check_id(Some(&second), "project_footer")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let a: Option<i64> = conn
                    .sql("SELECT position FROM project_footer WHERE id = :id AND project = :project")
                    .bind("id", &first)
                    .bind("project", project)
                    .one()
                    .await?;
                let b: Option<i64> = conn
                    .sql("SELECT position FROM project_footer WHERE id = :id AND project = :project")
                    .bind("id", &second)
                    .bind("project", project)
                    .one()
                    .await?;
                let (Some(a), Some(b)) = (a, b) else {
                    return Err(Rule::Gone(Thing::FooterLines).into());
                };
                conn.sql("UPDATE project_footer SET position = :pos WHERE id = :id").bind("pos", b).bind("id", &first).run().await?;
                conn.sql("UPDATE project_footer SET position = :pos WHERE id = :id").bind("pos", a).bind("id", &second).run().await?;
                Ok(())
            })
            .await
        }
        BudgetChange::SaveFooterTemplate { name } => {
            let name = template_name(&name)?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let lines: Vec<FooterTemplateLine> = conn
                    .sql("SELECT position, alias, name, method, value, formula, highlight, iu FROM project_footer WHERE project = :project ORDER BY position")
                    .bind("project", project)
                    .all()
                    .await?;
                if lines.is_empty() {
                    return Err(Rule::FooterHasNoLines.into());
                }
                if let Some(found) = conn.sql("SELECT id FROM footer_template WHERE name = :name LIMIT 1").bind("name", &name).one::<RecordId>().await? {
                    conn.sql("UPDATE footer_template SET lines = :lines WHERE id = :id")
                        .bind_json("lines", &lines)
                        .bind("id", &found)
                        .run()
                        .await?;
                } else {
                    let new_id = RecordId::new("footer_template", Uuid::new_v4());
                    conn.sql("INSERT INTO footer_template(id, name, lines) VALUES (:id, :name, :lines)")
                        .bind("id", &new_id)
                        .bind("name", &name)
                        .bind_json("lines", &lines)
                        .run()
                        .await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::RenameFooterTemplate { template, name } => {
            check_id(Some(&template), "footer_template")?;
            let name = template_name(&name)?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                if !conn.sql("SELECT 1 FROM footer_template WHERE id = :id").bind("id", &template).exists().await? {
                    return Err(Rule::Gone(Thing::Template).into());
                }
                conn.sql("UPDATE footer_template SET name = :name WHERE id = :id")
                    .bind("name", &name)
                    .bind("id", &template)
                    .run()
                    .await?;
                Ok(())
            })
            .await
        }
        BudgetChange::DeleteFooterTemplate(template) => {
            check_id(Some(&template), "footer_template")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                conn.sql("DELETE FROM footer_template WHERE id = :id").bind("id", &template).run().await?;
                Ok(())
            })
            .await
        }
        BudgetChange::ApplyFooterTemplate { template, replace } => {
            check_id(Some(&template), "footer_template")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let lines: Option<Vec<FooterTemplateLine>> = conn.sql("SELECT lines FROM footer_template WHERE id = :id").bind("id", &template).one().await?;
                let Some(lines) = lines else {
                    return Err(Rule::Gone(Thing::Template).into());
                };
                if replace {
                    conn.sql("DELETE FROM project_footer WHERE project = :project").bind("project", project).run().await?;
                }
                let start = conn
                    .sql("SELECT position FROM project_footer WHERE project = :project ORDER BY position DESC LIMIT 1")
                    .bind("project", project)
                    .one::<i64>()
                    .await?
                    .unwrap_or(-POSITION_GAP)
                    + POSITION_GAP;
                for line in lines {
                    let new_id = RecordId::new("project_footer", Uuid::new_v4());
                    conn.sql(
                        "INSERT INTO project_footer(id, project, position, alias, name, method, value, formula, highlight, iu)
                         VALUES (:id, :project, :pos, :alias, :name, :method, :val, :formula, :hl, :iu)",
                    )
                    .bind("id", &new_id)
                    .bind("project", project)
                    .bind("pos", start + line.position)
                    .bind("alias", &line.alias)
                    .bind("name", &line.name)
                    .bind("method", &line.method)
                    .bind("val", line.value)
                    .bind("formula", &line.formula)
                    .bind("hl", line.highlight)
                    .bind("iu", &line.iu)
                    .run()
                    .await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::CopyOverheads { from, replace } => {
            check_id(Some(&from), "projects")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                if from == *project {
                    return Err(Rule::CopySameProject.into());
                }
                let rows: Vec<OverheadTemplateRow> = conn
                    .sql("SELECT section, position, kind, name, unit, quantity, months, share, price FROM project_overhead WHERE project = :from ORDER BY section, position")
                    .bind("from", &from)
                    .all()
                    .await?;
                if rows.is_empty() {
                    return Err(Rule::SourceHasNoOverheads.into());
                }
                insert_overhead_rows(conn, project, rows, replace).await
            })
            .await
        }
        BudgetChange::SaveOverheadTemplate { name } => {
            let name = template_name(&name)?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let rows: Vec<OverheadTemplateRow> = conn
                    .sql("SELECT section, position, kind, name, unit, quantity, months, share, price FROM project_overhead WHERE project = :project ORDER BY section, position")
                    .bind("project", project)
                    .all()
                    .await?;
                if rows.is_empty() {
                    return Err(Rule::SourceHasNoOverheads.into());
                }
                if let Some(found) = conn.sql("SELECT id FROM overhead_template WHERE name = :name LIMIT 1").bind("name", &name).one::<RecordId>().await? {
                    conn.sql("UPDATE overhead_template SET rows = :rows WHERE id = :id")
                        .bind_json("rows", &rows)
                        .bind("id", &found)
                        .run()
                        .await?;
                } else {
                    let new_id = RecordId::new("overhead_template", Uuid::new_v4());
                    conn.sql("INSERT INTO overhead_template(id, name, rows) VALUES (:id, :name, :rows)")
                        .bind("id", &new_id)
                        .bind("name", &name)
                        .bind_json("rows", &rows)
                        .run()
                        .await?;
                }
                Ok(())
            })
            .await
        }
        BudgetChange::RenameOverheadTemplate { template, name } => {
            check_id(Some(&template), "overhead_template")?;
            let name = template_name(&name)?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                if !conn.sql("SELECT 1 FROM overhead_template WHERE id = :id").bind("id", &template).exists().await? {
                    return Err(Rule::Gone(Thing::Template).into());
                }
                conn.sql("UPDATE overhead_template SET name = :name WHERE id = :id")
                    .bind("name", &name)
                    .bind("id", &template)
                    .run()
                    .await?;
                Ok(())
            })
            .await
        }
        BudgetChange::DeleteOverheadTemplate(template) => {
            check_id(Some(&template), "overhead_template")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                conn.sql("DELETE FROM overhead_template WHERE id = :id").bind("id", &template).run().await?;
                Ok(())
            })
            .await
        }
        BudgetChange::ApplyOverheadTemplate { template, replace } => {
            check_id(Some(&template), "overhead_template")?;
            conn.tx(async |conn| {
                check_project(conn, project).await?;
                let rows: Option<Vec<OverheadTemplateRow>> = conn.sql("SELECT rows FROM overhead_template WHERE id = :id").bind("id", &template).one().await?;
                let Some(rows) = rows else {
                    return Err(Rule::Gone(Thing::Template).into());
                };
                insert_overhead_rows(conn, project, rows, replace).await
            })
            .await
        }
    }
}

#[derive(Serialize, Deserialize)]
struct FooterTemplateLine {
    position: i64,
    alias: String,
    name: String,
    method: String,
    value: f64,
    formula: String,
    highlight: bool,
    iu: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct OverheadTemplateRow {
    section: String,
    position: i64,
    kind: String,
    name: String,
    unit: Option<String>,
    quantity: f64,
    months: Option<f64>,
    share: f64,
    price: f64,
}

async fn insert_overhead_rows(conn: &Conn, project: &RecordId, rows: Vec<OverheadTemplateRow>, replace: bool) -> Result<(), DbError> {
    if replace {
        conn.sql("DELETE FROM project_overhead WHERE project = :project").bind("project", project).run().await?;
    }
    let fixed_start = conn
        .sql("SELECT position FROM project_overhead WHERE project = :project AND section = 'fixed' ORDER BY position DESC LIMIT 1")
        .bind("project", project)
        .one::<i64>()
        .await?
        .unwrap_or(-POSITION_GAP)
        + POSITION_GAP;
    let var_start = conn
        .sql("SELECT position FROM project_overhead WHERE project = :project AND section = 'variable' ORDER BY position DESC LIMIT 1")
        .bind("project", project)
        .one::<i64>()
        .await?
        .unwrap_or(-POSITION_GAP)
        + POSITION_GAP;
    for row in rows {
        let base = if row.section == "fixed" { fixed_start } else { var_start };
        let new_id = RecordId::new("project_overhead", Uuid::new_v4());
        conn.sql(
            "INSERT INTO project_overhead(id, project, section, position, kind, name, unit, quantity, months, share, price)
             VALUES (:id, :project, :section, :pos, :kind, :name, :unit, :q, :m, :s, :p)",
        )
        .bind("id", &new_id)
        .bind("project", project)
        .bind("section", &row.section)
        .bind("pos", base + row.position)
        .bind("kind", &row.kind)
        .bind("name", &row.name)
        .bind("unit", &row.unit)
        .bind("q", row.quantity)
        .bind("m", row.months)
        .bind("s", row.share)
        .bind("p", row.price)
        .run()
        .await?;
    }
    Ok(())
}
