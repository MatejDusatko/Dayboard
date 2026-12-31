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
}

fn normal() -> String {
    "normal".into()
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
    let m: usize = s[5..7].parse().unwrap_or(0);
    let d: u32 = s[8..].parse().unwrap_or(0);
    let leap = y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let days = [
        0,
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    y > 0 && m > 0 && m <= 12 && d > 0 && d <= days[m]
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
        Ok(())
    }
}

fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
      CREATE TABLE IF NOT EXISTS tasks (
        id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL, notes TEXT NOT NULL,
        priority TEXT NOT NULL, due TEXT, done INTEGER NOT NULL, created INTEGER NOT NULL
      );",
    )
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
    })
}

fn list(conn: &Connection) -> rusqlite::Result<Vec<Task>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id,title,notes,priority,due,done,created FROM tasks ORDER BY id DESC",
    )?;
    let rows = stmt.query_map([], row)?;
    rows.collect()
}

fn find(conn: &Connection, id: i64) -> rusqlite::Result<Task> {
    conn.query_row(
        "SELECT id,title,notes,priority,due,done,created FROM tasks WHERE id=?1",
        [id],
        row,
    )
}

fn save(conn: &Connection, id: Option<i64>, input: TaskInput) -> rusqlite::Result<Task> {
    let title = input.title.trim();
    let id = if let Some(id) = id {
        let n = conn.execute(
            "UPDATE tasks SET title=?1,notes=?2,priority=?3,due=?4,done=?5 WHERE id=?6",
            params![
                title,
                input.notes,
                input.priority,
                input.due,
                input.done,
                id
            ],
        )?;
        if n == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        id
    } else {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        conn.execute(
            "INSERT INTO tasks(title,notes,priority,due,done,created) VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                title,
                input.notes,
                input.priority,
                input.due,
                input.done,
                now
            ],
        )?;
        conn.last_insert_rowid()
    };
    find(conn, id)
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
}
