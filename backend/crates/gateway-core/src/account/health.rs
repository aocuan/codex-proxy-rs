//! 账号健康观测与调度隔离，独立于管理员启停、额度和凭据

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

const FAILURE_LIMIT: u32 = 3;
const VALIDITY: TimeDelta = TimeDelta::minutes(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthIssue {
    PlanDowngrade,
    Stale,
    Connection,
    ProxyConnection,
    Authorization,
    AccountBlocked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanChange {
    pub at: DateTime<Utc>,
    pub from: String,
    pub to: String,
}

/// 套餐是否付费由各平台根据本轮上游证据判定，缺失不表示免费
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HealthSignal {
    PlanOnly {
        plan: String,
        paid: bool,
        previously_paid: bool,
    },
    Quota {
        paid: Option<bool>,
        previously_paid: bool,
        active: bool,
    },
    QuotaUnavailable,
    QuotaConnectionFailed,
    ConnectionFailed,
    Connected,
    AuthorizationRejected,
    AccessTokenRevoked,
    AccountBlocked,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LinkHealth {
    observed_at: Option<DateTime<Utc>>,
    failures: u32,
    hold: Option<HealthIssue>,
}

impl LinkHealth {
    fn observe(&mut self, at: DateTime<Utc>, issue: Option<HealthIssue>) {
        if self.observed_at.is_some_and(|last| last >= at) {
            return;
        }
        self.observed_at = Some(at);
        if matches!(
            issue,
            Some(HealthIssue::Connection | HealthIssue::ProxyConnection)
        ) {
            self.failures = self.failures.saturating_add(1);
            if self.failures >= FAILURE_LIMIT && self.hold.is_none() {
                self.hold = issue;
            }
        } else {
            self.failures = 0;
            self.hold = issue;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountHealth {
    pub plan_checked_at: Option<DateTime<Utc>>,
    verify_by: DateTime<Utc>,
    pub changes: Vec<PlanChange>,
    paid_seen: bool,
    downgraded: bool,
    started_at: DateTime<Utc>,
    last_query: Option<DateTime<Utc>>,
    connection_revision: String,
    quota: LinkHealth,
    generation: LinkHealth,
}

impl AccountHealth {
    #[must_use]
    pub fn new(at: DateTime<Utc>) -> Self {
        Self {
            plan_checked_at: None,
            verify_by: at + VALIDITY,
            changes: Vec::new(),
            paid_seen: false,
            downgraded: false,
            started_at: at,
            last_query: None,
            connection_revision: String::new(),
            quota: LinkHealth::default(),
            generation: LinkHealth::default(),
        }
    }

    #[must_use]
    pub fn pause_reason(&self, now: SystemTime) -> Option<HealthIssue> {
        if self.downgraded {
            return Some(HealthIssue::PlanDowngrade);
        }
        self.generation
            .hold
            .or(self.quota.hold)
            .or_else(|| (now >= self.verify_by.into()).then_some(HealthIssue::Stale))
    }

    #[must_use]
    pub fn needs_verification(&self, now: SystemTime) -> bool {
        now >= (self.verify_by - VALIDITY / 2).into()
    }

    #[must_use]
    pub fn failures(&self) -> u32 {
        self.quota.failures.max(self.generation.failures)
    }

    #[must_use]
    pub fn generation_checked_at(&self) -> Option<DateTime<Utc>> {
        self.generation.observed_at
    }

    #[must_use]
    pub fn checked_at(&self) -> Option<DateTime<Utc>> {
        self.last_query
            .max(self.generation.observed_at)
            .max(self.plan_checked_at)
    }

    #[must_use]
    pub fn check_interval(&self) -> std::time::Duration {
        if self.failures() > 0 || self.generation.hold.is_some() {
            std::time::Duration::from_secs(5 * 60)
        } else {
            Self::PLAN_INTERVAL
        }
    }

    pub const PLAN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15 * 60);

    #[must_use]
    pub fn next_check(&self) -> DateTime<Utc> {
        let due = self.last_query.unwrap_or(self.started_at);
        due + TimeDelta::seconds(self.check_interval().as_secs() as i64)
    }

    /// 在同一账号行锁下合并，各路径仅接受比当前观测更新的事实
    pub fn observe(
        &mut self,
        connection_revision: &str,
        at: DateTime<Utc>,
        signal: HealthSignal,
        via_proxy: bool,
        current_plan: Option<&str>,
        new_plan: Option<&str>,
    ) {
        // Store 已锁定并核实当前连接，换出口或重新授权后不沿用旧链路的连续次数
        // 仅切换连接不能证明恢复，已有隔离仍需成功观测解除
        if self.connection_revision != connection_revision {
            self.connection_revision = connection_revision.to_owned();
            self.quota.failures = 0;
            self.generation.failures = 0;
        }
        let connection = if via_proxy {
            HealthIssue::ProxyConnection
        } else {
            HealthIssue::Connection
        };
        match signal {
            HealthSignal::Quota {
                paid,
                previously_paid,
                active,
            } => {
                if active {
                    self.last_query = self.last_query.max(Some(at));
                    self.quota.observe(at, None);
                    // 正式测票仍在失败时，额度接口可达不能证明生成链路可达
                    // 无持续测票时允许后续成功复查试恢复，避免永远无法接到验证请求
                    if self.generation.observed_at.is_some_and(|last| {
                        (at - last)
                            .to_std()
                            .is_ok_and(|elapsed| elapsed >= Self::PLAN_INTERVAL)
                    }) && self.generation.hold != Some(HealthIssue::AccountBlocked)
                    {
                        self.generation.observe(at, None);
                    }
                }
                self.observe_plan(at, paid, previously_paid, current_plan, new_plan);
            }
            HealthSignal::PlanOnly {
                ref plan,
                paid,
                previously_paid,
            } => {
                self.observe_plan(at, Some(paid), previously_paid, current_plan, Some(plan));
            }
            HealthSignal::QuotaUnavailable => self.last_query = self.last_query.max(Some(at)),
            HealthSignal::QuotaConnectionFailed => {
                self.last_query = self.last_query.max(Some(at));
                self.quota.observe(at, Some(connection));
            }
            HealthSignal::ConnectionFailed => self.generation.observe(at, Some(connection)),
            HealthSignal::Connected => self.generation.observe(at, None),
            HealthSignal::AccessTokenRevoked | HealthSignal::AuthorizationRejected => self
                .generation
                .observe(at, Some(HealthIssue::Authorization)),
            HealthSignal::AccountBlocked => self
                .generation
                .observe(at, Some(HealthIssue::AccountBlocked)),
        }
    }

    fn observe_plan(
        &mut self,
        at: DateTime<Utc>,
        paid: Option<bool>,
        previously_paid: bool,
        current_plan: Option<&str>,
        new_plan: Option<&str>,
    ) {
        self.paid_seen |= previously_paid;
        if let Some(paid) = paid
            && self.plan_checked_at.is_none_or(|last| at > last)
        {
            self.plan_checked_at = Some(at);
            self.verify_by = at + VALIDITY;
            self.paid_seen |= paid;
            self.downgraded = self.paid_seen && !paid;
            if let (Some(from), Some(to)) = (current_plan, new_plan)
                && !from.eq_ignore_ascii_case(to)
            {
                self.changes.insert(
                    0,
                    PlanChange {
                        at,
                        from: from.into(),
                        to: to.into(),
                    },
                );
                self.changes.truncate(5);
            }
        }
    }
}
