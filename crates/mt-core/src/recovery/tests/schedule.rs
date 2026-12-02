use super::*;

#[test]
fn checkpoints_after_two_seconds_without_an_edit() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);

    assert!(!schedule.is_due(now + Duration::from_secs(1)));
    assert!(schedule.is_due(now + Duration::from_secs(2)));
}

#[test]
fn a_later_checkpoint_waits_two_seconds_without_an_edit() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let first = schedule
        .checkpoint_dispatched(now + Duration::from_secs(1))
        .unwrap();
    schedule.checkpoint_written(first);
    schedule.mark_dirty(now + Duration::from_secs(2));

    assert!(!schedule.is_due(now + Duration::from_secs(3)));
    assert!(schedule.is_due(now + Duration::from_secs(4)));
}

#[test]
fn durable_baseline_waits_ten_seconds_before_refreshing() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();

    schedule.mark_durable_baseline(now);

    assert!(!schedule.is_due(now + MAX_LOSS_WINDOW - Duration::from_nanos(1)));
    assert!(schedule.is_due(now + MAX_LOSS_WINDOW));
}

#[test]
fn an_edit_after_a_durable_baseline_waits_for_the_idle_window() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_durable_baseline(now);
    schedule.mark_dirty(now + Duration::from_secs(1));

    assert!(!schedule.is_due(now + Duration::from_secs(2)));
    assert!(schedule.is_due(now + Duration::from_secs(3)));
}

#[test]
fn dispatch_timing_bounds_durable_completion_to_ten_seconds_from_the_oldest_edit() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    schedule.mark_dirty(now + Duration::from_secs(1));

    let attempt = schedule
        .checkpoint_dispatched(now + Duration::from_secs(2))
        .expect("dirty schedule should dispatch");

    assert_eq!(attempt.snapshot_at, now + Duration::from_secs(2));
    assert_eq!(attempt.oldest_covered_edit, Some(now));
    assert_eq!(
        attempt.durable_complete_by,
        now + Duration::from_secs(2) + CHECKPOINT_COMMIT_BUDGET
    );
    assert_eq!(attempt.durable_complete_by, now + MAX_LOSS_WINDOW);
}

#[test]
fn late_dispatch_cannot_move_a_real_edit_past_its_loss_window() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);

    let attempt = schedule
        .checkpoint_dispatched(now + Duration::from_secs(5))
        .expect("dirty schedule should dispatch");

    assert_eq!(attempt.oldest_covered_edit, Some(now));
    assert_eq!(attempt.durable_complete_by, now + MAX_LOSS_WINDOW);
}

#[test]
fn periodic_attempt_does_not_restore_an_already_durable_edit() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let first = schedule.checkpoint_dispatched(now).unwrap();
    schedule.checkpoint_written(first);
    let periodic = schedule
        .checkpoint_dispatched(now + MAX_LOSS_WINDOW)
        .expect("dirty schedule should refresh periodically");

    assert_eq!(periodic.oldest_covered_edit, None);
    schedule.checkpoint_superseded(periodic);
    assert_eq!(schedule.oldest_uncovered_edit, None);
}

#[test]
fn continuous_edits_cannot_postpone_the_uncovered_idle_deadline() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let first = schedule.checkpoint_dispatched(now).unwrap();
    schedule.checkpoint_written(first);
    let edit_at = now + Duration::from_secs(1);
    for step in 0..=16 {
        schedule.mark_dirty(edit_at + Duration::from_millis(500) * step);
    }

    assert_eq!(
        schedule.next_deadline(),
        Some(edit_at + IDLE_CHECKPOINT_DELAY)
    );
}

#[test]
fn a_long_running_completion_does_not_delay_periodic_dispatch_cadence() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let attempt = schedule.checkpoint_dispatched(now).unwrap();
    schedule.mark_dirty(now + Duration::from_secs(9));
    schedule.checkpoint_written(attempt);

    assert!(!schedule.is_due(now + Duration::from_secs(9)));
    assert_eq!(schedule.next_deadline(), Some(now + MAX_LOSS_WINDOW));
}

#[test]
fn an_edit_after_dispatch_stays_uncovered_for_the_next_attempt() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let attempt = schedule
        .checkpoint_dispatched(now + Duration::from_secs(2))
        .unwrap();
    schedule.mark_dirty(now + Duration::from_secs(3));
    schedule.checkpoint_written(attempt);

    assert_eq!(schedule.next_deadline(), Some(now + Duration::from_secs(5)));
}

#[test]
fn superseded_attempt_immediately_catches_up_the_restored_coverage() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let attempt = schedule
        .checkpoint_dispatched(now + Duration::from_secs(2))
        .unwrap();

    schedule.checkpoint_superseded(attempt);

    assert!(schedule.is_due(now + Duration::from_secs(2)));
}

#[test]
fn failed_attempt_restores_coverage_but_retries_in_the_future() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let attempt = schedule
        .checkpoint_dispatched(now + Duration::from_secs(2))
        .unwrap();

    schedule.checkpoint_failed(attempt, now + Duration::from_secs(3));

    assert!(!schedule.is_due(now + Duration::from_secs(3)));
    assert!(
        schedule
            .next_deadline()
            .is_some_and(|deadline| deadline > now + Duration::from_secs(3))
    );
}

#[test]
fn cancelled_attempt_restores_coverage_but_retries_in_the_future() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let attempt = schedule
        .checkpoint_dispatched(now + Duration::from_secs(2))
        .unwrap();

    schedule.checkpoint_cancelled(attempt, now + Duration::from_secs(3));

    assert!(!schedule.is_due(now + Duration::from_secs(3)));
    assert_eq!(schedule.next_deadline(), Some(now + Duration::from_secs(4)));
}

#[test]
fn deadline_miss_retries_with_a_fresh_commit_budget() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let attempt = schedule
        .checkpoint_dispatched(now + Duration::from_secs(2))
        .unwrap();
    let missed_at = attempt.durable_complete_by;

    schedule.checkpoint_deadline_missed(attempt, missed_at);

    let retry_at = missed_at + CHECKPOINT_RETRY_DELAY;
    assert_eq!(schedule.next_deadline(), Some(retry_at));
    let retry = schedule.checkpoint_dispatched(retry_at).unwrap();
    assert_eq!(retry.oldest_covered_edit, Some(now));
    assert_eq!(
        retry.durable_complete_by,
        retry_at + CHECKPOINT_COMMIT_BUDGET
    );
}

#[test]
fn deadline_miss_preserves_edits_made_after_dispatch() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let attempt = schedule
        .checkpoint_dispatched(now + Duration::from_secs(2))
        .unwrap();
    schedule.mark_dirty(now + Duration::from_secs(3));
    let missed_at = attempt.durable_complete_by;

    schedule.checkpoint_deadline_missed(attempt, missed_at);

    assert!(schedule.is_due(missed_at));
    let retry_at = missed_at;
    let retry = schedule.checkpoint_dispatched(retry_at).unwrap();
    assert_eq!(
        retry.oldest_covered_edit,
        Some(now + Duration::from_secs(3))
    );
    assert_eq!(
        retry.durable_complete_by,
        now + Duration::from_secs(3) + MAX_LOSS_WINDOW
    );
}

#[test]
fn checkpoints_at_least_every_ten_seconds_while_dirty() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let first = schedule
        .checkpoint_dispatched(now + Duration::from_secs(1))
        .unwrap();
    schedule.checkpoint_written(first);
    schedule.mark_dirty(now + Duration::from_secs(9));
    schedule.mark_dirty(now + Duration::from_secs(10));

    assert!(!schedule.is_due(now + Duration::from_secs(10)));
    assert!(schedule.is_due(now + Duration::from_secs(11)));
    schedule.mark_clean();
    assert_eq!(schedule.next_deadline(), None);
}

#[test]
fn continuous_edits_cannot_postpone_the_first_checkpoint_past_two_seconds() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    for second in 1..=10 {
        schedule.mark_dirty(now + Duration::from_secs(second));
    }

    assert!(schedule.is_due(now + Duration::from_secs(2)));
}

#[test]
fn an_idle_dirty_buffer_waits_the_loss_window_after_its_checkpoint() {
    let now = Instant::now();
    let mut schedule = CheckpointSchedule::default();
    schedule.mark_dirty(now);
    let first = schedule.checkpoint_dispatched(now).unwrap();
    schedule.checkpoint_written(first);

    assert_eq!(schedule.next_deadline(), Some(now + MAX_LOSS_WINDOW));
    for second in 1..MAX_LOSS_WINDOW.as_secs() {
        assert!(
            !schedule.is_due(now + Duration::from_secs(second)),
            "the idle buffer rewrote itself {second} s after its checkpoint"
        );
    }
    assert!(schedule.is_due(now + MAX_LOSS_WINDOW));
}
