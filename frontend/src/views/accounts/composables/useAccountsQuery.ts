import type { TableColumn } from '@codex-proxy/ui'
import type { Ref } from 'vue'
import type { AccountEvaluationSnapshot } from './useAccountEvaluations'
import type { Account, AccountEvaluationStatus } from '@/api'

import { useDocumentVisibility, useTimeoutPoll } from '@vueuse/core'
import { computed, onMounted, shallowRef, watch } from 'vue'
import { getAccounts } from '@/api'
import { ApiError } from '@/api/request'
import { quotaWindowTokens } from '@/components/account-usage-window/presenter'
import { usePagedQuery } from '@/composables/usePagedQuery'
import { useTableSortState } from '@/composables/useTableSort'
import { errorMessage } from '@/utils/operation'

export function useAccountsQuery(
  visibleColumns: Ref<TableColumn<Account>[]>,
  options: { includeEvaluationHistory: Ref<boolean> },
) {
  const searchQuery = shallowRef('')
  const providerQuery = shallowRef('')
  const statusQuery = shallowRef('')
  const evaluationStatusQuery = shallowRef<AccountEvaluationStatus | ''>('')
  const groupQuery = shallowRef('')
  const sortState = useTableSortState(visibleColumns, 'accounts')
  const refreshInterval = shallowRef('15')
  const refreshing = shallowRef(false)
  const refreshError = shallowRef('')
  const evaluationSnapshot = shallowRef<AccountEvaluationSnapshot>()
  const accountSummary = shallowRef({
    total: 0,
    normal: 0,
    quotaPaused: 0,
    quotaExhausted: 0,
    rateLimited: 0,
    disabled: 0,
    error: 0,
  })

  const query = usePagedQuery({
    tableId: 'accounts',
    initialPageSize: 20,
    load: async ({ page, pageSize }, requestOptions) => {
      try {
        return await getAccounts({
          page,
          pageSize,
          search: searchQuery.value,
          provider: providerQuery.value || undefined,
          status: statusQuery.value || undefined,
          evaluationStatus: evaluationStatusQuery.value || undefined,
          groupId: groupQuery.value || undefined,
          sortBy: Object.keys(sortState.value).join(',') || undefined,
          sortDirection: Object.values(sortState.value).join(',') || undefined,
          includeEvaluationHistory: options.includeEvaluationHistory.value || undefined,
        }, requestOptions)
      }
      catch (cause) {
        if (!requestOptions.signal?.aborted && !(cause instanceof ApiError && cause.kind === 'cancelled'))
          refreshError.value = errorMessage(cause)
        throw cause
      }
    },
    onSuccess: (result) => {
      refreshError.value = ''
      accountSummary.value = result.summary
      evaluationSnapshot.value = {
        accountIds: result.items.filter(account => account.capabilities.turnStateProbe).map(account => account.id),
        items: result.evaluationHistory,
        monitoring: result.monitoring,
      }
    },
  })

  const accountPagination = computed(() => ({
    currentPage: query.page.value,
    pageSize: query.pageSize.value,
    total: query.total.value,
  }))

  watch(() => Math.min(...query.items.value.flatMap(({ quota }) => [
    ...(quota.modelRateLimits ?? []).map(limit => Date.parse(limit.until)),
    ...quota.windows.map(window => window.groupDeniedUntil
      ? Date.parse(window.groupDeniedUntil)
      : Infinity),
  ])), (until, _previous, onCleanup) => {
    const delay = until - Date.now() + 100
    if (!Number.isFinite(delay) || delay > 2_147_483_647)
      return
    // 到期回读同时校准状态、筛选和统计；不在前端推测账号是否已恢复
    const timer = setTimeout(() => void query.execute({ background: true, silent: true }), Math.max(0, delay))
    onCleanup(() => clearTimeout(timer))
  })

  let lastVisibleCheck = Date.now()
  function refreshTimedAccounts() {
    // 给后台复查和一次重试留出时间，切回页面时也覆盖隐藏期间到期的窗口
    const since = lastVisibleCheck - 10 * 60_000
    const now = Date.now()
    lastVisibleCheck = now
    const shouldRefresh = query.items.value.some(account => account.scheduleDuty
      || account.quota.windows.some((window) => {
        if (!window.resetAt)
          return false
        // 上游使用率仍为零时，窗口内也可能已经累计本地 Token
        if (!window.limitReached && (window.usedPercent ?? 0) <= 0 && !quotaWindowTokens(window)?.total)
          return false
        const reset = Date.parse(window.resetAt)
        return reset > since && reset <= now
      }))
    if (shouldRefresh)
      void refreshAccounts(true)
  }

  function handlePageChange(page: number) {
    void query.execute({ page })
  }

  function handlePageSizeChange(pageSize: number) {
    void query.execute({ page: 1, pageSize })
  }

  function refreshScheduling(accountIds: string[], enabled: boolean) {
    // 先同步已保存的开关，实际可用状态、筛选和概览由列表回读校准
    const updated = new Set(accountIds)
    query.items.value = query.items.value.map(account => updated.has(account.id)
      ? { ...account, enabled }
      : account)
    return query.execute({ background: true })
  }

  async function replaceAccount(updated: Account) {
    // 先取消旧查询并应用接口返回的账号，避免旧响应覆盖最新行数据。
    query.invalidate()
    query.items.value = query.items.value.map(account => account.id === updated.id
      ? updated
      : account)

    // 筛选、排序、概览和末页回退仍由回读校准，但不触发整表加载。
    if (!await query.execute({ background: true }))
      return true // 回读失败或被新查询取代时，不依据旧页面取消选择。
    return query.items.value.some(account => account.id === updated.id)
  }

  async function refreshAccounts(silent = false) {
    if (query.loading.value || refreshing.value)
      return
    refreshing.value = true
    try {
      await query.execute({ background: true, silent })
    }
    finally {
      refreshing.value = false
    }
  }

  const visibility = useDocumentVisibility()
  const poll = useTimeoutPoll(
    () => refreshAccounts(true),
    computed(() => Math.max(1, Number(refreshInterval.value)) * 1000),
    { immediate: false },
  )
  watch([visibility, refreshInterval], ([visible, interval], [previousVisibility]) => {
    poll.pause()
    if (visible === 'visible' && interval !== '0') {
      // 已有轮询间隔不超过一分钟，切回页面时再校准排班、额度和模型限流
      if (previousVisibility === 'hidden')
        refreshTimedAccounts()
      poll.resume()
    }
  }, { immediate: true })

  watch(searchQuery, (_value, _previous, onCleanup) => {
    const timer = setTimeout(() => {
      void query.reloadFromStart()
    }, 250)
    onCleanup(() => clearTimeout(timer))
  })

  watch([
    providerQuery,
    statusQuery,
    groupQuery,
    evaluationStatusQuery,
    sortState,
  ], () => {
    void query.reloadFromStart()
  })

  onMounted(() => {
    void query.execute()
  })

  return {
    loading: query.loading,
    error: refreshError,
    refreshing,
    refreshInterval,
    refreshAccounts,
    accounts: query.items,
    evaluationSnapshot,
    loadAccounts: query.execute,
    refreshAccountsSilently: () => query.execute({ silent: true }),
    searchQuery,
    providerQuery,
    statusQuery,
    evaluationStatusQuery,
    groupQuery,
    sortState,
    accountSummary,
    accountPagination,
    refreshScheduling,
    replaceAccount,
    handlePageChange,
    handlePageSizeChange,
  }
}
