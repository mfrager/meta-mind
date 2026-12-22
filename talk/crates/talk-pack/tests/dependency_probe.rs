//! Phase 1 dependency probe: selected APIs must compile and open for real.

use periodically::Schedule;

#[test]
fn ogham_persistent_ccr_and_context_session_compile() {
    let dir = tempfile::tempdir().unwrap();
    let store = ogham::ccr::sqlite::SqliteCcrStore::open(dir.path().join("ccr.sqlite"), 3600)
        .expect("persistent SQLite CCR backend must open");
    drop(store);

    let mut session = ogham::ContextSession::new(ogham::SessionConfig::default());
    session.push(ogham::Message::new("system", "system prompt"));
    session.push(ogham::Message::new("user", "hello"));
    assert_eq!(session.messages().len(), 2);
}

#[test]
fn periodically_cron_and_tokio_api_compile() {
    let schedule =
        periodically::CronSchedule::from_cron_str("0 0 9 * * 1-5 2027").expect("cron parses");
    let first = <periodically::CronSchedule as Schedule<()>>::initial(&schedule);
    assert!(first.is_some(), "cron schedule must have a next run");

    let token = tokio_util::sync::CancellationToken::new();
    token.cancel();
    assert!(token.is_cancelled());
}

#[test]
fn chrono_tz_validates_iana_names() {
    let tz: chrono_tz::Tz = "America/New_York".parse().expect("IANA timezone parses");
    assert_eq!(tz.name(), "America/New_York");
    assert!("Not/AZone".parse::<chrono_tz::Tz>().is_err());
}
