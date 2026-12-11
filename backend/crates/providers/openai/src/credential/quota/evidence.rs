//! 额度接口失败到规范化账号事实的唯一分类边界

use gateway_core::account::{AccountErrorReason, CredentialState, QuotaEvidence};
use reqwest::StatusCode;
use serde_json::Value;

use crate::transport::{
    CodexClientError,
    diagnostics::{CodexFailureCategory, classify_probe_failure},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuotaEndpointFailure {
    AccessTokenRevoked,
    Credential {
        state: CredentialState,
        reason: AccountErrorReason,
    },
    Exhausted(QuotaEvidence),
}

/// 仅依据明确的访问令牌撤销、工作区停用或额度拒绝证据更新对应事实
pub(crate) fn classify_quota_endpoint_failure(
    error: &CodexClientError,
) -> Option<QuotaEndpointFailure> {
    let CodexClientError::Upstream { status, .. } = error else {
        return None;
    };
    if !matches!(
        *status,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::PAYMENT_REQUIRED
    ) {
        return None;
    }
    let code = upstream_error_code(error);
    if *status == StatusCode::UNAUTHORIZED && code.as_deref() == Some("token_revoked") {
        return Some(QuotaEndpointFailure::AccessTokenRevoked);
    }
    // 只复用结构化机器码分类，普通鉴权失败不能作为封禁证据
    if matches!(
        classify_probe_failure(Some(*status), code.as_deref(), None),
        CodexFailureCategory::Banned
    ) {
        return Some(QuotaEndpointFailure::Credential {
            state: CredentialState::Banned,
            reason: AccountErrorReason::AccountBanned,
        });
    }
    (*status == StatusCode::PAYMENT_REQUIRED).then_some(QuotaEndpointFailure::Exhausted(
        QuotaEvidence::PaymentRequired,
    ))
}

/// 从上游错误体提取稳定错误码：支持 error、detail 和顶层结构
///
/// 只接受有界的 ASCII 标识，避免把自由文本作为错误码写入诊断
pub(super) fn upstream_error_code(error: &CodexClientError) -> Option<String> {
    let CodexClientError::Upstream { body, .. } = error else {
        return None;
    };
    let value = serde_json::from_str::<Value>(body).ok()?;
    let code = value
        .pointer("/error/code")
        .or_else(|| value.pointer("/detail/code"))
        .or_else(|| value.pointer("/code"))
        .and_then(Value::as_str)?
        .trim();
    if code.is_empty()
        || code.len() > 64
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return None;
    }
    Some(code.to_owned())
}
