-- 健康观测随账号保留，未开始核实的存量账号由首次检查建立宽限期
alter table provider_accounts add column account_health jsonb
    check (account_health is null or jsonb_typeof(account_health) = 'object');
