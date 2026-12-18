//! 下游首字节提交事实；传输保活不代表业务事件已交付

use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use crate::diagnostics::TraceContext;

#[derive(Clone, Default)]
pub struct ResponseCommit {
    facts: Arc<TransportFacts>,
    trace: TraceContext,
}

#[derive(Default)]
struct TransportFacts {
    first: OnceLock<TransportState>,
    unsent_failure: OnceLock<()>,
}

enum TransportState {
    Committed { at: SystemTime, status: Option<u16> },
    Finished,
}

impl ResponseCommit {
    pub(crate) fn new(trace: TraceContext) -> Self {
        Self {
            trace,
            ..Self::default()
        }
    }

    /// 只记录首次实际交付；已结束且未提交的执行返回 false，不改变业务重放屏障
    pub fn record(&self, status: Option<u16>) -> bool {
        if self
            .facts
            .first
            .set(TransportState::Committed {
                at: SystemTime::now(),
                status,
            })
            .is_ok()
        {
            self.trace.record(
                "downstream.committed",
                serde_json::json!({"status": status}),
            );
        }
        self.committed_at().is_some()
    }

    /// 冻结交付状态，返回是否仍可发送独立的 HTTP 错误响应
    pub(crate) fn finish(&self) -> bool {
        matches!(
            self.facts.first.get_or_init(|| TransportState::Finished),
            TransportState::Finished
        )
    }

    pub(in crate::engine) fn mark_unsent_failure(&self) {
        let _ = self.facts.unsent_failure.set(());
    }

    /// 只在执行协调器确认整次请求未发出且无业务副作用后置位，保活不影响判定
    #[must_use]
    pub fn confirmed_unsent_failure(&self) -> bool {
        self.facts.unsent_failure.get().is_some()
    }

    #[must_use]
    pub fn committed_at(&self) -> Option<SystemTime> {
        match self.facts.first.get() {
            Some(TransportState::Committed { at, .. }) => Some(*at),
            _ => None,
        }
    }

    #[must_use]
    pub fn status_code(&self) -> Option<u16> {
        match self.facts.first.get() {
            Some(TransportState::Committed { status, .. }) => *status,
            _ => None,
        }
    }
}
