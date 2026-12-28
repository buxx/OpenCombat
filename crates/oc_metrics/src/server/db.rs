use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::{
    comment::Comment,
    event::Event,
    report::{Report, TimedEvent},
};

/// Biggest identification text kept (version, os, arch)
const MAX_LABEL_SIZE: usize = 64;

/// Schema version (`PRAGMA user_version`) and the statements upgrading to it, in order
const MIGRATIONS: &[&str] = &[
    r#"
    CREATE TABLE reports (
        id TEXT PRIMARY KEY,
        received_at TEXT NOT NULL,
        version TEXT NOT NULL,
        os TEXT NOT NULL,
        arch TEXT NOT NULL,
        started_at TEXT NOT NULL,
        ended_at TEXT NOT NULL,
        duration_seconds INTEGER NOT NULL,
        -- success, code, signal, unknown, not_started
        exit_kind TEXT NOT NULL,
        -- exit code or signal
        exit_value INTEGER,
        -- why the game could not be started
        exit_error TEXT,
        output TEXT
    );
    CREATE INDEX reports_received_at ON reports(received_at);
    CREATE INDEX reports_version ON reports(version);

    CREATE TABLE events (
        report_id TEXT NOT NULL REFERENCES reports(id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        at TEXT NOT NULL,
        -- battle_started, battle_ended, error
        kind TEXT NOT NULL,
        -- solo, multiplayer_host, multiplayer_guest
        mode TEXT,
        mod_name TEXT,
        battle TEXT,
        scenario TEXT,
        map TEXT,
        -- finished, aborted, failed
        outcome TEXT,
        -- error message, or exit status of a failed battle
        message TEXT,
        PRIMARY KEY (report_id, position)
    );
    CREATE INDEX events_kind ON events(kind);
    "#,
    r#"
    CREATE TABLE comments (
        id TEXT PRIMARY KEY,
        received_at TEXT NOT NULL,
        version TEXT NOT NULL,
        os TEXT NOT NULL,
        arch TEXT NOT NULL,
        sent_at TEXT NOT NULL,
        text TEXT NOT NULL,
        -- commented battle, if any (solo, multiplayer_host, multiplayer_guest)
        mode TEXT,
        mod_name TEXT,
        battle TEXT,
        scenario TEXT,
        map TEXT,
        -- finished, aborted, failed (none: battle still running)
        outcome TEXT
    );
    CREATE INDEX comments_received_at ON comments(received_at);
    "#,
    // Summary queries: end of a battle (next `battle_ended` event of a report) and comments of
    // a scenario are found without scanning
    r#"
    CREATE INDEX events_report_kind_position ON events(report_id, kind, position);
    CREATE INDEX comments_scenario ON comments(mod_name, battle, scenario);
    "#,
];

pub struct Database {
    connection: Connection,
}

impl Database {
    /// Open (or create) the database file, upgrade its schema if needed
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        Self::setup(Connection::open(path)?)
    }

    pub fn in_memory() -> rusqlite::Result<Self> {
        Self::setup(Connection::open_in_memory()?)
    }

    fn setup(mut connection: Connection) -> rusqlite::Result<Self> {
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "foreign_keys", true)?;
        // Container root file system is read only (no temporary files folder)
        connection.pragma_update(None, "temp_store", "MEMORY")?;
        migrate(&mut connection)?;
        Ok(Self { connection })
    }

    /// Store `report`. False if it was already stored (same id).
    pub fn insert(
        &mut self,
        report: &Report,
        received_at: DateTime<Utc>,
    ) -> rusqlite::Result<bool> {
        let report = report.clone().bounded();
        let transaction = self.connection.transaction()?;
        let inserted = transaction.execute(
            "INSERT OR IGNORE INTO reports (id, received_at, version, os, arch, started_at, \
             ended_at, duration_seconds, exit_kind, exit_value, exit_error, output) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                report.id.to_string(),
                received_at.to_rfc3339(),
                label(&report.version),
                label(&report.os),
                label(&report.arch),
                report.started_at.to_rfc3339(),
                report.ended_at.to_rfc3339(),
                (report.ended_at - report.started_at).num_seconds(),
                report.exit.kind(),
                report.exit.value(),
                match &report.exit {
                    crate::report::Exit::NotStarted { error } => Some(error.as_str()),
                    _ => None,
                },
                report.output,
            ],
        )? == 1;

        if inserted {
            for (position, timed) in report.events.iter().enumerate() {
                insert_event(&transaction, &report, position, timed)?;
            }
        }
        transaction.commit()?;
        Ok(inserted)
    }

    /// Store `comment`. False if it was already stored (same id).
    pub fn insert_comment(
        &mut self,
        comment: &Comment,
        received_at: DateTime<Utc>,
    ) -> rusqlite::Result<bool> {
        let comment = comment.clone().bounded();
        let info = comment.battle.as_ref().map(|battle| &battle.info);
        let outcome = comment
            .battle
            .as_ref()
            .and_then(|battle| battle.outcome.as_ref())
            .map(|outcome| outcome.name());
        let inserted = self.connection.execute(
            "INSERT OR IGNORE INTO comments (id, received_at, version, os, arch, sent_at, text, \
             mode, mod_name, battle, scenario, map, outcome) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                comment.id.to_string(),
                received_at.to_rfc3339(),
                label(&comment.version),
                label(&comment.os),
                label(&comment.arch),
                comment.sent_at.to_rfc3339(),
                comment.text,
                info.map(|info| info.mode.name()),
                info.map(|info| info.mod_name.as_str()),
                info.map(|info| info.battle.as_str()),
                info.map(|info| info.scenario.as_str()),
                info.map(|info| info.map.as_str()),
                outcome,
            ],
        )? == 1;
        Ok(inserted)
    }

    pub fn comments_count(&self) -> rusqlite::Result<u64> {
        self.connection
            .query_row("SELECT COUNT(*) FROM comments", [], |row| row.get(0))
    }

    pub fn reports_count(&self) -> rusqlite::Result<u64> {
        self.connection
            .query_row("SELECT COUNT(*) FROM reports", [], |row| row.get(0))
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }
}

fn label(text: &str) -> &str {
    crate::report::tail(text, MAX_LABEL_SIZE)
}

fn insert_event(
    transaction: &Transaction,
    report: &Report,
    position: usize,
    timed: &TimedEvent,
) -> rusqlite::Result<()> {
    let (mut mode, mut mod_name, mut battle, mut scenario, mut map) =
        (None, None, None, None, None);
    let (mut outcome, mut message) = (None, None);
    match &timed.event {
        Event::BattleStarted(info) => {
            mode = Some(info.mode.name());
            mod_name = Some(info.mod_name.as_str());
            battle = Some(info.battle.as_str());
            scenario = Some(info.scenario.as_str());
            map = Some(info.map.as_str());
        }
        Event::BattleEnded {
            mode: mode_,
            outcome: outcome_,
        } => {
            mode = Some(mode_.name());
            outcome = Some(outcome_.name());
            if let crate::event::Outcome::Failed { status } = outcome_ {
                message = Some(status.as_str());
            }
        }
        Event::Error { message: message_ } => message = Some(message_.as_str()),
    }

    transaction.execute(
        "INSERT INTO events (report_id, position, at, kind, mode, mod_name, battle, scenario, \
         map, outcome, message) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            report.id.to_string(),
            position,
            timed.at.to_rfc3339(),
            timed.event.kind(),
            mode,
            mod_name,
            battle,
            scenario,
            map,
            outcome,
            message,
        ],
    )?;
    Ok(())
}

fn migrate(connection: &mut Connection) -> rusqlite::Result<()> {
    let version: usize = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .optional()?
        .unwrap_or(0);
    for (index, migration) in MIGRATIONS.iter().enumerate().skip(version) {
        let transaction = connection.transaction()?;
        transaction.execute_batch(migration)?;
        transaction.pragma_update(None, "user_version", index + 1)?;
        transaction.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;
    use crate::{
        event::{BattleInfo, Mode, Outcome},
        report::Exit,
    };

    fn report() -> Report {
        let at = Utc::now();
        Report {
            id: Uuid::new_v4(),
            version: "1.2.3".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            started_at: at,
            ended_at: at + chrono::Duration::seconds(90),
            exit: Exit::Code { code: 101 },
            events: vec![
                TimedEvent {
                    at,
                    event: Event::BattleStarted(BattleInfo {
                        mode: Mode::Solo,
                        mod_name: "mod1".into(),
                        battle: "battle1".into(),
                        scenario: "scenario1".into(),
                        map: "map1".into(),
                    }),
                },
                TimedEvent {
                    at,
                    event: Event::BattleEnded {
                        mode: Mode::Solo,
                        outcome: Outcome::Failed {
                            status: "exit status: 101".into(),
                        },
                    },
                },
            ],
            output: Some("thread 'main' panicked".into()),
        }
    }

    /// Kind, map, outcome, message
    type EventRow = (String, Option<String>, Option<String>, Option<String>);

    #[test]
    fn insert_report_and_its_events() {
        let mut db = Database::in_memory().unwrap();
        let report = report();

        assert!(db.insert(&report, Utc::now()).unwrap());

        assert_eq!(db.reports_count().unwrap(), 1);
        let (kind, value, duration): (String, i32, i64) = db
            .connection()
            .query_row(
                "SELECT exit_kind, exit_value, duration_seconds FROM reports",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((kind.as_str(), value, duration), ("code", 101, 90));
        let events: Vec<EventRow> = db
            .connection()
            .prepare("SELECT kind, map, outcome, message FROM events ORDER BY position")
            .unwrap()
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            events,
            vec![
                ("battle_started".into(), Some("map1".into()), None, None),
                (
                    "battle_ended".into(),
                    None,
                    Some("failed".into()),
                    Some("exit status: 101".into())
                ),
            ]
        );
    }

    #[test]
    fn same_report_is_stored_once() {
        let mut db = Database::in_memory().unwrap();
        let report = report();

        assert!(db.insert(&report, Utc::now()).unwrap());
        assert!(!db.insert(&report, Utc::now()).unwrap());

        assert_eq!(db.reports_count().unwrap(), 1);
        let events: u64 = db
            .connection()
            .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
            .unwrap();
        assert_eq!(events, 2);
    }

    #[test]
    fn comment_is_stored_once_with_its_battle() {
        let mut db = Database::in_memory().unwrap();
        let battle = crate::comment::CommentedBattle {
            info: BattleInfo {
                mode: Mode::MultiplayerHost,
                mod_name: "mod1".into(),
                battle: "battle1".into(),
                scenario: "scenario1".into(),
                map: "map1".into(),
            },
            outcome: Some(Outcome::Finished),
        };
        let comment = Comment::new("1.2.3", "fun", Some(battle));

        assert!(db.insert_comment(&comment, Utc::now()).unwrap());
        assert!(!db.insert_comment(&comment, Utc::now()).unwrap());

        assert_eq!(db.comments_count().unwrap(), 1);
        let row: (String, String, String) = db
            .connection()
            .query_row("SELECT text, scenario, outcome FROM comments", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!(row, ("fun".into(), "scenario1".into(), "finished".into()));
    }

    #[test]
    fn reopened_database_keeps_reports() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("metrics.sqlite3");
        Database::open(&path)
            .unwrap()
            .insert(&report(), Utc::now())
            .unwrap();

        let db = Database::open(&path).unwrap();

        assert_eq!(db.reports_count().unwrap(), 1);
    }
}
