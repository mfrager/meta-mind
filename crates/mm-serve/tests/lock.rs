//! Phase 8 reliability: `server.lock` is released when the holder drops.
//!
//! Crash-recovery premise: a clean shutdown (or a dropped `AppState`)
//! releases the lock so a restarted server can boot the same `data_dir`.
//! (`kill -9` recovery itself is a manual sign-off; the lock file carries
//! the holder pid for the operator to inspect.)

use mm_serve::state::ServerLock;

#[test]
fn lock_releases_on_drop_and_reacquires() {
    let dir = tempfile::tempdir().unwrap();
    {
        let _held = ServerLock::acquire(dir.path()).unwrap();
        assert!(ServerLock::acquire(dir.path()).is_err());
    }
    // Dropped: the same directory boots again.
    let _reacquired = ServerLock::acquire(dir.path()).unwrap();
}
