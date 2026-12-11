use super::*;

pub const ICONS: &[(&str, &str)] = &[
    ("utensils", "Platos"),
    ("brush", "Barrer"),
    ("droplets", "Fregar"),
    ("washing-machine", "Lavadora"),
    ("shirt", "Ropa"),
    ("trash-2", "Basura"),
    ("bath", "Baño"),
    ("chef-hat", "Cocinar"),
    ("shopping-cart", "Compra"),
    ("sprout", "Plantas"),
    ("dog", "Perro"),
    ("cat", "Gato"),
    ("bed", "Cama"),
    ("wind", "Aspirar"),
    ("sparkles", "Limpiar"),
    ("sofa", "Salón"),
    ("car", "Coche"),
    ("baby", "Peques"),
];

pub const COLORS: &[&str] = &["#2f6bff", "#e1166b", "#7c3aed", "#d97706", "#0891b2", "#17803d", "#db2777", "#52525b"];

pub const FREQUENCIES: &[(i64, &str)] = &[(0, "Sin fecha"), (1, "Cada día"), (2, "Cada 2 días"), (7, "Cada semana"), (14, "Cada 2 semanas"), (30, "Cada mes")];

pub const STARTERS: &[(&str, &str, &str, i64)] = &[
    ("Fregar los platos", "utensils", "#2f6bff", 1),
    ("Barrer", "brush", "#d97706", 2),
    ("Fregar el suelo", "droplets", "#0891b2", 7),
    ("Poner lavadora", "washing-machine", "#7c3aed", 3),
    ("Sacar la basura", "trash-2", "#17803d", 2),
    ("Limpiar el baño", "bath", "#e1166b", 7),
    ("Cocinar", "chef-hat", "#d97706", 1),
    ("Cambiar las sábanas", "bed", "#52525b", 14),
];

#[derive(Deserialize)]
pub struct ChoreF {
    name: String,
    icon: String,
    color: String,
    every_days: Option<i64>,
    month: String,
}

fn chore_fields(f: &ChoreF) -> Option<(String, &'static str, &'static str, Option<i64>)> {
    let name = clean(&f.name);
    let icon = ICONS.iter().find(|(i, _)| *i == f.icon)?.0;
    let color = *COLORS.iter().find(|c| **c == f.color)?;
    let every = f.every_days.filter(|d| (1..=365).contains(d));
    (!name.is_empty()).then_some((name, icon, color, every))
}

pub async fn add_chore(State(db): State<Db>, h: HeaderMap, F(f): F<ChoreF>) -> R {
    let c = lock(&db);
    require_user!(c, h);
    let Some((name, icon, color, every)) = chore_fields(&f) else { return bad("Revisa el nombre, el icono y el color.") };
    c.execute("INSERT INTO chores(name,icon,color,every_days) VALUES(?1,?2,?3,?4)", params![name, icon, color, every])?;
    back(&month(&c, Some(&f.month))?, Some("tasks"), "chore_added")
}

pub async fn update_chore(State(db): State<Db>, h: HeaderMap, Path(id): Path<i64>, F(f): F<ChoreF>) -> R {
    let c = lock(&db);
    require_user!(c, h);
    let Some((name, icon, color, every)) = chore_fields(&f) else { return bad("Revisa el nombre, el icono y el color.") };
    c.execute("UPDATE chores SET name=?2,icon=?3,color=?4,every_days=?5 WHERE id=?1", params![id, name, icon, color, every])?;
    back(&month(&c, Some(&f.month))?, Some("tasks"), "chore_updated")
}

pub async fn archive_chore(State(db): State<Db>, h: HeaderMap, Path(id): Path<i64>, F(f): F<Ctx>) -> R {
    let c = lock(&db);
    require_user!(c, h);
    c.execute("UPDATE chores SET archived=1 WHERE id=?1", [id])?;
    back(&month(&c, Some(&f.month))?, Some("tasks"), "chore_archived")
}

/// Form fields of a log: `day`, `month` and `user_id` once per person who did it.
struct LogForm {
    day: Option<String>,
    month: String,
    people: Vec<i64>,
}

fn log_form(pairs: Vec<(String, String)>) -> LogForm {
    let mut f = LogForm { day: None, month: String::new(), people: Vec::new() };
    for (k, val) in pairs {
        match k.as_str() {
            "day" => f.day = Some(val).filter(|d| d.len() == 10),
            "month" => f.month = val,
            "user_id" => f.people.extend(val.parse::<i64>().ok()),
            _ => {}
        }
    }
    f
}

/// People of the house among `ids`, each once, in the order given.
fn house_people(c: &Connection, ids: &[i64]) -> rusqlite::Result<Vec<i64>> {
    let mut out = Vec::new();
    for &id in ids {
        if !out.contains(&id) && c.query_row("SELECT EXISTS(SELECT 1 FROM users WHERE id=?1)", [id], |r| r.get::<_, bool>(0))? {
            out.push(id);
        }
    }
    Ok(out)
}

/// One row per person, so each one's count and "last done by" keep working; rows done together
/// share `joint`. Returns the id of the first row, or None if the chore does not exist.
fn log_people(c: &Connection, chore: i64, day: &str, people: &[i64]) -> rusqlite::Result<Option<i64>> {
    let mut ids = Vec::new();
    for &u in people {
        if c.execute("INSERT INTO chore_logs(chore_id,user_id,day) SELECT id,?2,?3 FROM chores WHERE id=?1", params![chore, u, day])? == 0 {
            return Ok(None);
        }
        ids.push(c.last_insert_rowid());
    }
    link(c, &ids)?;
    Ok(ids.first().copied())
}

fn link(c: &Connection, ids: &[i64]) -> rusqlite::Result<()> {
    let joint = if ids.len() > 1 { ids.iter().min().copied() } else { None };
    for id in ids {
        c.execute("UPDATE chore_logs SET joint=?2 WHERE id=?1", params![id, joint])?;
    }
    Ok(())
}

/// The rows of the group `id` belongs to: (id, user).
fn group(c: &Connection, id: i64) -> rusqlite::Result<Vec<(i64, i64)>> {
    let joint: Option<Option<i64>> = c.query_row("SELECT joint FROM chore_logs WHERE id=?1", [id], |r| r.get(0)).optional()?;
    match joint {
        None => Ok(Vec::new()),
        Some(None) => Ok(vec![(id, c.query_row("SELECT user_id FROM chore_logs WHERE id=?1", [id], |r| r.get(0))?)]),
        Some(Some(j)) => c.prepare("SELECT id,user_id FROM chore_logs WHERE joint=?1 ORDER BY id")?.query_map([j], |r| Ok((r.get(0)?, r.get(1)?)))?.collect(),
    }
}

/// Changes who did a logged chore and on which day, keeping the rows of the people who stay.
fn regroup(c: &Connection, id: i64, day: &str, people: &[i64]) -> rusqlite::Result<bool> {
    let rows = group(c, id)?;
    let Some(&(first, _)) = rows.first() else { return Ok(false) };
    let chore: i64 = c.query_row("SELECT chore_id FROM chore_logs WHERE id=?1", [first], |r| r.get(0))?;
    let tx = c.unchecked_transaction()?;
    let mut kept: Vec<i64> = rows.iter().filter(|(_, u)| people.contains(u)).map(|(i, _)| *i).collect();
    for &u in people.iter().filter(|u| !rows.iter().any(|(_, r)| r == *u)) {
        tx.execute("INSERT INTO chore_logs(chore_id,user_id,day) VALUES(?1,?2,?3)", params![chore, u, day])?;
        kept.push(tx.last_insert_rowid());
    }
    let anchor = kept.iter().min().copied().unwrap_or(first);
    for (gone, _) in rows.iter().filter(|(_, u)| !people.contains(u)) {
        // A plan marked done through this row stays done.
        tx.execute("UPDATE chore_plans SET log_id=?2 WHERE log_id=?1", params![gone, anchor])?;
        tx.execute("DELETE FROM chore_logs WHERE id=?1", [gone])?;
    }
    for k in &kept {
        tx.execute("UPDATE chore_logs SET day=?2 WHERE id=?1", params![k, day])?;
    }
    link(&tx, &kept)?;
    tx.commit()?;
    Ok(true)
}

fn valid_day(c: &Connection, day: Option<&str>) -> rusqlite::Result<Option<String>> {
    match day {
        Some(d) => c.query_row("SELECT date(?1)", [d], |r| r.get(0)),
        None => Ok(None),
    }
}

pub async fn log_chore(State(db): State<Db>, h: HeaderMap, Path(id): Path<i64>, F(pairs): F<Vec<(String, String)>>) -> R {
    let c = lock(&db);
    let me = require_user!(c, h);
    let f = log_form(pairs);
    let day = match valid_day(&c, f.day.as_deref())? {
        Some(d) => d,
        None => today(&c)?,
    };
    let mut people = house_people(&c, &f.people)?;
    if people.is_empty() {
        people.push(me.id);
    }
    log_people(&c, id, &day, &people)?;
    let m = month(&c, Some(&f.month))?;
    let ok = if f.day.is_some() { "chore_logged_day" } else { "chore_logged" };
    Ok(Redirect::to(&format!("/?month={m}&tab=tasks&day={day}&ok={ok}")).into_response())
}

pub async fn update_log(State(db): State<Db>, h: HeaderMap, Path(id): Path<i64>, F(pairs): F<Vec<(String, String)>>) -> R {
    let c = lock(&db);
    require_user!(c, h);
    let f = log_form(pairs);
    let people = house_people(&c, &f.people)?;
    if people.is_empty() {
        return bad("Marca al menos a una persona.");
    }
    let Some(day) = valid_day(&c, f.day.as_deref())? else { return bad("Revisa la fecha.") };
    regroup(&c, id, &day, &people)?;
    to_tasks(&month(&c, Some(&f.month))?, &day, "log_updated")
}

pub async fn delete_log(State(db): State<Db>, h: HeaderMap, Path(id): Path<i64>, F(pairs): F<Vec<(String, String)>>) -> R {
    let c = lock(&db);
    require_user!(c, h);
    let f = log_form(pairs);
    for (row, _) in group(&c, id)? {
        c.execute("DELETE FROM chore_logs WHERE id=?1", [row])?;
    }
    let m = month(&c, Some(&f.month))?;
    let day = f.day.map(|d| format!("&day={d}")).unwrap_or_default();
    Ok(Redirect::to(&format!("/?month={m}&tab=tasks{day}&ok=log_deleted")).into_response())
}

#[derive(Deserialize)]
pub struct StarterF {
    index: usize,
    month: String,
}

pub async fn add_starter(State(db): State<Db>, h: HeaderMap, F(f): F<StarterF>) -> R {
    let c = lock(&db);
    require_user!(c, h);
    if let Some((name, icon, color, every)) = STARTERS.get(f.index) {
        c.execute("INSERT INTO chores(name,icon,color,every_days) VALUES(?1,?2,?3,?4)", params![name, icon, color, every])?;
    }
    back(&month(&c, Some(&f.month))?, Some("tasks"), "chore_added")
}

#[derive(Deserialize)]
pub struct PlanF {
    day: String,
    assignee: Option<String>, // "" = anyone
    month: String,
}

fn to_tasks(m: &str, day: &str, ok: &str) -> R {
    Ok(Redirect::to(&format!("/?month={m}&tab=tasks&day={day}&ok={ok}")).into_response())
}

pub async fn plan_chore(State(db): State<Db>, h: HeaderMap, Path(id): Path<i64>, F(f): F<PlanF>) -> R {
    let c = lock(&db);
    let me = require_user!(c, h);
    let Some(day) = c.query_row("SELECT date(?1)", [&f.day], |r| r.get::<_, Option<String>>(0))? else { return bad("Fecha no válida") };
    let assignee = f.assignee.as_deref().and_then(|a| a.parse::<i64>().ok());
    let added = c.execute(
        "INSERT INTO chore_plans(chore_id,day,assignee_id)
         SELECT id,?2,(SELECT id FROM users WHERE id=?3) FROM chores WHERE id=?1",
        params![id, day, assignee],
    )?;
    if added > 0 {
        notify::planned(&c, &me, id, &day, assignee);
    }
    to_tasks(&month(&c, Some(&f.month))?, &day, "plan_added")
}

#[derive(Deserialize)]
pub struct PlanCtx {
    month: String,
    day: Option<String>,
}

fn plan_back(c: &Connection, f: &PlanCtx, ok: &str) -> R {
    let day = f.day.as_deref().filter(|d| d.len() == 10).unwrap_or("");
    to_tasks(&month(c, Some(&f.month))?, day, ok)
}

pub async fn take_plan(State(db): State<Db>, h: HeaderMap, Path(id): Path<i64>, F(f): F<PlanCtx>) -> R {
    let c = lock(&db);
    let me = require_user!(c, h);
    c.execute("UPDATE chore_plans SET assignee_id=?2 WHERE id=?1 AND assignee_id IS NULL", params![id, me.id])?;
    plan_back(&c, &f, "plan_taken")
}

pub async fn complete_plan(State(db): State<Db>, h: HeaderMap, Path(id): Path<i64>, F(f): F<PlanCtx>) -> R {
    let c = lock(&db);
    let me = require_user!(c, h);
    let plan: Option<(i64, String)> = c
        .query_row("SELECT chore_id, date('now','localtime') FROM chore_plans WHERE id=?1 AND log_id IS NULL", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if let Some((chore, day)) = plan {
        c.execute("INSERT INTO chore_logs(chore_id,user_id,day) VALUES(?1,?2,?3)", params![chore, me.id, day])?;
        c.execute("UPDATE chore_plans SET log_id=?2, assignee_id=COALESCE(assignee_id,?3) WHERE id=?1", params![id, c.last_insert_rowid(), me.id])?;
    }
    plan_back(&c, &f, "chore_logged")
}

pub async fn delete_plan(State(db): State<Db>, h: HeaderMap, Path(id): Path<i64>, F(f): F<PlanCtx>) -> R {
    let c = lock(&db);
    require_user!(c, h);
    c.execute("DELETE FROM chore_plans WHERE id=?1", [id])?;
    plan_back(&c, &f, "plan_deleted")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn house() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c);
        c.execute("INSERT INTO users(id,name,pass,token) VALUES(1,'Ana','x','a'),(2,'Leo','x','b'),(3,'Eva','x','c')", []).unwrap();
        c.execute("INSERT INTO chores(id,name,icon,color) VALUES(7,'Fregar','sparkles','#2f6bff')", []).unwrap();
        c
    }

    fn people(c: &Connection, id: i64) -> Vec<i64> {
        let mut p: Vec<i64> = group(c, id).unwrap().into_iter().map(|(_, u)| u).collect();
        p.sort();
        p
    }

    #[test]
    fn done_together_and_changed() {
        let c = house();
        let solo = log_people(&c, 7, "2026-12-01", &[1]).unwrap().unwrap();
        assert_eq!(c.query_row("SELECT joint FROM chore_logs WHERE id=?1", [solo], |r| r.get::<_, Option<i64>>(0)).unwrap(), None);
        assert_eq!(log_people(&c, 99, "2026-12-01", &[1]).unwrap(), None);

        let both = log_people(&c, 7, "2026-12-02", &[1, 2]).unwrap().unwrap();
        assert_eq!(people(&c, both), [1, 2]);
        c.execute("INSERT INTO chore_plans(chore_id,day,log_id) VALUES(7,'2026-12-02',?1)", [both]).unwrap();

        // Ana leaves, Eva joins, and it moves a day: the plan it closed stays closed.
        assert!(regroup(&c, both, "2026-12-03", &[2, 3]).unwrap());
        let left = group(&c, both + 1).unwrap();
        assert_eq!(people(&c, left[0].0), [2, 3]);
        let plan: Option<i64> = c.query_row("SELECT log_id FROM chore_plans", [], |r| r.get(0)).unwrap();
        assert_eq!(plan, Some(left[0].0));
        let days: i64 = c.query_row("SELECT COUNT(*) FROM chore_logs WHERE day='2026-12-03'", [], |r| r.get(0)).unwrap();
        assert_eq!(days, 2);

        // Down to one person it is no longer joint; a solo log can gain people.
        assert!(regroup(&c, left[0].0, "2026-12-03", &[3]).unwrap());
        assert_eq!(c.query_row("SELECT COUNT(*) FROM chore_logs WHERE joint IS NOT NULL", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert!(regroup(&c, solo, "2026-12-01", &[1, 3]).unwrap());
        assert_eq!(people(&c, solo), [1, 3]);
        assert!(!regroup(&c, 999, "2026-12-01", &[1]).unwrap());
    }
}
