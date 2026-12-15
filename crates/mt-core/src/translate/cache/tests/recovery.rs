use super::*;

#[test]
fn a_corrupt_database_is_deleted_and_rebuilt() {
    let dir = dir();
    let database = db(dir.path());
    fs::create_dir_all(dir.path()).expect("the data directory");
    fs::write(&database, b"this is not a sqlite database").expect("garbage");
    let cache = cache(dir.path(), 256 * 1024, true);
    assert!(cache.refusal().is_none());
    assert_eq!(cache.lookup(&[key(1)]), vec![None], "a miss, not a crash");
    assert_eq!(
        cache.store(cache.epoch(), &[entry(key(1), "rebuilt")]),
        1,
        "the rebuilt cache accepts writes"
    );
    assert_eq!(cache.lookup(&[key(1)]), vec![Some("rebuilt".to_owned())]);
    let raw = bytes(&database);
    assert!(
        raw.starts_with(b"SQLite format 3"),
        "the file was not rebuilt as SQLite"
    );
}

#[test]
fn a_schema_version_mismatch_rebuilds_rather_than_crashing() {
    let dir = dir();
    let database = db(dir.path());
    fs::create_dir_all(dir.path()).expect("the data directory");
    {
        let connection = rusqlite::Connection::open(&database).expect("open");
        connection
            .execute_batch("PRAGMA user_version = 99;")
            .expect("a future schema");
    }
    let cache = cache(dir.path(), 256 * 1024, true);
    assert_eq!(cache.lookup(&[key(2)]), vec![None]);
    assert_eq!(cache.store(cache.epoch(), &[entry(key(2), "fresh")]), 1);
    assert_eq!(cache.lookup(&[key(2)]), vec![Some("fresh".to_owned())]);
}
