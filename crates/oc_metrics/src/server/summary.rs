use rusqlite::{Connection, Row, params};

/// Most rows of each list
const MAX_ROWS: usize = 50;
/// Most comments shown
const MAX_COMMENTS: usize = 200;
/// Longest comment text shown (characters), longer ones are cut
pub const MAX_SHOWN_COMMENT_CHARS: usize = 2000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub reports: u64,
    /// Reports of runs which did not exit normally
    pub crashes: u64,
    pub comments: u64,
    pub battles: BattlesCount,
    pub versions: Vec<VersionStats>,
    pub platforms: Vec<(String, u64)>,
    pub modes: Vec<(String, BattlesCount)>,
    pub scenarios: Vec<ScenarioStats>,
    /// Most frequent error messages, with their count
    pub errors: Vec<(String, u64)>,
    /// Most recent first
    pub last_comments: Vec<CommentRow>,
}

/// Battles started and how they ended (a battle without end event is not counted in outcomes)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BattlesCount {
    pub started: u64,
    pub finished: u64,
    pub aborted: u64,
    pub failed: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VersionStats {
    pub version: String,
    pub reports: u64,
    pub crashes: u64,
    pub comments: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScenarioStats {
    pub mod_name: String,
    pub battle: String,
    pub scenario: String,
    pub count: BattlesCount,
    pub comments: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommentRow {
    pub received_at: String,
    pub version: String,
    pub os: String,
    /// At most [`MAX_SHOWN_COMMENT_CHARS`] characters
    pub text: String,
    /// The comment text is longer than `text`
    pub cut: bool,
    pub mode: Option<String>,
    pub mod_name: Option<String>,
    pub battle: Option<String>,
    pub scenario: Option<String>,
    pub map: Option<String>,
    pub outcome: Option<String>,
}

/// Each `battle_started` event, with the outcome of the first `battle_ended` event following it in
/// the same report (if any)
const BATTLES: &str = "
    SELECT s.mode, s.mod_name, s.battle, s.scenario, e.outcome
    FROM events s
    LEFT JOIN events e ON e.report_id = s.report_id AND e.position = (
        SELECT MIN(x.position) FROM events x
        WHERE x.report_id = s.report_id AND x.kind = 'battle_ended' AND x.position > s.position
    )
    WHERE s.kind = 'battle_started'";

/// Battles count columns of a `BATTLES` selection
const COUNT_COLUMNS: &str = "COUNT(*) AS started, \
    COALESCE(SUM(outcome = 'finished'), 0) AS finished, \
    COALESCE(SUM(outcome = 'aborted'), 0) AS aborted, \
    COALESCE(SUM(outcome = 'failed'), 0) AS failed";

impl Summary {
    pub fn load(connection: &Connection) -> rusqlite::Result<Self> {
        let count = |sql: &str| connection.query_row(sql, [], |row| row.get::<_, u64>(0));

        Ok(Self {
            reports: count("SELECT COUNT(*) FROM reports")?,
            crashes: count("SELECT COUNT(*) FROM reports WHERE exit_kind != 'success'")?,
            comments: count("SELECT COUNT(*) FROM comments")?,
            battles: connection.query_row(
                &format!("SELECT {COUNT_COLUMNS} FROM ({BATTLES})"),
                [],
                |row| battles_count(row, 0),
            )?,
            versions: rows(
                connection,
                "SELECT version, SUM(reports), SUM(crashes), SUM(comments) FROM (
                     SELECT version, 1 AS reports, exit_kind != 'success' AS crashes,
                            0 AS comments FROM reports
                     UNION ALL
                     SELECT version, 0, 0, 1 FROM comments
                 ) GROUP BY version ORDER BY version DESC LIMIT ?1",
                |row| {
                    Ok(VersionStats {
                        version: row.get(0)?,
                        reports: row.get(1)?,
                        crashes: row.get(2)?,
                        comments: row.get(3)?,
                    })
                },
            )?,
            platforms: rows(
                connection,
                "SELECT os || ' ' || arch AS platform, COUNT(*) FROM reports
                 GROUP BY platform ORDER BY COUNT(*) DESC LIMIT ?1",
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?,
            modes: rows(
                connection,
                &format!(
                    "SELECT COALESCE(mode, '?'), {COUNT_COLUMNS} FROM ({BATTLES})
                     GROUP BY mode ORDER BY started DESC LIMIT ?1"
                ),
                |row| Ok((row.get(0)?, battles_count(row, 1)?)),
            )?,
            scenarios: rows(
                connection,
                &format!(
                    "SELECT b.mod_name, b.battle, b.scenario, b.started, b.finished, b.aborted,
                            b.failed,
                            (SELECT COUNT(*) FROM comments c WHERE c.mod_name IS b.mod_name
                             AND c.battle IS b.battle AND c.scenario IS b.scenario)
                     FROM (
                         SELECT mod_name, battle, scenario, {COUNT_COLUMNS}
                         FROM ({BATTLES}) GROUP BY mod_name, battle, scenario
                     ) b ORDER BY b.started DESC LIMIT ?1"
                ),
                |row| {
                    Ok(ScenarioStats {
                        mod_name: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        battle: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        scenario: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                        count: battles_count(row, 3)?,
                        comments: row.get(7)?,
                    })
                },
            )?,
            errors: rows(
                connection,
                "SELECT message, COUNT(*) FROM events
                 WHERE kind = 'error' AND message IS NOT NULL
                 GROUP BY message ORDER BY COUNT(*) DESC LIMIT ?1",
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?,
            last_comments: connection
                .prepare(
                    "SELECT received_at, version, os, substr(text, 1, ?2), length(text) > ?2,
                            mode, mod_name, battle, scenario, map, outcome
                     FROM comments ORDER BY received_at DESC LIMIT ?1",
                )?
                .query_map(params![MAX_COMMENTS, MAX_SHOWN_COMMENT_CHARS], |row| {
                    Ok(CommentRow {
                        received_at: row.get(0)?,
                        version: row.get(1)?,
                        os: row.get(2)?,
                        text: row.get(3)?,
                        cut: row.get(4)?,
                        mode: row.get(5)?,
                        mod_name: row.get(6)?,
                        battle: row.get(7)?,
                        scenario: row.get(8)?,
                        map: row.get(9)?,
                        outcome: row.get(10)?,
                    })
                })?
                .collect::<Result<_, _>>()?,
        })
    }
}

fn battles_count(row: &Row, first: usize) -> rusqlite::Result<BattlesCount> {
    Ok(BattlesCount {
        started: row.get(first)?,
        finished: row.get(first + 1)?,
        aborted: row.get(first + 2)?,
        failed: row.get(first + 3)?,
    })
}

/// First [`MAX_ROWS`] rows of `sql` (its `?1` parameter is the rows limit)
fn rows<T>(
    connection: &Connection,
    sql: &str,
    map: impl FnMut(&Row) -> rusqlite::Result<T>,
) -> rusqlite::Result<Vec<T>> {
    connection
        .prepare(sql)?
        .query_map(params![MAX_ROWS], map)?
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use uuid::Uuid;

    use super::*;
    use crate::{
        comment::{Comment, CommentedBattle},
        event::{BattleInfo, Event, Mode, Outcome},
        report::{Exit, Report, TimedEvent},
        server::db::Database,
    };

    fn info(scenario: &str) -> BattleInfo {
        BattleInfo {
            mode: Mode::Solo,
            mod_name: "mod1".into(),
            battle: "battle1".into(),
            scenario: scenario.into(),
            map: "map1".into(),
        }
    }

    fn report(version: &str, exit: Exit, events: Vec<Event>) -> Report {
        Report {
            id: Uuid::new_v4(),
            version: version.into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            started_at: Utc::now(),
            ended_at: Utc::now(),
            exit,
            events: events
                .into_iter()
                .map(|event| TimedEvent {
                    at: Utc::now(),
                    event,
                })
                .collect(),
            output: None,
        }
    }

    fn ended(outcome: Outcome) -> Event {
        Event::BattleEnded {
            mode: Mode::Solo,
            outcome,
        }
    }

    #[test]
    fn long_comment_is_cut() {
        let mut db = Database::in_memory().unwrap();
        let text = "é".repeat(MAX_SHOWN_COMMENT_CHARS + 1);
        db.insert_comment(&Comment::new("1.0.0", &text, None), Utc::now())
            .unwrap();
        db.insert_comment(&Comment::new("1.0.0", "short", None), Utc::now())
            .unwrap();

        let summary = Summary::load(db.connection()).unwrap();

        let mut comments: Vec<_> = summary
            .last_comments
            .iter()
            .map(|c| (c.text.chars().count(), c.cut))
            .collect();
        comments.sort();
        assert_eq!(comments, vec![(5, false), (MAX_SHOWN_COMMENT_CHARS, true)]);
    }

    /// Query plan steps of `sql`
    fn plan(db: &Database, sql: &str) -> Vec<String> {
        db.connection()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map([], |row| row.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn summary_queries_use_indexes() {
        let db = Database::in_memory().unwrap();

        // Next battle end: a lookup, not a walk through the following events of the report
        let battles = plan(&db, BATTLES);
        assert!(
            battles
                .iter()
                .any(|step| step.contains("events_report_kind_position")),
            "{battles:?}"
        );
        let comments = plan(
            &db,
            "SELECT COUNT(*) FROM comments c WHERE c.mod_name IS 'm' AND c.battle IS 'b' \
             AND c.scenario IS 's'",
        );
        assert!(
            comments
                .iter()
                .any(|step| step.contains("comments_scenario")),
            "{comments:?}"
        );
    }

    #[test]
    fn empty_database_summary() {
        let db = Database::in_memory().unwrap();

        assert_eq!(Summary::load(db.connection()).unwrap(), Summary::default());
    }

    #[test]
    fn battles_are_paired_with_their_outcome() {
        let mut db = Database::in_memory().unwrap();
        let events = vec![
            Event::BattleStarted(info("a")),
            ended(Outcome::Finished),
            Event::BattleStarted(info("a")),
            ended(Outcome::Aborted),
            Event::Error {
                message: "oops".into(),
            },
            // Game crashed during this one: no end
            Event::BattleStarted(info("b")),
        ];
        db.insert(
            &report("1.0.0", Exit::Code { code: 101 }, events),
            Utc::now(),
        )
        .unwrap();
        db.insert(&report("1.1.0", Exit::Success, vec![]), Utc::now())
            .unwrap();
        let battle = CommentedBattle {
            info: info("a"),
            outcome: Some(Outcome::Finished),
        };
        db.insert_comment(&Comment::new("1.1.0", "nice", Some(battle)), Utc::now())
            .unwrap();

        let summary = Summary::load(db.connection()).unwrap();

        assert_eq!(
            (summary.reports, summary.crashes, summary.comments),
            (2, 1, 1)
        );
        assert_eq!(
            summary.battles,
            BattlesCount {
                started: 3,
                finished: 1,
                aborted: 1,
                failed: 0
            }
        );
        assert_eq!(summary.scenarios[0].scenario, "a");
        assert_eq!(summary.scenarios[0].count.started, 2);
        assert_eq!(summary.scenarios[0].comments, 1);
        assert_eq!(summary.scenarios[1].count.started, 1);
        assert_eq!(summary.versions[0].version, "1.1.0");
        assert_eq!(
            (summary.versions[1].reports, summary.versions[1].crashes),
            (1, 1)
        );
        assert_eq!(summary.errors, vec![("oops".into(), 1)]);
        assert_eq!(summary.last_comments[0].text, "nice");
        assert_eq!(
            summary.last_comments[0].outcome.as_deref(),
            Some("finished")
        );
    }
}
