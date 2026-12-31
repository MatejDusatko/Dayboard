use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

type Db = Arc<Mutex<Connection>>;

#[derive(Debug, Serialize, Deserialize)]
struct Task {
    id: i64,
    title: String,
    notes: String,
    priority: String,
    due: Option<String>,
    done: bool,
    recurrence: String,
    created: i64,
}

#[derive(Debug, Deserialize)]
struct TaskInput {
    title: String,
    #[serde(default)]
    notes: String,
    #[serde(default = "normal")]
    priority: String,
    due: Option<String>,
    #[serde(default)]
    done: bool,
    #[serde(default = "once")]
    recurrence: String,
}

fn once() -> String {
    "none".into()
}

fn normal() -> String {
    "normal".into()
}

fn month_days(y: u32, m: u32) -> u32 {
    match m {
        2 if y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400)) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    }
}

fn valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return false;
    }
    let y: u32 = s[..4].parse().unwrap_or(0);
    let m: u32 = s[5..7].parse().unwrap_or(0);
    let d: u32 = s[8..].parse().unwrap_or(0);
    y > 0 && d > 0 && d <= month_days(y, m)
}

fn next_date(date: &str, recurrence: &str, anchor: u32) -> Option<String> {
    if !valid_date(date) {
        return None;
    }
    let mut y: u32 = date[..4].parse().ok()?;
    let mut m: u32 = date[5..7].parse().ok()?;
    let mut d: u32 = date[8..].parse().ok()?;
    match recurrence {
        "monthly" => {
            m += 1;
            if m > 12 {
                m = 1;
                y += 1;
            }
            d = anchor.clamp(1, month_days(y, m));
        }
        "daily" | "weekly" => {
            let count = if recurrence == "daily" { 1 } else { 7 };
            for _ in 0..count {
                d += 1;
                if d > month_days(y, m) {
                    d = 1;
                    m += 1;
                    if m > 12 {
                        m = 1;
                        y += 1;
                    }
                }
            }
        }
        _ => return None,
    }
    (y <= 9999).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

fn day_of_month(date: Option<&str>) -> Option<u32> {
    date.filter(|d| valid_date(d))
        .and_then(|d| d[8..].parse().ok())
}

impl TaskInput {
    fn validate(&self) -> Result<(), &'static str> {
        if self.title.trim().is_empty() || self.title.chars().count() > 160 {
            return Err("Title must contain 1–160 characters.");
        }
        if self.notes.chars().count() > 4000 {
            return Err("Notes are too long.");
        }
        if !matches!(self.priority.as_str(), "low" | "normal" | "high") {
            return Err("Invalid priority.");
        }
        if self.due.as_deref().is_some_and(|s| !valid_date(s)) {
            return Err("Due date must be a valid YYYY-MM-DD date.");
        }
        if !matches!(
            self.recurrence.as_str(),
            "none" | "daily" | "weekly" | "monthly"
        ) {
            return Err("Invalid recurrence.");
        }
        if self.recurrence != "none" && self.due.is_none() {
            return Err("Recurring tasks need a due date.");
        }
        Ok(())
    }
}

fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS tasks (
           id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL, notes TEXT NOT NULL,
           priority TEXT NOT NULL, due TEXT, done INTEGER NOT NULL, created INTEGER NOT NULL,
           recurrence TEXT NOT NULL DEFAULT 'none', repeat_anchor INTEGER,
           spawned INTEGER NOT NULL DEFAULT 0
         );",
    )?;
    // Upgrade databases created by earlier releases without changing existing tasks.
    let mut stmt = conn.prepare("PRAGMA table_info(tasks)")?;
    let columns = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    for (name, sql) in [
        (
            "recurrence",
            "ALTER TABLE tasks ADD COLUMN recurrence TEXT NOT NULL DEFAULT 'none'",
        ),
        (
            "repeat_anchor",
            "ALTER TABLE tasks ADD COLUMN repeat_anchor INTEGER",
        ),
        (
            "spawned",
            "ALTER TABLE tasks ADD COLUMN spawned INTEGER NOT NULL DEFAULT 0",
        ),
    ] {
        if !columns.iter().any(|c| c == name) {
            conn.execute_batch(sql)?;
        }
    }
    Ok(())
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: r.get(0)?,
        title: r.get(1)?,
        notes: r.get(2)?,
        priority: r.get(3)?,
        due: r.get(4)?,
        done: r.get(5)?,
        created: r.get(6)?,
        recurrence: r.get(7)?,
    })
}

fn list(conn: &Connection) -> rusqlite::Result<Vec<Task>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id,title,notes,priority,due,done,created,recurrence FROM tasks ORDER BY id DESC",
    )?;
    let rows = stmt.query_map([], row)?;
    rows.collect()
}

fn find(conn: &Connection, id: i64) -> rusqlite::Result<Task> {
    conn.query_row(
        "SELECT id,title,notes,priority,due,done,created,recurrence FROM tasks WHERE id=?1",
        [id],
        row,
    )
}

fn save(conn: &Connection, id: Option<i64>, input: TaskInput) -> rusqlite::Result<Task> {
    let tx = conn.unchecked_transaction()?;
    let title = input.title.trim();
    let anchor = day_of_month(input.due.as_deref());
    let id = if let Some(id) = id {
        let old = find(&tx, id)?;
        let (old_anchor, spawned): (Option<u32>, bool) = tx.query_row(
            "SELECT repeat_anchor,spawned FROM tasks WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let anchor = if old.due == input.due && old.recurrence == input.recurrence {
            old_anchor.or(anchor)
        } else {
            anchor
        };
        tx.execute(
            "UPDATE tasks SET title=?1,notes=?2,priority=?3,due=?4,done=?5,recurrence=?6,repeat_anchor=?7 WHERE id=?8",
            params![title,input.notes,input.priority,input.due,input.done,input.recurrence,anchor,id],
        )?;
        // Generate one successor per occurrence, even if it is reopened and completed again.
        if !old.done && input.done && !spawned && input.recurrence != "none" {
            if let Some(next) = input
                .due
                .as_deref()
                .and_then(|d| next_date(d, &input.recurrence, anchor.unwrap_or(1)))
            {
                let now = timestamp();
                tx.execute(
                    "INSERT INTO tasks(title,notes,priority,due,done,created,recurrence,repeat_anchor)
                     VALUES (?1,?2,?3,?4,0,?5,?6,?7)",
                    params![title,input.notes,input.priority,next,now,input.recurrence,anchor],
                )?;
                tx.execute("UPDATE tasks SET spawned=1 WHERE id=?1", [id])?;
            }
        }
        id
    } else {
        tx.execute(
            "INSERT INTO tasks(title,notes,priority,due,done,created,recurrence,repeat_anchor)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                title,
                input.notes,
                input.priority,
                input.due,
                input.done,
                timestamp(),
                input.recurrence,
                anchor
            ],
        )?;
        tx.last_insert_rowid()
    };
    let task = find(&tx, id)?;
    tx.commit()?;
    Ok(task)
}

fn timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error":message}))).into_response()
}

async fn db_call<T, F>(db: Db, f: F) -> Response
where
    T: Serialize + Send + 'static,
    F: FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
{
    match tokio::task::spawn_blocking(move || {
        let conn = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
        f(&conn)
    })
    .await
    {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(rusqlite::Error::QueryReturnedNoRows)) => {
            error(StatusCode::NOT_FOUND, "Task not found.")
        }
        _ => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not access task storage.",
        ),
    }
}

async fn get_tasks(State(db): State<Db>) -> Response {
    db_call(db, list).await
}

async fn create(State(db): State<Db>, Json(input): Json<TaskInput>) -> Response {
    if let Err(e) = input.validate() {
        return error(StatusCode::BAD_REQUEST, e);
    }
    db_call(db, move |c| save(c, None, input)).await
}

async fn update(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(input): Json<TaskInput>,
) -> Response {
    if let Err(e) = input.validate() {
        return error(StatusCode::BAD_REQUEST, e);
    }
    db_call(db, move |c| save(c, Some(id), input)).await
}

async fn remove(State(db): State<Db>, Path(id): Path<i64>) -> Response {
    db_call(db, move |c| {
        if c.execute("DELETE FROM tasks WHERE id=?1", [id])? == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(json!({"ok":true}))
    })
    .await
}

fn app(db: Db) -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { axum::response::Html(include_str!("../web/index.html")) }),
        )
        .route(
            "/app.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("../web/app.css"),
                )
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../web/app.js"),
                )
            }),
        )
        .route("/api/tasks", get(get_tasks).post(create))
        .route("/api/tasks/{id}", axum::routing::put(update).delete(remove))
        .layer(DefaultBodyLimit::max(16384))
        .with_state(db)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::var_os("DAYBOARD_DB").unwrap_or_else(|| "dayboard.sqlite3".into());
    let conn = Connection::open(path)?;
    init(&conn)?;
    let address = std::env::var("DAYBOARD_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(&address).await?;
    println!("Dayboard is running at http://{}", listener.local_addr()?);
    axum::serve(listener, app(Arc::new(Mutex::new(conn))))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input() -> TaskInput {
        TaskInput {
            title: " Plan week ".into(),
            notes: "".into(),
            priority: "high".into(),
            due: Some("2028-02-29".into()),
            done: false,
            recurrence: "none".into(),
        }
    }
    #[test]
    fn dates() {
        assert!(valid_date("2028-02-29"));
        assert!(!valid_date("2027-02-29"));
        assert!(!valid_date("2026-13-01"));
        assert!(!valid_date("2026-02-31"));
        assert!(!valid_date("ééééé"));
    }
    #[test]
    fn validation() {
        let mut i = input();
        assert!(i.validate().is_ok());
        i.title = "  ".into();
        assert!(i.validate().is_err());
        i.title = "Task".into();
        i.priority = "urgent".into();
        assert!(i.validate().is_err());
    }
    #[test]
    fn lifecycle() {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        let task = save(&c, None, input()).unwrap();
        assert_eq!(task.title, "Plan week");
        assert_eq!(list(&c).unwrap().len(), 1);
        let mut i = input();
        i.done = true;
        assert!(save(&c, Some(task.id), i).unwrap().done);
        c.execute("DELETE FROM tasks WHERE id=?1", [task.id])
            .unwrap();
        assert!(find(&c, task.id).is_err());
    }
    #[tokio::test]
    async fn api_lifecycle() {
        use axum::{
            body::{to_bytes, Body},
            http::Request,
        };
        use tower::ServiceExt;
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        let router = app(Arc::new(Mutex::new(conn)));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/tasks")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Test","priority":"high"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let task: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let id = task["id"].as_i64().unwrap();
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/tasks/{id}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Test","done":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/tasks/{id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = router
            .oneshot(
                Request::builder()
                    .uri("/api/tasks")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(&body[..], b"[]");
    }
    #[test]
    fn recurring_dates_keep_monthly_anchor() {
        assert_eq!(
            next_date("2028-01-31", "monthly", 31).as_deref(),
            Some("2028-02-29")
        );
        assert_eq!(
            next_date("2028-02-29", "monthly", 31).as_deref(),
            Some("2028-03-31")
        );
        assert_eq!(
            next_date("2027-12-29", "weekly", 29).as_deref(),
            Some("2028-01-05")
        );
        assert_eq!(
            next_date("2028-02-28", "daily", 28).as_deref(),
            Some("2028-02-29")
        );
    }

    #[test]
    fn recurring_completion_creates_one_successor() {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        let mut i = input();
        i.due = Some("2027-01-31".into());
        i.recurrence = "monthly".into();
        let first = save(&c, None, i).unwrap();
        let mut complete = input();
        complete.due = Some("2027-01-31".into());
        complete.recurrence = "monthly".into();
        complete.done = true;
        save(&c, Some(first.id), complete).unwrap();
        let tasks = list(&c).unwrap();
        assert_eq!(tasks.len(), 2);
        let next = &tasks[0];
        assert_eq!(next.due.as_deref(), Some("2027-02-28"));
        let mut feb = input();
        feb.due = next.due.clone();
        feb.recurrence = "monthly".into();
        feb.done = true;
        save(&c, Some(next.id), feb).unwrap();
        assert_eq!(list(&c).unwrap()[0].due.as_deref(), Some("2027-03-31"));
        let mut reopen = input();
        reopen.due = Some("2027-01-31".into());
        reopen.recurrence = "monthly".into();
        save(&c, Some(first.id), reopen).unwrap();
        let mut again = input();
        again.due = Some("2027-01-31".into());
        again.recurrence = "monthly".into();
        again.done = true;
        save(&c, Some(first.id), again).unwrap();
        assert_eq!(list(&c).unwrap().len(), 3);
    }

    #[test]
    fn upgrades_older_database() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE tasks (
            id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL, notes TEXT NOT NULL,
            priority TEXT NOT NULL, due TEXT, done INTEGER NOT NULL, created INTEGER NOT NULL);
            INSERT INTO tasks(title,notes,priority,done,created) VALUES ('Existing','','normal',0,1);"
        ).unwrap();
        init(&c).unwrap();
        init(&c).unwrap();
        let tasks = list(&c).unwrap();
        assert_eq!(tasks[0].title, "Existing");
        assert_eq!(tasks[0].recurrence, "none");
    }

    #[test]
    fn recurrence_requires_a_date() {
        let mut i = input();
        i.recurrence = "weekly".into();
        i.due = None;
        assert!(i.validate().is_err());
    }
}
