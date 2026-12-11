//! 两请求测票的诊断事实与判据，不把路由信号作为能力题评分

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnStateOutcome {
    Accepted,
    Refreshed,
    Unknown,
}

/// 账号筛选使用的测票结果，独立于健康状态与能力题判分
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvaluationAccountStatus {
    Stable,
    Changed,
    Unknown,
    Failed,
    Pending,
    NoRecord,
    NotApplicable,
    Stale,
}

impl EvaluationAccountStatus {
    #[must_use]
    pub fn from_result(
        supported: bool,
        status: Option<super::EvaluationItemStatus>,
        outcome: Option<TurnStateOutcome>,
    ) -> Self {
        use super::EvaluationItemStatus;
        if !supported {
            return Self::NotApplicable;
        }
        match status {
            None => Self::NoRecord,
            Some(EvaluationItemStatus::Queued | EvaluationItemStatus::Running) => Self::Pending,
            Some(EvaluationItemStatus::Failed | EvaluationItemStatus::Interrupted) => Self::Failed,
            Some(EvaluationItemStatus::Succeeded) => match outcome {
                Some(TurnStateOutcome::Accepted) => Self::Stable,
                Some(TurnStateOutcome::Refreshed) => Self::Changed,
                _ => Self::Unknown,
            },
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnStateStep {
    pub status: u16,
    pub duration_ms: u64,
    pub ticket_length: usize,
    pub ticket_fingerprint: String,
    pub route_changed: bool,
    pub completed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnStateDiagnostic {
    pub stage: String,
    pub http_status: u16,
    pub error_code: Option<String>,
    pub error_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<TurnStateUnavailable>,
}

/// Provider 已确认账号或被测模型不能用于本次请求
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnStateUnavailable {
    Authorization,
    Quota,
    Model,
}

impl TurnStateUnavailable {
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Authorization => "上游拒绝账号或工作区授权",
            Self::Quota => "上游额度已耗尽",
            Self::Model => "账号不支持被测模型",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnStateProbeResult {
    /// 仅供正式监测在终结事务中使用，历史反序列化不重放
    #[serde(skip)]
    pub health_signal: Option<gateway_core::account::HealthSignal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<TurnStateDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_revision: Option<String>,
    pub outcome: TurnStateOutcome,
    pub steps: Vec<TurnStateStep>,
    pub error: Option<String>,
}

impl TurnStateProbeResult {
    #[must_use]
    pub fn new(steps: Vec<TurnStateStep>, error: Option<String>) -> Self {
        let outcome = match steps.as_slice() {
            [first, second]
                if error.is_none()
                    && first.completed
                    && second.completed
                    && first.ticket_length > 0
                    && !second.route_changed =>
            {
                if second.ticket_length == 0
                    || first.ticket_fingerprint == second.ticket_fingerprint
                {
                    TurnStateOutcome::Accepted
                } else {
                    TurnStateOutcome::Refreshed
                }
            }
            _ => TurnStateOutcome::Unknown,
        };
        Self {
            health_signal: None,
            diagnostic: None,
            connection_revision: None,
            outcome,
            steps,
            error,
        }
    }

    #[must_use]
    pub fn summary(&self) -> &str {
        if let Some(error) = &self.error {
            return error;
        }
        match self.outcome {
            TurnStateOutcome::Accepted => "票据回带后保持稳定，仅代表本次路由信号正常",
            TurnStateOutcome::Refreshed => "回带后上游换发新票，仅为路由变化线索，需能力评测复核",
            TurnStateOutcome::Unknown if self.steps.iter().any(|step| step.route_changed) => {
                "负载均衡路由发生变化，测票未判定"
            }
            TurnStateOutcome::Unknown => "上游未签发票据，测票未判定",
        }
    }
}
