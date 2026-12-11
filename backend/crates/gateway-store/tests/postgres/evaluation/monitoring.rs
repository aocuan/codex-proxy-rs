//! 正式监测的来源隔离、复测去重、方案版本和到期回收事务

use chrono::Utc;
use gateway_admin::{
    model::{Revision, evaluation::*},
    ports::evaluation::EvaluationRepository,
};
use gateway_store::postgres::PgEvaluationRepository;

use super::{
    super::TestDatabase,
    transactions::{completion, context, parameters},
};

fn probe(ids: &[&str]) -> EvaluationParameters {
    let mut value = parameters(ids, 1);
    value.kind = EvaluationKind::Turnstate;
    value.reasoning_effort = Some("low".into());
    value
}

fn settings() -> EvaluationPlanSettings {
    EvaluationPlanSettings {
        monitoring: Some(Default::default()),
        account_selection: EvaluationAccountSelection::All,
        account_preference: None,
        name: "正式方案".into(),
        parameters: probe(&[]),
        enabled: true,
        interval_minutes: Some(10),
        cron_expression: String::new(),
        timezone: Default::default(),
    }
}

async fn accounts(db: &TestDatabase) {
    sqlx::query("insert into provider_accounts (id,provider_kind,name,authentication_kind,provider_credentials_json,has_refresh_token,credential_observed_at,created_at,updated_at) select id,'openai',id,'oauth','{}'::jsonb,false,now(),now(),now() from unnest($1::text[]) id")
        .bind(vec!["acct_a", "acct_b"]).execute(&db.pool).await.unwrap();
}

#[tokio::test]
async fn manual_diagnostics_do_not_select_a_source_and_formal_rechecks_reuse_pending_work() {
    let Some(db) = TestDatabase::create("monitoring_source_and_recheck").await else {
        return;
    };
    accounts(&db).await;
    let repository = PgEvaluationRepository::new(db.pool.clone());
    let formal = repository
        .save_plan(
            SaveEvaluationPlan {
                id: "eval_plan_monitor".into(),
                expected_revision: None,
                settings: settings(),
                next_run_at: Some(Utc::now()),
            },
            &context(),
        )
        .await
        .unwrap();
    let mut seed = EvaluationRunSeed::new(probe(&["acct_a", "acct_b"]), "test", Utc::now());
    seed.profile.monitoring = Some(formal.monitoring_reference());
    let run = repository
        .enqueue_manual(uuid::Uuid::new_v4(), seed.clone(), &context())
        .await
        .unwrap();
    let mut subset = seed.clone();
    subset.parameters.account_ids = vec!["acct_a".into()];
    assert_eq!(
        repository
            .enqueue_manual(uuid::Uuid::new_v4(), subset, &context())
            .await
            .unwrap()
            .id,
        run.id
    );
    assert_eq!(repository.list_runs(100, 0).await.unwrap().len(), 1);

    let mut diagnostic = probe(&["acct_a"]);
    diagnostic.model = gateway_core::routing::PublicModelId::new("other-model").unwrap();
    let diagnostic = repository
        .enqueue_manual(
            uuid::Uuid::new_v4(),
            EvaluationRunSeed::new(diagnostic, "test", Utc::now()),
            &context(),
        )
        .await
        .unwrap();
    let ids = vec!["acct_a".into(), "acct_b".into()];
    let history = repository.account_history(&ids, 28, None).await.unwrap();
    assert_eq!(history.len(), 2);
    assert!(history.iter().all(|point| point.run_id == run.id));
    let source = repository
        .history_sources()
        .await
        .unwrap()
        .into_iter()
        .find(|source| source.model.as_str() == "other-model")
        .unwrap();
    assert_eq!(
        repository
            .account_history(&ids, 28, Some(&source.id))
            .await
            .unwrap()[0]
            .run_id,
        diagnostic.id
    );

    let renamed = repository
        .save_plan(
            SaveEvaluationPlan {
                id: formal.id.clone(),
                expected_revision: Some(formal.revision),
                settings: EvaluationPlanSettings {
                    name: "仅改名称".into(),
                    ..formal.settings.clone()
                },
                next_run_at: formal.next_run_at,
            },
            &context(),
        )
        .await
        .unwrap();
    assert_eq!(
        renamed.monitoring_reference().version,
        formal.monitoring_reference().version
    );
    assert_eq!(
        repository
            .account_history(&ids, 28, None)
            .await
            .unwrap()
            .len(),
        2
    );
    let mut changed = renamed.settings.clone();
    changed.parameters.model =
        gateway_core::routing::PublicModelId::new("new-monitor-model").unwrap();
    let changed = repository
        .save_plan(
            SaveEvaluationPlan {
                id: renamed.id,
                expected_revision: Some(renamed.revision),
                settings: changed,
                next_run_at: renamed.next_run_at,
            },
            &context(),
        )
        .await
        .unwrap();
    assert_ne!(
        changed.monitoring_reference().version,
        formal.monitoring_reference().version
    );
    assert!(
        repository
            .account_history(&ids, 28, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        repository
            .enqueue_manual(uuid::Uuid::new_v4(), seed, &context())
            .await
            .is_err()
    );
    assert_eq!(
        repository
            .load_run(&run.id)
            .await
            .unwrap()
            .unwrap()
            .items
            .len(),
        2
    );
    db.close().await;
}

#[tokio::test]
async fn expired_membership_is_audited_once_and_new_results_fence_stale_cleanup() {
    let Some(db) = TestDatabase::create("monitoring_expiration").await else {
        return;
    };
    accounts(&db).await;
    let repository = PgEvaluationRepository::new(db.pool.clone());
    let group = format!("grp_{}", "a".repeat(32));
    sqlx::query("insert into account_groups (id,name,color,created_at,updated_at) values ($1,'preferred','#FFFFFFFF',now(),now())")
        .bind(&group).execute(&db.pool).await.unwrap();
    sqlx::query("insert into account_group_accounts (account_group_id,provider_account_id,created_at) values ($1,'acct_a',now()),($1,'acct_b',now())")
        .bind(&group).execute(&db.pool).await.unwrap();
    let formal = repository
        .save_plan(
            SaveEvaluationPlan {
                id: "eval_plan_expire".into(),
                expected_revision: None,
                settings: EvaluationPlanSettings {
                    monitoring: Some(EvaluationMonitoringPolicy {
                        remove_expired: true,
                        ..Default::default()
                    }),
                    account_preference: Some(EvaluationAccountPreference {
                        fallback_group_id: None,
                        group_id: group.clone(),
                    }),
                    ..settings()
                },
                next_run_at: Some(Utc::now()),
            },
            &context(),
        )
        .await
        .unwrap();
    let observed_at = Utc::now();
    let mut seed = EvaluationRunSeed::new(probe(&["acct_a", "acct_b"]), "test", observed_at);
    seed.profile.monitoring = Some(formal.monitoring_reference());
    repository
        .enqueue_manual(uuid::Uuid::new_v4(), seed, &context())
        .await
        .unwrap();
    let states = repository.account_states().await.unwrap();
    let mut old_signal = String::new();
    for _ in 0..2 {
        let claim = repository.claim_next(Utc::now()).await.unwrap().unwrap();
        repository
            .save_output(
                &claim.item.id,
                EvaluationOutput {
                    response_text: "observation".into(),
                    artifact_html: None,
                },
            )
            .await
            .unwrap();
        let mut finished = completion(EvaluationItemStatus::Succeeded);
        finished.completed_at = if claim.item.account_id == "acct_a" {
            observed_at - chrono::Duration::minutes(31)
        } else {
            observed_at - chrono::Duration::seconds(1)
        };
        finished.observation.turn_state = Some(TurnStateProbeResult {
            health_signal: None,
            diagnostic: None,
            connection_revision: Some(
                states
                    .iter()
                    .find(|a| a.id == claim.item.account_id)
                    .unwrap()
                    .connection_revision
                    .clone(),
            ),
            outcome: TurnStateOutcome::Accepted,
            steps: vec![],
            error: None,
        });
        if claim.item.account_id == "acct_a" {
            old_signal = claim.item.id.clone();
        }
        repository
            .finish_item(&claim.item.id, finished)
            .await
            .unwrap();
    }
    let current: i64 =
        sqlx::query_scalar("select config_revision from runtime_settings where id=1")
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let command = EvaluationPreferenceCleanup {
        plan: formal.monitoring_reference(),
        accounts: ["acct_a", "acct_b"]
            .into_iter()
            .map(|id| EvaluationPreferenceCleanupTarget {
                account_id: id.into(),
                reason: EvaluationPreferenceCleanupReason::Expired {
                    last_signal_id: (id == "acct_a").then(|| old_signal.clone()),
                },
            })
            .collect(),
        expected_revision: Revision::new(current as u64).unwrap(),
    };
    assert!(
        repository
            .cleanup_preference(command.clone())
            .await
            .unwrap()
            .is_some()
    );
    let members: Vec<String> = sqlx::query_scalar("select provider_account_id from account_group_accounts where account_group_id=$1 order by provider_account_id")
        .bind(&group).fetch_all(&db.pool).await.unwrap();
    assert_eq!(members, ["acct_b"]);
    assert!(
        repository
            .cleanup_preference(command)
            .await
            .unwrap()
            .is_none()
    );
    let audits: i64 = sqlx::query_scalar(
        "select count(*) from admin_audit_events where admin_request_id like 'evaluation_expiration_%'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(audits, 2);
    sqlx::query(
        "update provider_accounts set credential_revision=credential_revision+1 where id='acct_a'",
    )
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into account_group_accounts values($1,'acct_a',now())")
        .bind(&group)
        .execute(&db.pool)
        .await
        .unwrap();
    let revision: i64 =
        sqlx::query_scalar("select config_revision from runtime_settings where id=1")
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(
        repository
            .cleanup_preference(EvaluationPreferenceCleanup {
                plan: formal.monitoring_reference(),
                accounts: vec![EvaluationPreferenceCleanupTarget {
                    account_id: "acct_a".into(),
                    reason: EvaluationPreferenceCleanupReason::Expired {
                        last_signal_id: Some(old_signal)
                    }
                }],
                expected_revision: Revision::new(revision as u64).unwrap()
            })
            .await
            .unwrap()
            .is_none(),
        "旧连接到期结果不能移出新授权默认优选账号"
    );
    let retained:bool=sqlx::query_scalar("select exists(select 1 from account_group_accounts where account_group_id=$1 and provider_account_id='acct_a')").bind(&group).fetch_one(&db.pool).await.unwrap();
    assert!(retained);
    db.close().await;
}

#[tokio::test]
async fn only_committed_formal_probe_failures_suspend_routing_and_success_restores_it() {
    use gateway_core::account::{
        HealthIssue, HealthSignal, ProviderAccountId, ProviderAccountStore,
    };
    use gateway_store::postgres::PgProviderAccountRepository;
    let Some(db) = TestDatabase::create("formal_probe_health").await else {
        return;
    };
    accounts(&db).await;
    let store = PgProviderAccountRepository::new(db.pool.clone());
    let repository = PgEvaluationRepository::new(db.pool.clone());
    let formal = repository
        .save_plan(
            SaveEvaluationPlan {
                id: "eval_plan_health".into(),
                expected_revision: None,
                settings: settings(),
                next_run_at: Some(Utc::now()),
            },
            &context(),
        )
        .await
        .unwrap();
    let id = ProviderAccountId::new("acct_a").unwrap();
    let connection = repository
        .account_states()
        .await
        .unwrap()
        .into_iter()
        .find(|state| state.id == id.as_str())
        .unwrap()
        .connection_revision;
    for (is_formal, signal, count) in [
        (false, HealthSignal::ConnectionFailed, 0),
        (true, HealthSignal::ConnectionFailed, 1),
        (true, HealthSignal::ConnectionFailed, 2),
        (true, HealthSignal::ConnectionFailed, 3),
        (false, HealthSignal::Connected, 3),
        (true, HealthSignal::Connected, 0),
    ] {
        let mut seed = EvaluationRunSeed::new(probe(&["acct_a"]), "test", Utc::now());
        seed.profile.monitoring = is_formal.then(|| formal.monitoring_reference());
        repository
            .enqueue_manual(uuid::Uuid::new_v4(), seed, &context())
            .await
            .unwrap();
        let claim = repository.claim_next(Utc::now()).await.unwrap().unwrap();
        let success = signal == HealthSignal::Connected;
        let mut finished = completion(if success {
            EvaluationItemStatus::Succeeded
        } else {
            EvaluationItemStatus::Failed
        });
        if success {
            repository
                .save_output(
                    &claim.item.id,
                    EvaluationOutput {
                        response_text: "observed".into(),
                        artifact_html: None,
                    },
                )
                .await
                .unwrap();
        }
        let mut probe =
            TurnStateProbeResult::new(Vec::new(), (!success).then(|| "模拟连接失败".into()));
        probe.connection_revision = Some(connection.clone());
        probe.health_signal = Some(signal);
        finished.observation.turn_state = Some(probe);
        assert!(
            repository
                .finish_item(&claim.item.id, finished)
                .await
                .unwrap()
                .finished
        );
        let row = store.get_account(&id).await.unwrap().unwrap();
        assert_eq!(row.health().map_or(0, |h| h.failures()), count);
        assert_eq!(
            row.health()
                .and_then(|h| h.pause_reason(std::time::SystemTime::now())),
            (count == 3).then_some(HealthIssue::Connection)
        );
        assert!(row.enabled());
    }
    db.close().await;
}
