//! What goes to the encrypted copy in the cloud, and what stays on this computer
//! (docs/decisions/0047-an-encrypted-copy-in-supabase.md).
//!
//! Migration 20 has three triggers for each copied table. They note which record changed in
//! `cloud_outbox`, in the same transaction, whoever makes the change: the daemon, the CLI on its own, a
//! cascade, or a migration. A table that's added later needs a place in one of the two lists here, and
//! triggers of its own if it's copied. The tests below fail until it has them.

/// A table whose records are copied.
pub struct Copied {
    pub table: &'static str,
    /// The primary key, which names a record.
    pub key: &'static [&'static str],
    /// Columns that only mean something on this computer.
    pub left_out: &'static [&'static str],
    /// Which of its records, if not all.
    pub only: Option<&'static str>,
}

const fn whole(table: &'static str, key: &'static [&'static str]) -> Copied {
    Copied {
        table,
        key,
        left_out: &[],
        only: None,
    }
}

pub const COPIED: &[Copied] = &[
    whole("conversations", &["id"]),
    whole("messages", &["conversation_id", "seq"]),
    whole("goals", &["id"]),
    whole("tasks", &["id"]),
    whole("events", &["id"]),
    whole("routines", &["id"]),
    whole("blocks", &["id"]),
    whole("proposals", &["number"]),
    whole("plan_review", &["only"]),
    whole("plan_known", &["item"]),
    whole("audit_log", &["id"]),
    Copied {
        table: "integrations",
        key: &["name"],
        // How reading it went from here. They'd be sent every half an hour, too.
        left_out: &["last_refresh", "problem"],
        // Mail reads the Mail app of this computer.
        only: Some("name <> 'mail'"),
    },
    whole("account_calendars", &["integration", "id"]),
];

/// Tables that stay here, and why.
pub const KEPT: &[(&str, &str)] = &[
    ("mail_account", "an account in this computer's Mail app"),
    ("devices", "a device is paired with one computer"),
    ("push_subscriptions", "belongs to a device that's paired here"),
    ("backup_state", "how the backups of this computer went"),
    ("plan_calendar", "only one computer may write to the calendar"),
    ("block_copies", "goes with plan_calendar"),
    ("cloud_copy", "the copy itself"),
    ("cloud_outbox", "the copy itself"),
    ("cloud_batch", "the copy itself"),
    ("cloud_sent", "the copy itself"),
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use rusqlite::Connection;

    use super::super::Database;
    use super::*;

    fn names(db: &Connection, sql: &str) -> BTreeSet<String> {
        let mut statement = db.prepare(sql).unwrap();
        let rows = statement.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn outbox(db: &Connection) -> Vec<(String, String)> {
        let mut statement = db
            .prepare("SELECT kind, key FROM cloud_outbox ORDER BY change")
            .unwrap();
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn be(db: &Connection, state: &str) {
        db.execute("UPDATE cloud_copy SET state = ?1", [state]).unwrap();
        db.execute("DELETE FROM cloud_outbox", []).unwrap();
    }

    fn entry(kind: &str, key: &str) -> (String, String) {
        (kind.into(), key.into())
    }

    #[test]
    fn every_table_is_copied_or_kept_on_purpose() {
        let database = Database::open_in_memory().unwrap();
        let db = database.db();
        let all = names(
            &db,
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        );
        let copied = COPIED.iter().map(|copied| copied.table);
        let decided: Vec<_> = copied.chain(KEPT.iter().map(|(table, _)| *table)).collect();
        let listed: BTreeSet<String> = decided.iter().map(|table| table.to_string()).collect();
        assert_eq!(listed.len(), decided.len(), "a table is listed twice");
        assert_eq!(all, listed, "say in sqlite/cloud.rs whether a new table is copied");
    }

    #[test]
    fn the_lists_say_what_the_tables_are_like() {
        let database = Database::open_in_memory().unwrap();
        let db = database.db();
        for copied in COPIED {
            let table = copied.table;
            let key = format!("SELECT name FROM pragma_table_info('{table}') WHERE pk > 0");
            let key = names(&db, &key);
            let listed: BTreeSet<String> = copied.key.iter().map(|column| column.to_string()).collect();
            assert_eq!(key, listed, "the primary key of {table}");
            // They become JSON, which has no bytes.
            let bytes = format!("SELECT name FROM pragma_table_info('{table}') WHERE type NOT IN ('TEXT', 'INTEGER')");
            assert_eq!(names(&db, &bytes), BTreeSet::new(), "{table}");
            // What isn't copied has to be able to be missing.
            let optional = format!("SELECT name FROM pragma_table_info('{table}') WHERE \"notnull\" = 0");
            let optional = names(&db, &optional);
            assert!(copied.left_out.iter().all(|column| optional.contains(*column)));
        }
    }

    /// What the triggers of a table have to be, from the list.
    fn trigger(copied: &Copied, verb: &str, rows: &[&str]) -> String {
        let table = copied.table;
        let keys: Vec<_> = rows
            .iter()
            .map(|row| {
                let columns: Vec<_> = copied.key.iter().map(|column| format!("{row}.{column}")).collect();
                format!("json_array({})", columns.join(", "))
            })
            .collect();
        let only = copied.only.map(|only| format!(" AND {}.{only}", rows.last().unwrap()));
        let entries: Vec<_> = keys.iter().map(|key| format!("SELECT '{table}', {key}")).collect();
        format!(
            "CREATE TRIGGER cloud_{table}_{verb} AFTER {} ON {table}
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken'){}
BEGIN
    DELETE FROM cloud_outbox WHERE kind = '{table}' AND key IN ({});
    INSERT INTO cloud_outbox (kind, key) {};
END",
            verb.to_uppercase(),
            only.unwrap_or_default(),
            keys.join(", "),
            entries.join(" UNION "),
        )
    }

    /// A migration that makes a table again, as SQLite sometimes needs, drops its triggers without a word.
    #[test]
    fn every_copied_table_has_its_triggers_after_all_migrations() {
        let database = Database::open_in_memory().unwrap();
        let db = database.db();
        let mut expected = BTreeSet::from(["cloud_read_only".to_string()]);
        for copied in COPIED {
            for (verb, rows) in [
                ("insert", &["NEW"][..]),
                ("update", &["OLD", "NEW"]),
                ("delete", &["OLD"]),
            ] {
                let name = format!("cloud_{}_{verb}", copied.table);
                let sql: Option<String> = db
                    .query_row(
                        "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
                        [&name],
                        |row| row.get(0),
                    )
                    .ok();
                assert_eq!(sql, Some(trigger(copied, verb, rows)), "{name}");
                expected.insert(name);
            }
        }
        assert_eq!(
            names(&db, "SELECT name FROM sqlite_master WHERE type = 'trigger'"),
            expected
        );
    }

    /// The words after this one in `text`, each time that it comes, in lower case.
    fn after<'a>(text: &'a str, phrase: &'a str) -> impl Iterator<Item = String> + 'a {
        text.split(phrase).skip(1).map(|rest| {
            let rest = rest.trim_start();
            let end = rest.find(|c: char| !c.is_ascii_lowercase() && c != '_');
            rest[..end.unwrap_or(rest.len())].to_string()
        })
    }

    /// The tables that some SQL replaces rows in.
    fn replaced(text: &str) -> Vec<String> {
        let words: Vec<_> = text.split_whitespace().collect();
        let text = words.join(" ").to_lowercase();
        let found = after(&text, "replace into ").chain(after(&text, "update or replace "));
        found.collect()
    }

    fn sources(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path
                    .file_name()
                    .is_none_or(|name| name != "target" && name != "node_modules")
                {
                    sources(&path, found);
                }
            } else if path.extension().is_some_and(|ending| ending == "rs" || ending == "sql") {
                found.push(path);
            }
        }
    }

    /// `INSERT OR REPLACE` deletes the row that's in the way without running its delete trigger, so the
    /// copy would keep it. An upsert (`ON CONFLICT … DO UPDATE`) doesn't.
    #[test]
    fn nothing_replaces_rows_of_a_copied_table() {
        assert_eq!(
            replaced("INSERT OR\n  REPLACE INTO tasks (id) …; update or replace goals SET"),
            ["tasks", "goals"]
        );
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        sources(&workspace.join("crates"), &mut files);
        sources(&workspace.join("apps/desktop/src-tauri"), &mut files);
        assert!(files.len() > 100, "the code wasn't found");
        let mut all = Vec::new();
        for file in files {
            // This one has examples.
            if file.ends_with("sqlite/cloud.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap();
            for table in replaced(&text) {
                let is_copied = COPIED.iter().any(|copied| copied.table == table);
                assert!(!is_copied, "{} replaces rows of {table}", file.display());
                all.push(table);
            }
            let rule = text.to_lowercase().contains("on conflict replace");
            assert!(!rule, "{} has a table that replaces rows", file.display());
        }
        all.sort();
        assert_eq!(
            all,
            ["cloud_copy", "push_subscriptions"],
            "those that are known, so the search works"
        );
    }

    #[test]
    fn a_change_is_noted_with_what_it_takes_along() {
        let database = Database::open_in_memory().unwrap();
        let mut db = database.db();
        let conversation = "INSERT INTO conversations (id, title, source, created_at, updated_at)
             VALUES ('c', 'Exam', 'cli', '', '');
             INSERT INTO messages (conversation_id, seq, role, content, created_at) VALUES ('c', 0, 'user', '[]', '');
             INSERT INTO audit_log (at, conversation_id, tool, input, outcome) VALUES ('', 'c', 'x', '{}', 'ok');";
        db.execute_batch(conversation).unwrap();
        assert_eq!(outbox(&db), [], "it costs nothing while it's off");

        be(&db, "on");
        db.execute_batch("UPDATE conversations SET title = 'a'; UPDATE conversations SET title = 'b';")
            .unwrap();
        assert_eq!(outbox(&db), [entry("conversations", r#"["c"]"#)], "once, however often");
        let change = |db: &Connection| -> i64 {
            db.query_row("SELECT max(change) FROM cloud_outbox", [], |row| row.get(0))
                .unwrap()
        };
        let first = change(&db);
        db.execute("UPDATE conversations SET title = 'c'", []).unwrap();
        assert!(change(&db) > first, "a change during a send is another change");

        be(&db, "on");
        db.execute("DELETE FROM conversations", []).unwrap();
        let mut gone = outbox(&db);
        gone.sort();
        assert_eq!(
            gone,
            [
                entry("audit_log", "[1]"),
                entry("conversations", r#"["c"]"#),
                entry("messages", r#"["c",0]"#),
            ],
            "its messages went with it, and the log lost its link"
        );

        be(&db, "on");
        let tx = db.transaction().unwrap();
        tx.execute("INSERT OR IGNORE INTO plan_known (item) VALUES ('task a')", [])
            .unwrap();
        drop(tx);
        assert_eq!(outbox(&db), [], "what's rolled back never happened");

        // A new key is another record, and the old one is gone.
        db.execute_batch("INSERT INTO plan_known VALUES ('task a'); DELETE FROM cloud_outbox;")
            .unwrap();
        db.execute("UPDATE plan_known SET item = 'task b'", []).unwrap();
        assert_eq!(
            outbox(&db),
            [
                entry("plan_known", r#"["task a"]"#),
                entry("plan_known", r#"["task b"]"#)
            ]
        );

        be(&db, "on");
        db.execute_batch(
            "INSERT INTO integrations (name, connected) VALUES ('mail', 1), ('google', 1);
             INSERT INTO mail_account (integration, id, name, is_outlook) VALUES ('mail', 'x', 'x', 0);
             DELETE FROM integrations WHERE name = 'mail';",
        )
        .unwrap();
        assert_eq!(outbox(&db), [entry("integrations", r#"["google"]"#)], "mail stays here");
    }

    #[test]
    fn once_another_computer_has_taken_over_nothing_copied_can_change() {
        let database = Database::open_in_memory().unwrap();
        let db = database.db();
        let fill = "INSERT INTO goals (id, title, created_at, updated_at) VALUES ('g', 'Pass', '', '');
             INSERT INTO plan_known VALUES ('task a');";
        db.execute_batch(fill).unwrap();
        be(&db, "taken");
        for change in [
            "UPDATE goals SET title = 'x'",
            "DELETE FROM goals",
            "INSERT INTO goals (id, title, created_at, updated_at) VALUES ('h', 'x', '', '')",
            "INSERT OR IGNORE INTO plan_known VALUES ('task b')",
            "INSERT INTO plan_review (only, calls) VALUES (1, 1) ON CONFLICT (only) DO UPDATE SET calls = 1",
        ] {
            let refused = db.execute(change, []).unwrap_err().to_string();
            assert!(
                refused.contains("another computer has taken over"),
                "{change}: {refused}"
            );
        }
        let left: (String, i64, i64) = db
            .query_row(
                "SELECT (SELECT title FROM goals), (SELECT count(*) FROM plan_known), (SELECT calls FROM plan_review)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(left, ("Pass".into(), 1, 0));
        // What belongs to this computer still can.
        db.execute("UPDATE backup_state SET problem = 'x'", []).unwrap();
    }
}
