<script setup lang="ts">
import type { Account } from '@/api'
import { ZButton, ZCard, ZConfirmDialog, ZIconButton, ZMenuItem, ZPageHeader, ZPagination, ZPopover, ZTable, ZTableColumnSettings, ZTooltip } from '@codex-proxy/ui'
import { Activity, CalendarClock, Check, ChevronDown, FlaskConical, ListChecks, RefreshCw } from '@lucide/vue'
import { useElementSize, useMediaQuery } from '@vueuse/core'

import { computed, shallowRef, useTemplateRef } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { recheckAccounts } from '@/api'
import AccountIdentityCell from '@/components/account-identity-cell/index.vue'
import AccountPlanBadge from '@/components/account-plan-badge/index.vue'
import AccountGroupMarks from '@/components/AccountGroupMarks.vue'
import EvaluationHistoryStrip from '@/components/evaluation/EvaluationHistoryStrip.vue'
import EvaluationOutputModal from '@/components/evaluation/EvaluationOutputModal.vue'
import LastUsedAtCell from '@/components/LastUsedAtCell.vue'
import ProviderIconGroup from '@/components/ProviderIconGroup.vue'
import { useAccountGroupCatalog } from '@/composables/useAccountGroupCatalog'
import { useAsyncAction } from '@/composables/useAsyncAction'
import { useTableColumnSettings } from '@/composables/useTableColumnSettings'
import { accountIdentityLabel } from '@/utils/accountIdentity'
import { generateRequestId } from '@/utils/operation'
import AccountPreferenceModal from '@/views/evaluations/components/AccountPreferenceModal.vue'
import AccountConcurrencyModal from './components/account-concurrency-modal/index.vue'
import AccountConnectionTestModal from './components/account-connection-test-modal/index.vue'
import AccountCreateModal from './components/account-create-modal/index.vue'
import AccountImportTasks from './components/account-import-tasks/index.vue'
import AccountQuotaPanel from './components/account-quota-panel/index.vue'
import AccountQuotaSummaryCell from './components/account-quota-summary-cell/index.vue'
import AccountSchedule from './components/account-schedule/index.vue'
import AccountStatusBadge from './components/account-status-badge/index.vue'
import AccountBatchEditModal from './components/AccountBatchEditModal.vue'
import AccountEditModal from './components/AccountEditModal.vue'
import AccountExpandButton from './components/AccountExpandButton.vue'
import AccountFilters from './components/AccountFilters.vue'
import AccountOverviewCards from './components/AccountOverviewCards.vue'
import AccountProxyCell from './components/AccountProxyCell.vue'
import AccountTableActions from './components/AccountTableActions.vue'
import AccountUsagePanel from './components/AccountUsagePanel.vue'
import { useAccountEvaluations } from './composables/useAccountEvaluations'
import { useAccountImportTasks } from './composables/useAccountImportTasks'
import { useAccountMutations } from './composables/useAccountMutations'
import { useAccountsQuery } from './composables/useAccountsQuery'
import { useAccountsTable } from './composables/useAccountsTable'
import { accountColumns } from './constants'

const { t } = useI18n({ useScope: 'global' })

const concurrencyAccount = shallowRef<Account | null>(null)
const showSchedule = shallowRef(false)
const showConcurrency = shallowRef(false)
function openConcurrency(account: Account) {
  concurrencyAccount.value = account
  showConcurrency.value = true
}

const router = useRouter()
const showPreference = shallowRef(false)
const refreshOptions = computed(() => [
  {
    label: t('accounts.evaluationActions.refreshEvery', { seconds: 15 }),
    value: '15',
  },
  {
    label: t('accounts.evaluationActions.refreshEvery', { seconds: 30 }),
    value: '30',
  },
  {
    label: t('accounts.evaluationActions.refreshEvery', { seconds: 60 }),
    value: '60',
  },
  {
    label: t('accounts.evaluationActions.refreshPaused'),
    value: '0',
  },
])
const createModal = useTemplateRef('createModal')
const connectionTest = useTemplateRef('connectionTest')
const usageHeading = useTemplateRef<HTMLElement>('usageHeading')
const usageSortButton = computed(() => usageHeading.value?.closest('button'))
const editingAccount = shallowRef<Account>()
const batchAccounts = shallowRef<Account[]>()
const { visibleColumns, columnOptions, setColumnVisible, setColumnOrder, resetColumns } = useTableColumnSettings(accountColumns, 'accounts')
const evaluationVisible = computed(() => visibleColumns.value.some(column => column.key === 'evaluation'))
const wideTable = useMediaQuery('(min-width: 1280px)')
const inlineEvaluation = computed(() => !wideTable.value && evaluationVisible.value)
const { width: tableWidth } = useElementSize(useTemplateRef<HTMLElement>('tableArea'))
const tableColumns = computed(() => {
  const columns = inlineEvaluation.value
    ? visibleColumns.value.filter(column => column.key !== 'evaluation')
    : visibleColumns.value
  if (!tableWidth.value)
    return columns

  // 账号列按两侧固定列之间的空间截断，避免操作按钮盖住账号名和旗子
  const controlWidth = tableWidth.value < 320
    ? 28
    : 32
  const widths: Record<string, number> = tableWidth.value < 448
    ? { expander: controlWidth, selection: controlWidth }
    : {}
  if (tableWidth.value < 352)
    widths.actions = 116
  let available = tableWidth.value
  for (const column of columns) {
    if (column.sticky)
      available -= widths[column.key] ?? column.basisWidth
  }
  const identity = columns.find(column => column.key === 'identity')
  if (identity && available < identity.basisWidth)
    widths.identity = Math.max(104, available)
  return columns.map(column => widths[column.key]
    ? { ...column, width: widths[column.key] }
    : column)
})
const {
  loading,
  refreshing,
  refreshInterval,
  refreshAccounts,
  accounts,
  evaluationSnapshot,
  error: accountQueryError,
  loadAccounts,
  refreshAccountsSilently,
  searchQuery,
  providerQuery,
  statusQuery,
  evaluationStatusQuery,
  groupQuery,
  sort,
  accountSummary,
  accountPagination,
  refreshScheduling,
  replaceAccount,
  handlePageChange,
  handlePageSizeChange,
  handleSortChange,
} = useAccountsQuery({ includeEvaluationHistory: evaluationVisible })
const probeAccounts = computed(() => accounts.value.filter(account => account.capabilities.turnStateProbe))
const accountEvaluations = useAccountEvaluations(probeAccounts, {
  enabled: evaluationVisible,
  prefetched: evaluationSnapshot,
  loading,
  error: accountQueryError,
  reload: () => refreshAccounts(),
})
const { history: evaluationHistory, loading: loadingEvaluations, error: evaluationsError, open: showEvaluationOutput, item: evaluationItem, run: evaluationRun } = accountEvaluations
const { monitoring, states: monitoringStates } = accountEvaluations
const recheckAction = useAsyncAction()
const rechecking = shallowRef<string[]>([])
let recheckSubmission: { fingerprint: string, id: string } | undefined
async function recheck(ids: string[]) {
  const plan = monitoring.value?.plan
  if (!plan || !plan.settings.enabled || !ids.length)
    return
  const fingerprint = JSON.stringify([
    plan.id,
    plan.revision,
    ids.slice().sort(),
  ])
  if (recheckSubmission?.fingerprint !== fingerprint) {
    recheckSubmission = {
      fingerprint,
      id: generateRequestId(),
    }
  }
  const submissionId = recheckSubmission.id
  await recheckAction.run(async () => {
    rechecking.value = ids
    try {
      await recheckAccounts({
        submissionId,
        accountIds: ids,
        plan: { id: plan.id, revision: plan.revision },
      })
      recheckSubmission = undefined
      await refreshAccounts()
    }
    finally { rechecking.value = [] }
  })
}
const evaluationAccountName = (id: string) => accounts.value.find(account => account.id === id)?.name || id

const {
  groups,
  loading: groupsLoading,
  loadGroups,
} = useAccountGroupCatalog()

const {
  selectedIds,
  selectedAccountsById,
  getSelectedAccounts,
  selectedRowKeys,
  expandedRowKeys,
  toggleExpanded,
} = useAccountsTable(accounts)

function reloadAccountsAndGroups() {
  return Promise.all([
    loadAccounts(),
    loadGroups(),
  ])
}

function finishBatchEdit() {
  selectedIds.value = new Set()
  void reloadAccountsAndGroups()
}

const importTasks = useAccountImportTasks({ reload: reloadAccountsAndGroups })
const {
  open: showImportTasks,
  tasks: recentImportTasks,
  selectedId: importTaskId,
  detail: importTaskDetail,
  loading: loadingImportTasks,
  stopping: stoppingImportTask,
  error: importTaskError,
  activeCount: activeImportCount,
} = importTasks

const {
  showDeleteModal,
  showSingleDeleteModal,
  pendingDeleteAccount,
  deleteCount,
  recoveringAccountIds,
  refreshingAccountIds,
  refreshingQuotaAccountIds,
  downloadingCatalogAccountIds,
  togglingSchedulingAccountIds,
  schedulingSelected,
  deletingAccount,
  batchDeleting,
  exportingAccounts,
  exportDisabledReason,
  requestDeleteAccount,
  handleDelete,
  handleBatchDelete,
  handleExportAccounts,
  handleDownloadModelCatalog,
  handleRecover,
  handleRefresh,
  handleRefreshQuota,
  handleQuotaReset,
  handleSetScheduling,
} = useAccountMutations({
  accounts,
  selectedIds,
  selectedAccountsById,
  getSelectedAccounts,
  reload: reloadAccountsAndGroups,
  refreshScheduling,
  replaceAccount,
})
</script>

<template>
  <div class="@container/page flex min-h-(--page-height)! w-full flex-none! flex-col">
    <ZPageHeader
      :title="t('navigation.accounts')"
      :description="t('accounts.page.description')"
    />

    <AccountOverviewCards :summary="accountSummary" />

    <ZCard class="mt-4 grow">
      <template #header>
        <AccountFilters
          v-model:search="searchQuery"
          v-model:status="statusQuery"
          v-model:evaluation-status="evaluationStatusQuery"
          v-model:provider="providerQuery"
          v-model:group="groupQuery"
          :groups="groups"
          :groups-loading="groupsLoading"
          :selected-count="selectedIds.size"
          :scheduling-selected="schedulingSelected"
          :batch-deleting="batchDeleting"
          :exporting-accounts="exportingAccounts"
          :export-disabled-reason="exportDisabledReason"
          :has-import-tasks="recentImportTasks.length > 0"
          :active-import-count="activeImportCount"
          @import-tasks="showImportTasks = true"
          @delete-selected="showDeleteModal = true"
          @export-selected="handleExportAccounts"
          @create="createModal?.open()"
          @edit-selected="batchAccounts = getSelectedAccounts()"
          @set-selected-scheduling="handleSetScheduling('selected', $event)"
        >
          <template #actions>
            <ZButton v-if="selectedIds.size" :loading="recheckAction.loading.value" :disabled="selectedIds.size > 20 || !monitoring?.plan?.settings.enabled" @click="recheck([...selectedIds])">
              <template #icon>
                <Activity class="size-4" aria-hidden="true" />
              </template>
              {{ t('accounts.evaluationActions.recheck') }}
            </ZButton>
            <ZButton v-if="selectedIds.size" :disabled="selectedIds.size > 20" @click="router.push({ path: '/evaluations', query: { accounts: [...selectedIds].join(',') } })">
              <template #icon>
                <FlaskConical class="size-4" aria-hidden="true" />
              </template>
              {{ selectedIds.size > 20 ? t('accounts.evaluationActions.evaluateMax') : t('accounts.evaluationActions.evaluateSelected') }}
            </ZButton>
            <div class="flex shrink-0 items-center gap-1">
              <ZIconButton
                :aria-label="t('accounts.evaluationActions.refreshList')"
                :loading="refreshing"
                :disabled="loading || refreshing"
                @click="refreshAccounts()"
              >
                <template #loading>
                  <RefreshCw class="size-4 animate-spin motion-reduce:animate-none" />
                </template>
                <RefreshCw class="size-4" />
              </ZIconButton>
              <ZPopover placement="bottom-end">
                <template #reference="{ open }">
                  <ZButton
                    v-if="refreshInterval !== '0'"
                    :aria-label="t('accounts.evaluationActions.refreshSetting', { seconds: refreshInterval })"
                    :aria-expanded="open"
                  >
                    {{ t('accounts.evaluationActions.seconds', { seconds: refreshInterval }) }}
                    <ChevronDown class="size-3.5" />
                  </ZButton>
                  <ZIconButton v-else :aria-label="t('accounts.evaluationActions.refreshSettingPaused')" :pressed="open">
                    <ChevronDown class="size-3.5" />
                  </ZIconButton>
                </template>
                <template #default="{ close }">
                  <div class="w-36 p-1.5">
                    <ZMenuItem
                      v-for="option in refreshOptions"
                      :key="option.value"
                      :aria-pressed="refreshInterval === option.value"
                      @click="(refreshInterval = option.value, close())"
                    >
                      <template #icon>
                        <Check v-if="refreshInterval === option.value" class="size-3.5 text-z-link" />
                      </template>
                      {{ option.label }}
                    </ZMenuItem>
                  </div>
                </template>
              </ZPopover>
            </div>
            <ZTooltip v-slot="{ close }" placement="top" effect="light" :offset="6" :show-after="400" :content="t('accounts.schedule.entry')">
              <ZIconButton plain :aria-label="t('accounts.schedule.entry')" aria-haspopup="dialog" :aria-expanded="showSchedule" @click="close(); showSchedule = true">
                <CalendarClock class="size-4.5" aria-hidden="true" />
              </ZIconButton>
            </ZTooltip>
            <ZTableColumnSettings
              :options="columnOptions"
              @change="setColumnVisible"
              @reorder="setColumnOrder"
              @reset="resetColumns"
            />
          </template>
        </AccountFilters>
        <div class="mt-2 flex flex-wrap items-center gap-2 text-z-xs text-z-text-secondary">
          <span v-if="evaluationVisible && monitoring?.plan">正式监测：{{ monitoring.plan.settings.name }} · {{ monitoring.plan.settings.parameters.model }}{{ monitoring.plan.settings.enabled ? '' : ' · 已暂停' }}</span>
          <span v-else-if="evaluationVisible">尚未选择正式监测方案</span>
          <ZButton size="small" text @click="showPreference = true">
            <template #icon>
              <ListChecks class="size-3.5" aria-hidden="true" />
            </template>
            {{ t('accounts.evaluationActions.preference') }}
          </ZButton>
        </div>
        <div v-if="evaluationsError" class="mt-2 flex items-center gap-2 text-z-xs text-z-error-text" role="alert">
          <span>数据刷新失败，显示上次快照</span>
          <ZButton size="small" text :disabled="refreshing" @click="refreshAccounts()">
            <template #icon>
              <RefreshCw class="size-3.5" aria-hidden="true" />
            </template>
            重试刷新
          </ZButton>
        </div>
      </template>

      <template #body>
        <div ref="tableArea" class="flex min-h-0 flex-1 flex-col max-[22.5rem]:-mx-4">
          <!-- 表格行数不参与卡片最小高度计算，让筛选栏换行时仍有空间滚动列表 -->
          <ZTable
            v-model:selected-row-keys="selectedRowKeys"
            class="min-h-100 flex-1 [--z-table-row-height:72px] contain-size @lg/page:min-h-48"
            :class="inlineEvaluation ? '[--z-table-row-height:112px]!' : undefined"
            :columns="tableColumns"
            :data="accounts"
            :loading="loading"
            :expanded-row-keys="expandedRowKeys"
            :sort="sort"
            :empty-text="t('accounts.page.noAccountDataYet')"
            @sort-change="handleSortChange"
          >
            <template #expander="{ row }">
              <AccountExpandButton :account-id="row.id" :expanded-ids="expandedRowKeys" @toggle="toggleExpanded" />
            </template>

            <template #identity="{ row }">
              <AccountIdentityCell :account="row" :schedule-duty="row.scheduleDuty" :daybreak="row.daybreak" show-notes />
              <EvaluationHistoryStrip v-if="inlineEvaluation && row.capabilities.turnStateProbe" class="mt-2" :items="evaluationHistory.get(row.id) ?? []" :monitoring="monitoringStates.get(row.id)" :loading="loadingEvaluations && !evaluationHistory.has(row.id)" error="" @inspect="accountEvaluations.inspect" @retry="accountEvaluations.refresh" />
            </template>

            <template #provider="{ row }">
              <ProviderIconGroup
                icon-hints
                :platform-icon="row.platformIcon" :provider="row.provider"
                :authentication-kind="row.authenticationKind"
              />
            </template>

            <template #outboundProxy="{ row }">
              <AccountProxyCell :proxy="row.outboundProxySummary" :endpoint="row.outboundProxyEndpoint" />
            </template>

            <template #status="{ row }">
              <AccountStatusBadge
                :health="row.health"
                :last-success="row.usage.lastUsedAtFullDisplay"
                :quota="row.quota"
                :status="row.status"
                :error-reason="row.errorReason"
                :error-message="row.errorMessage"
                :rate-limit-recovery-display="row.quota.rateLimitRecoveryDisplay"
                :rate-limit-reason="row.quota.rateLimitReason"
                :protection-rules="row.quota.protectionRules"
                :recovery-probe-required="row.quota.recoveryProbeRequired"
                :next-refresh-at="row.nextRefreshAt"
                :next-refresh-at-display="row.nextRefreshAtDisplay"
              />
            </template>

            <template #evaluation="{ row }">
              <EvaluationHistoryStrip v-if="row.capabilities.turnStateProbe" :items="evaluationHistory.get(row.id) ?? []" :monitoring="monitoringStates.get(row.id)" :loading="loadingEvaluations && !evaluationHistory.has(row.id)" error="" @inspect="accountEvaluations.inspect" @retry="accountEvaluations.refresh" />
              <span v-else class="text-z-text-tertiary" :title="t('accounts.evaluationActions.oauthOnly')">{{ t('accounts.evaluationActions.notApplicable') }}</span>
            </template>
            <template #planType="{ row }">
              <div class="-mx-3 flex min-w-0 justify-center">
                <AccountPlanBadge wrap :upstream="row.upstream" :authentication-kind="row.authenticationKind" :plan-type="row.planType" :plan-type-display="row.planTypeDisplay" />
              </div>
            </template>

            <template #header-usage="{ column }">
              <span ref="usageHeading">{{ column.label }}</span>
            </template>

            <template #usage="{ row }">
              <AccountQuotaSummaryCell :account="row" @show-concurrency="openConcurrency(row)" />
            </template>

            <template #groups="{ row }">
              <div class="flex w-full justify-center">
                <AccountGroupMarks :groups="row.groups" />
              </div>
            </template>

            <template #lastUsedAt="{ row }">
              <LastUsedAtCell :value="row.usage.lastUsedAt" />
            </template>

            <template #actions="{ row }">
              <AccountTableActions
                :account="row"
                :monitoring-allowed="!!monitoring?.plan?.settings.enabled && !!monitoringStates.get(row.id)?.monitored"
                :rechecking="rechecking.includes(row.id)"
                :deleting="deletingAccount"
                :downloading-catalog="downloadingCatalogAccountIds.has(row.id)"
                :recovering="recoveringAccountIds.has(row.id)"
                :refreshing="refreshingAccountIds.has(row.id)"
                :testing="connectionTest?.testingAccountId === row.id"
                :toggling-scheduling="togglingSchedulingAccountIds.has(row.id)"
                @recheck="recheck([$event])"
                @edit="editingAccount = $event"
                @delete="requestDeleteAccount"
                @download-model-catalog="handleDownloadModelCatalog"
                @recover="handleRecover"
                @refresh="handleRefresh"
                @reauthorize="createModal?.reauthorize($event)"
                @test="connectionTest?.open($event)"
                @toggle-scheduling="handleSetScheduling($event, !$event.enabled)"
              />
            </template>

            <template #expanded="{ row }">
              <div class="grid items-stretch gap-3 p-4 lg:grid-cols-[1.05fr_2.45fr] xl:h-77.5">
                <AccountQuotaPanel
                  :account="row"
                  :refreshing="refreshingQuotaAccountIds.has(row.id)"
                  @account-updated="void replaceAccount($event)"
                  @quota-reset="handleQuotaReset"
                  @refresh-quota="handleRefreshQuota"
                />
                <AccountUsagePanel :account="row" />
              </div>
            </template>
          </ZTable>
          <ZTooltip
            v-if="usageSortButton" virtual-triggering :virtual-ref="usageSortButton" :trigger="['hover', 'focus']"
            placement="top" :offset="6" :show-after="400" :content="t('accounts.fields.usageSort')"
          />
          <ZPagination
            v-bind="accountPagination"
            :disabled="loading"
            @current-change="handlePageChange"
            @size-change="handlePageSizeChange"
          />
        </div>
      </template>
    </ZCard>

    <AccountSchedule v-if="showSchedule" v-model="showSchedule" @saved="refreshAccountsSilently" />
    <AccountConcurrencyModal v-model="showConcurrency" :account="concurrencyAccount" />

    <AccountConnectionTestModal ref="connectionTest" @completed="refreshAccountsSilently" />

    <AccountImportTasks
      v-model="showImportTasks"
      :tasks="recentImportTasks"
      :selected-id="importTaskId"
      :detail="importTaskDetail"
      :loading="loadingImportTasks"
      :stopping="stoppingImportTask"
      :error="importTaskError"
      @select="importTasks.select"
      @stop="importTasks.stop"
      @closed="importTasks.refresh(true)"
      @view-accounts="showImportTasks = false; loadAccounts()"
    />

    <AccountCreateModal
      ref="createModal"
      :groups="groups"
      :groups-loading="groupsLoading"
      :reload="reloadAccountsAndGroups"
      @import-task-created="importTasks.created"
    />

    <AccountEditModal
      v-if="editingAccount"
      :account="editingAccount"
      :groups="groups"
      :groups-loading="groupsLoading"
      @catalog-refreshed="refreshAccountsSilently"
      @saved="reloadAccountsAndGroups"
      @closed="editingAccount = undefined"
    />

    <AccountBatchEditModal
      v-if="batchAccounts"
      :accounts="batchAccounts"
      :groups="groups"
      :groups-loading="groupsLoading"
      @catalog-refreshed="refreshAccountsSilently"
      @saved="finishBatchEdit"
      @failed="loadAccounts()"
      @closed="batchAccounts = undefined"
    />

    <ZConfirmDialog
      v-model="showDeleteModal"
      :title="t('common.actions.delete')"
      :description="t('accounts.page.deleteDescription')"
      destructive
      :confirm-text="t('common.actions.delete')"
      :loading="batchDeleting"
      @confirm="handleBatchDelete"
    >
      <p class="m-0">
        {{ t('accounts.page.batchDeleteDescription', { count: deleteCount }) }}
      </p>
    </ZConfirmDialog>

    <ZConfirmDialog
      v-model="showSingleDeleteModal"
      :title="t('accounts.actions.deleteAccount')"
      :description="t('accounts.page.deleteDescription')"
      destructive
      :confirm-text="t('common.actions.delete')"
      :loading="deletingAccount"
      @confirm="handleDelete"
    >
      <p class="m-0 wrap-anywhere">
        {{ t('accounts.page.delete', { value: pendingDeleteAccount ? accountIdentityLabel(pendingDeleteAccount) : t('accounts.page.thisAccount') }) }}
      </p>
    </ZConfirmDialog>
    <AccountPreferenceModal v-model="showPreference" @saved="refreshAccounts()" />
    <EvaluationOutputModal v-model="showEvaluationOutput" :item="evaluationItem" :run="evaluationRun" :account-name="evaluationAccountName" />
  </div>
</template>
