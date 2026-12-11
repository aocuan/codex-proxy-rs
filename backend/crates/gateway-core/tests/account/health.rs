//! 核对健康隔离、恢复证据及所有调度策略的候选范围

use super::*;
use chrono::{TimeDelta, Utc};
use gateway_core::account::{AccountHealth, HealthIssue, HealthSignal};

#[test]
fn failed_proxy_exits_selection_without_escaping_the_authorized_pool() {
    let at = Utc::now() - TimeDelta::minutes(10);
    let mut health = AccountHealth::new(at);
    for i in 0..3 {
        health.observe(
            "current",
            at + TimeDelta::minutes(i),
            HealthSignal::ConnectionFailed,
            true,
            None,
            None,
        );
        assert_eq!(health.failures(), i as u32 + 1);
        assert_eq!(
            health.pause_reason(SystemTime::now()),
            (i == 2).then_some(HealthIssue::ProxyConnection)
        );
    }
    let mut paused = weighted_candidate("acct_proxy", 100, 0);
    paused.account = paused.account.with_health(Some(Arc::new(health.clone())));
    let healthy = weighted_candidate("acct_direct", 1, 0);
    for strategy in [
        RotationStrategy::Smart,
        RotationStrategy::Sticky,
        RotationStrategy::QuotaResetPriority,
        RotationStrategy::RoundRobin,
    ] {
        let mut ctx = context(strategy);
        ctx.preferred_account = Some(paused.account.id().clone());
        let pool = [paused.clone(), healthy.clone()];
        assert_eq!(
            AccountSelector
                .select(&pool, &ctx)
                .unwrap()
                .candidate()
                .account
                .id(),
            healthy.account.id()
        );
        assert!(AccountSelector.select(&pool[..1], &ctx).is_none());
        assert!(
            AccountSelector
                .capacity_snapshot(&pool[..1], &ctx)
                .is_none()
        );
    }
    health.observe("current", at, HealthSignal::Connected, true, None, None);
    assert_eq!(
        health.pause_reason(SystemTime::now()),
        Some(HealthIssue::ProxyConnection)
    );
    health.observe(
        "current",
        Utc::now(),
        HealthSignal::Connected,
        true,
        None,
        None,
    );
    assert_eq!(health.failures(), 0);
    assert!(health.pause_reason(SystemTime::now()).is_none());
}

#[test]
fn recovered_transport_cannot_clear_a_downgrade_or_stale_plan() {
    let at = Utc::now();
    let mut health = AccountHealth::new(at);
    let quota = |paid| HealthSignal::Quota {
        paid,
        previously_paid: true,
        active: true,
    };
    health.observe(
        "current",
        at,
        quota(Some(false)),
        false,
        Some("pro"),
        Some("free"),
    );
    health.observe(
        "current",
        at + TimeDelta::minutes(1),
        HealthSignal::Connected,
        false,
        None,
        None,
    );
    health.observe(
        "current",
        at + TimeDelta::minutes(2),
        quota(None),
        false,
        Some("free"),
        None,
    );
    assert_eq!(
        health.pause_reason(at.into()),
        Some(HealthIssue::PlanDowngrade)
    );
    assert_eq!(health.changes.len(), 1);
    let verified = at + TimeDelta::minutes(15);
    health.observe(
        "current",
        verified,
        quota(Some(true)),
        false,
        Some("free"),
        Some("plus"),
    );
    assert!(health.pause_reason(verified.into()).is_none());
    assert_eq!(health.changes[0].to, "plus");
    assert!(!health.needs_verification((verified + TimeDelta::minutes(29)).into()));
    assert!(health.needs_verification((verified + TimeDelta::minutes(30)).into()));
    health.observe(
        "current",
        verified + TimeDelta::minutes(50),
        HealthSignal::Connected,
        false,
        None,
        None,
    );
    assert_eq!(
        health.pause_reason((verified + TimeDelta::minutes(60)).into()),
        Some(HealthIssue::Stale)
    );
}

#[test]
fn account_block_is_not_removed_by_a_successful_quota_check() {
    let at = Utc::now();
    let mut health = AccountHealth::new(at);
    health.observe(
        "current",
        at,
        HealthSignal::AccountBlocked,
        false,
        None,
        None,
    );
    health.observe(
        "current",
        at + TimeDelta::minutes(16),
        HealthSignal::Quota {
            paid: Some(true),
            previously_paid: true,
            active: true,
        },
        false,
        Some("plus"),
        Some("plus"),
    );
    assert_eq!(
        health.pause_reason((at + TimeDelta::minutes(16)).into()),
        Some(HealthIssue::AccountBlocked)
    );
}

#[test]
fn new_connection_does_not_inherit_the_previous_failure_count() {
    let at = Utc::now();
    let mut health = AccountHealth::new(at);
    for (i, connection) in ["old", "old", "new"].into_iter().enumerate() {
        health.observe(
            connection,
            at + TimeDelta::seconds(i as i64),
            HealthSignal::ConnectionFailed,
            true,
            None,
            None,
        );
    }
    assert_eq!(health.failures(), 1);
    assert!(health.pause_reason(SystemTime::now()).is_none());
}
