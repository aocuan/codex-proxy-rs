//! 合并账号健康与额度观测，连接身份在行锁内复核

use super::*;
use gateway_core::account::{AccountHealth, HealthSignal, OutboundProxy, UpstreamConnection};
use sqlx::{PgConnection, types::Json};

#[derive(sqlx::FromRow)]
struct HealthRow {
    credential_revision: i64,
    plan_type: Option<String>,
    quota_observed_at: Option<DateTime<Utc>>,
    proxy_url: Option<String>,
    account_health: Option<Json<AccountHealth>>,
    enabled: bool,
}

/// 返回 false 时由调用者回滚，避免只提交额度或健康中的一半
pub(crate) async fn observe_health(
    db: &mut PgConnection,
    id: &str,
    connection: &str,
    at: DateTime<Utc>,
    signal: HealthSignal,
    quota: Option<&QuotaObservation>,
) -> StoreResult<bool> {
    sqlx::query("select id from provider_accounts where id=$1 for update")
        .bind(id)
        .fetch_optional(&mut *db)
        .await
        .map_err(|e| postgres_unavailable("lock health account", e))?;
    // 锁等待期间代理可能变更，用新语句取得当前有效出口
    let Some(row) = sqlx::query_as::<_, HealthRow>(
        "select a.credential_revision,a.enabled,a.plan_type,a.account_health,a.quota_observed_at,
         case when coalesce(p.enabled,true) then a.outbound_proxy_url end as proxy_url
         from provider_accounts a left join outbound_proxies p on p.id=a.outbound_proxy_id where a.id=$1",
    )
    .bind(id)
    .fetch_optional(&mut *db)
    .await
    .map_err(|e| postgres_unavailable("read account health", e))?
    else {
        return Ok(false);
    };
    let proxy = row
        .proxy_url
        .as_deref()
        .map(OutboundProxy::parse)
        .transpose()
        .map_err(|_| invalid("invalid health proxy"))?;
    let revision = to_u64(row.credential_revision)?;
    let current = UpstreamConnection::new(
        CoreProviderAccountId::new(id).map_err(|_| invalid("invalid health account"))?,
        CoreCredentialRevision::new(revision).map_err(|_| invalid("invalid health revision"))?,
        proxy.as_ref(),
    );
    if connection != current.revision || (!row.enabled && quota.is_none()) {
        return Ok(false);
    }
    let mut health = row
        .account_health
        .map_or_else(|| AccountHealth::new(at), |v| v.0);
    let standalone_plan = if let HealthSignal::PlanOnly { plan, .. } = &signal {
        if row.quota_observed_at.is_some_and(|last| last >= at)
            || health.plan_checked_at.is_some_and(|last| last >= at)
        {
            return Ok(false);
        }
        Some(plan.as_str())
    } else {
        None
    };
    health.observe(
        connection,
        at,
        signal.clone(),
        proxy.is_some(),
        row.plan_type.as_deref(),
        quota.and_then(|q| q.plan_type.as_deref()),
    );
    if let Some(observation) = quota {
        if observation.account_id != current.account_id
            || observation.expected_revision != current.credential_revision
            || observation
                .expected_connection
                .as_ref()
                .is_some_and(|c| c != &current || !row.enabled)
            || DateTime::<Utc>::from(observation.observed_at) != at
        {
            return Ok(false);
        }
        let document = JsonObject::try_from_value(
            "provider_quota_json",
            serde_json::Value::Object(observation.quota.clone().into_inner()),
            QUOTA_MAX_BYTES,
        )?;
        return repository::write_quota(
            db,
            id,
            Revision::new(revision)?,
            observation,
            document,
            Some(&health),
        )
        .await;
    }
    // 仅明确撤销且连接仍一致时推动现有续期任务，普通授权失败不消耗刷新令牌
    let revoked =
        signal == HealthSignal::AccessTokenRevoked && health.generation_checked_at() == Some(at);
    sqlx::query(
        "update provider_accounts set account_health=$2, plan_type=coalesce($5,plan_type),
             access_token_expires_at=case when $3 and credential_observed_at <= $4
                 then least(access_token_expires_at,$4) else access_token_expires_at end
         where id=$1",
    )
    .bind(id)
    .bind(Json(health))
    .bind(revoked)
    .bind(at)
    .bind(standalone_plan)
    .execute(db)
    .await
    .map_err(|e| postgres_unavailable("update account health", e))?;
    Ok(true)
}
