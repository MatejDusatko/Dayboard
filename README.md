<div align="center">

# Dayboard

**A local-first task workspace for planning your day.**

A responsive dashboard, a small Rust service, and SQLite storage.

</div>

---

## What you can do

- Create, edit, complete, and delete tasks with notes, priorities, and due dates.
- Switch between overview, today, upcoming, completed, and monthly calendar views.
- Schedule daily, weekly, or monthly tasks. Completing one creates its next occurrence.
- Search, filter by priority, and sort by date or priority.
- Track open tasks and completion progress at a glance.
- Add sample tasks to explore an empty workspace.
- Use the dashboard on desktop or mobile. Press **N** to create a task and **/** to search.

## Quick start

Install Rust and Cargo, then run from the project directory.

```sh
cargo run --release --locked
```

Open [http://127.0.0.1:8080](http://127.0.0.1:8080). Select **Add sample tasks** to explore the interface, or choose **New task** to start your own board.

Tasks are saved in `dayboard.sqlite3` in the working directory. Set `DAYBOARD_DB` to change the database path and `DAYBOARD_ADDR` to change the listening address.

```sh
DAYBOARD_DB=./my-tasks.sqlite3 DAYBOARD_ADDR=127.0.0.1:8080 cargo run --release --locked
```

## Project layout

```text
src/main.rs              Rust API, validation, and SQLite persistence
web/index.html           Dashboard structure
web/app.css              Responsive visual design
web/app.js               Dashboard interactions
.github/workflows/ci.yml  Automated checks
```

The web assets are embedded in the binary at build time. The server uses Axum and Tokio, with SQLite operations running on blocking worker threads. No separate database service or frontend build step is required.

## Calendar and recurring tasks

Open **Calendar** to browse months. Select a day number to create a task on that date, or select an existing task to edit it.

Choose a repeat interval and a due date in the task editor. Completing a recurring task creates one successor based on its due date. Reopening and completing the same occurrence does not create another successor. Monthly tasks keep their original day of the month, using the last day when a month is shorter.

Existing databases are upgraded automatically when the server starts. Existing tasks remain non-recurring until you edit them.

## API

| Method | Route | Purpose |
| --- | --- | --- |
| GET | `/api/tasks` | List tasks |
| POST | `/api/tasks` | Create a task |
| PUT | `/api/tasks/{id}` | Replace task details |
| DELETE | `/api/tasks/{id}` | Delete a task |

Example task body:

```json
{
  "title": "Plan the week",
  "notes": "Choose three priorities",
  "priority": "high",
  "due": "2027-01-04",
  "done": false,
  "recurrence": "weekly"
}
```

Recurrence is `none`, `daily`, `weekly`, or `monthly` and defaults to `none`. Recurring tasks require a due date. Priority is `low`, `normal`, or `high`. The due date can be null. Titles are required and limited to 160 characters, while notes are limited to 4,000 characters.

## Development

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked -- -D warnings
node --check web/app.js
```

The Rust tests cover date validation, task validation, and the storage lifecycle. CI runs the same checks on pushes and pull requests.

## License

MIT. See [LICENSE](LICENSE).

## AI assistance

AI tools were used for some parts of this repository, including documentation or code. I apologize for not making that clear earlier.

