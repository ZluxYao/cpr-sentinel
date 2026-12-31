import type { AccountTimelineDetail, FastModeConfig, FastModeTier, FastPricingResponse, HealthSnapshot, LifecycleDetailResponse, LifecycleProfileView, LifecycleResponse, MigrationPreview, NormalConcurrencyResponse, OutboundProxy, PassiveStatus, PromptTestResponse, RequestLogDetail, RequestLogPage, SiwcBeginResult, SiwcSlotView, SiwcStatus, TodayUsageSummary, UpstreamErrorPage, Account, Banks, Config, ErrorTrigger, Group, Job, Report, ScheduleState, ScheduleStates, WeComConfig, WeComPreview, WeComState, WeightConfig } from './types'

export async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const host = window.codexProxyPlugin
  if (!host || host.version !== 2) throw new Error('请从 Codex Proxy RS 的插件页面打开')
  const [route, query] = path.split('?')
  // 大列表按正文大小分页；快照变化时从头读取，避免进度刷新拼接不同版本的数据。
  for (let attempt = 0; attempt < 3; attempt++) {
    const params = new URLSearchParams(query)
    let merged: any
    let previousOffset = 0
    let snapshot: string | undefined
    let field: string | undefined
    while (true) {
      const reply = await host.request({ method, path: route!, query: params.toString(), ...(body === undefined ? {} : { contentType: 'application/json', body: JSON.stringify(body) }) })
      let value: any
      try { value = JSON.parse(new TextDecoder().decode(reply.body)) } catch { throw new Error('插件响应格式无效') }
      if (reply.status === 409 && value?.error?.code === 'pagination_changed' && method === 'GET') break
      if (reply.status < 200 || reply.status >= 300) throw new Error(value?.error?.message || `请求失败（HTTP ${reply.status}）`)
      const page = value.pagination
      if (!page) {
        if (merged) throw new Error('插件分页响应无效')
        return value as T
      }
      if (method !== 'GET' || !['jobs', 'accounts', 'models'].includes(page.field) || !Array.isArray(value[page.field]) || typeof page.snapshot !== 'string') throw new Error('插件分页响应无效')
      if (!merged) {
        merged = value; snapshot = page.snapshot; field = page.field
      } else {
        if (page.snapshot !== snapshot || page.field !== field) throw new Error('插件分页快照无效')
        merged[field!].push(...value[field!])
      }
      if (page.nextOffset === null) {
        delete merged.pagination
        return merged as T
      }
      if (!Number.isSafeInteger(page.nextOffset) || page.nextOffset <= previousOffset) throw new Error('插件分页未前进，请刷新')
      previousOffset = page.nextOffset
      params.set('pageOffset', String(page.nextOffset))
      params.set('pageSnapshot', snapshot!)
    }
  }
  throw new Error('数据正在更新，请稍后重试')
}
export interface Bootstrap { config: Config; configRevision: number; healthRevision?: number; wecomState?: WeComState; groups: Group[]; proxies?: OutboundProxy[]; keys: { id: string; name: string }[]; jobs: Job[]; banks: Banks; scheduleStates?: ScheduleStates; nextDue: number | null; scheduleError: string | null; errorTrigger?: ErrorTrigger }
export const api = {
  health: () => request<HealthSnapshot>('GET', 'api/health'),
  healthTimeline: (accountId: string) => request<AccountTimelineDetail>('GET', `api/health/timeline?accountId=${encodeURIComponent(accountId)}`),
  setRenew: (accountId: string, willRenew: boolean | null) => request<{ ok: boolean; accountId: string; willRenew: boolean | null; revision: number }>('POST', 'api/health/renew', { accountId, willRenew }),
  setRegions: (accountIds: string[], region: string | null) => request<{ ok: boolean; updatedIds: string[]; region: string | null; revision: number }>('POST', 'api/health/region', { accountIds, region }),
  passive: () => request<PassiveStatus>('GET', 'api/passive'),
  resetPassive: (accountId: string, requestId: string) => request<{ok:boolean}>('POST', 'api/passive/reset', {accountId, requestId}),
  bootstrap: () => request<Bootstrap>('GET', 'api/bootstrap'),
  accounts: async () => {
    const accounts: Account[] = []; let offset: number | null = 0
    while (offset !== null) {
      const page: { accounts: Account[]; nextOffset: number | null } = await request('GET', `api/accounts?offset=${offset}`)
      accounts.push(...page.accounts)
      if (page.nextOffset !== null && page.nextOffset <= offset) throw new Error('账户分页未前进，请刷新')
      offset = page.nextOffset
    }
    return { accounts }
  },
  normalConcurrency: (refresh = false) => request<NormalConcurrencyResponse>('GET', refresh ? 'api/concurrency/models?refresh=1' : 'api/concurrency/models'),
  todayUsage: (refresh = false) => request<TodayUsageSummary>('GET', refresh ? 'api/usage/today?refresh=1' : 'api/usage/today'),
  logsRequests: (params: {
    page?: number
    pageSize?: number
    range?: string
    status?: string
    errorOrigin?: string
    keyName?: string
    account?: string
    model?: string
    provider?: string
    excludeProbeKey?: boolean
  }) => {
    const q = new URLSearchParams()
    if (params.page) q.set('page', String(params.page))
    if (params.pageSize) q.set('pageSize', String(params.pageSize))
    if (params.range) q.set('range', params.range)
    if (params.status) q.set('status', params.status)
    if (params.errorOrigin) q.set('errorOrigin', params.errorOrigin)
    if (params.keyName?.trim()) q.set('keyName', params.keyName.trim())
    if (params.account?.trim()) q.set('account', params.account.trim())
    if (params.model?.trim()) q.set('model', params.model.trim())
    if (params.provider?.trim()) q.set('provider', params.provider.trim())
    if (params.excludeProbeKey) q.set('excludeProbeKey', '1')
    return request<RequestLogPage>('GET', `api/logs/requests?${q.toString()}`)
  },
  logsDetail: (id: string) =>
    request<RequestLogDetail>('GET', `api/logs/detail?id=${encodeURIComponent(id)}`),
  logsUpstreamErrors: (params: {
    page?: number
    pageSize?: number
    range?: string
    search?: string
    model?: string
    provider?: string
    accountId?: string
    requestId?: string
    excludeProbeKey?: boolean
  }) => {
    const q = new URLSearchParams()
    if (params.page) q.set('page', String(params.page))
    if (params.pageSize) q.set('pageSize', String(params.pageSize))
    if (params.range) q.set('range', params.range)
    if (params.search?.trim()) q.set('search', params.search.trim())
    if (params.model?.trim()) q.set('model', params.model.trim())
    if (params.provider?.trim()) q.set('provider', params.provider.trim())
    if (params.accountId?.trim()) q.set('accountId', params.accountId.trim())
    if (params.requestId?.trim()) q.set('requestId', params.requestId.trim())
    if (params.excludeProbeKey) q.set('excludeProbeKey', '1')
    return request<UpstreamErrorPage>('GET', `api/logs/upstream-errors?${q.toString()}`)
  },
  models: (key: string) => request<{ models: string[] }>('GET', `api/models?keyId=${encodeURIComponent(key)}`),
  progress: (since?: string) => request<{ revision: string; changed: boolean; healthRevision?: number; dispatchReady?: boolean; jobs: Job[] | null; scheduleStates?: ScheduleStates; nextDue: number | null; scheduleError: string | null; errorTrigger?: ErrorTrigger }>('GET', `api/progress${since === undefined ? '' : `?since=${encodeURIComponent(since)}`}`),
  jobs: () => request<{ jobs: Job[]; banks: Banks; scheduleStates?: ScheduleStates; nextDue: number | null; scheduleError: string | null; errorTrigger?: ErrorTrigger }>('GET', 'api/jobs'),
  report: (id: string) => request<Report>('GET', `api/report?id=${encodeURIComponent(id)}`),
  save: (config: Config, revision: number) => request<{ revision: number; config: Config }>('POST', 'api/config', { config, revision }),
  previewConfig: (config: unknown) => request<{ config: Config }>('POST', 'api/config/preview', { config }),
  runPlan: (id:string, revision:number, requestId:string) => request<ScheduleState>('POST','api/schedules/run',{id,revision,requestId}),
  downgrade: (revision:number) => request<Banks>('POST','api/banks/downgrade',{revision,confirm:'2.2.1'}),
  submit: (accountIds: string[], requestId: string) => request<{ submitted: string[] }>('POST', 'api/submit', { accountIds, requestId }),
  dispatch: () => request<{ ok: boolean }>('POST', 'api/dispatch', {}),
  cancel: (id?: string, source?: 'manual' | 'schedule' | 'error_code' | 'passive') => request('POST', 'api/cancel', { id, source }),
  delete: (id: string) => request('POST', 'api/delete', { id }),
  deleteMany: (ids: string[]) => request<{ deleted: number; skipped: number }>('POST', 'api/delete', { ids }),
  retryDisable: (id: string) => request('POST', 'api/retry-disable', { id }),
  retryGroup: (id: string) => request('POST', 'api/retry-group', { id }),
  moveAccountGroup: (accountId: string, group: 'normal' | 'degraded') => request<{ moved: boolean; name?: string }>('POST', `api/move-${group}`, { accountId }),
  refreshAccountToken: (accountId: string) => request<{ ok: boolean; accountId: string; status?: string | null; enabled?: boolean | null; accessTokenExpiresAt?: string | null; accessTokenExpiresAtDisplay?: string | null; subscription?: { expiresAt?: string | null; willRenew?: boolean | null; billingPeriod?: string | null; billingCurrency?: string | null; checkedAt: number } | null }>('POST', 'api/accounts/refresh', { accountId }),
  updateAccountsLimits: (payload: {
    accountIds: string[]
    concurrencyLimit?: number | null
    rpmLimit?: number | null
    outboundProxyId?: string | null
    quota5hLimitPercent?: number | null
    quota7dLimitPercent?: number | null
  }) => request<{ ok: boolean; updatedIds: string[]; quotaUpdatedIds?: string[]; skippedQuotaIds?: string[] }>('POST', 'api/accounts/limits', payload),
  updateAccountSettings: (payload: {
    accountId: string
    name?: string
    notes?: string | null
    enabled?: boolean
    concurrencyLimit?: number | null
    rpmLimit?: number | null
    weight?: number
    groupIds?: string[]
    outboundProxyId?: string | null
    quota5hLimitPercent?: number | null
    quota7dLimitPercent?: number | null
  }) => request<{ ok: boolean; account?: Record<string, unknown> }>('POST', 'api/accounts/update', payload),
  setAccountsEnabled: (accountIds: string[], enabled: boolean) =>
    request<{ ok: boolean; enabled: boolean; updatedIds: string[]; cancelledJobs: number }>('POST', 'api/accounts/enabled', {
      accountIds,
      enabled,
    }),
  deleteAccounts: (accountIds: string[], reason?: string) =>
    request<{ ok: boolean; deletedIds: string[]; deletedCount: number }>('POST', 'api/accounts/delete', {
      accountIds,
      ...(reason?.trim() ? { reason: reason.trim() } : {}),
    }),
  promptTest: (payload: {
    accountIds: string[]
    prompt: string
    systemPrompt?: string
    model?: string
    reasoningEffort?: string
    maxOutputTokens?: number
  }) => request<PromptTestResponse>('POST', 'api/accounts/prompt-test', payload),
  moveAccounts: (accountIds: string[], group: 'normal' | 'degraded' | 'original', targetGroupIds: string[]) => request<{ movedIds: string[] }>('POST', `api/move-${group}`, { accountIds, targetGroupIds }),
  applyNaming: (accountIds?: string[]) => request<{ updated: number; skipped: number; failed: number; errors: string[] }>('POST', 'api/naming/apply', accountIds ? { accountIds } : {}),
  applyWeights: (payload?: { accountIds?: string[]; weights?: WeightConfig; saveRule?: boolean }) =>
    request<{ ok: boolean; updated: number; skipped: number; updatedWeights?: Record<string, number>; weights?: WeightConfig }>('POST', 'api/weights/apply', payload ?? {}),
  setAccountFastMode: (payload: { accountId?: string; accountIds?: string[]; mode: FastModeTier | 'inherit' | null; enableGlobal?: boolean }) =>
    request<{ ok: boolean; updated: number; fastMode: FastModeConfig; revision: number }>('POST', 'api/fast-mode/account', payload),
  fastModePricing: (action: 'status' | 'apply_1x' | 'restore', includeUltrafast = false) =>
    request<FastPricingResponse>('POST', 'api/fast-mode/pricing', { action, includeUltrafast }),
  siwcStatus: () => request<SiwcStatus>('GET', 'api/siwc/status'),
  siwcAction: <T = Record<string, unknown>>(payload: Record<string, unknown>) =>
    request<T>('POST', 'api/siwc/action', payload),
  siwcBegin: (payload: { accountId: string; agentName?: string; forceNew?: boolean }) =>
    request<SiwcBeginResult>('POST', 'api/siwc/action', { action: 'begin', ...payload }),
  siwcComplete: (payload: { sessionId: string; callbackUrl: string; autoVerify?: boolean; autoEnable?: boolean }) =>
    request<{
      ok: boolean
      slot: SiwcSlotView
      verifyResult?: { eligibility: SiwcSlotView['eligibility']; statusCode: number; message: string; slot: SiwcSlotView } | null
      verifyError?: string | null
      toggleResult?: { ok: boolean; slot: SiwcSlotView; adapterSynced: boolean; syncError?: string | null } | null
      toggleError?: string | null
    }>('POST', 'api/siwc/action', { action: 'complete', ...payload }),
  siwcVerify: (accountId: string, model?: string) =>
    request<{ ok: boolean; adapterSynced: boolean; result: { eligibility: SiwcSlotView['eligibility']; statusCode: number; message: string; slot: SiwcSlotView } }>('POST', 'api/siwc/action', { action: 'verify', accountId, ...(model ? { model } : {}) }),
  siwcToggle: (accountId: string, enabled: boolean) =>
    request<{ ok: boolean; slot: SiwcSlotView; adapterSynced: boolean; syncError?: string | null }>('POST', 'api/siwc/action', { action: 'toggle', accountId, enabled }),
  siwcRefresh: (accountId: string) =>
    request<{ ok: boolean; slot: SiwcSlotView }>('POST', 'api/siwc/action', { action: 'refresh', accountId }),
  siwcUnbind: (accountId: string) =>
    request<{ ok: boolean; accountId: string; adapterSynced: boolean }>('POST', 'api/siwc/action', { action: 'unbind', accountId }),
  siwcSync: () =>
    request<{ ok: boolean; configRevision: number; enabledAccountIds: string[] }>('POST', 'api/siwc/action', { action: 'sync' }),
  syncSubscriptions: (accountIds?: string[]) => request<{ synced: number; refreshed?: number; missing: number; failed: number }>('POST', 'api/subscriptions/sync', accountIds ? { accountIds } : {}),
  wecomPreview: (wecom?: WeComConfig, opts?: { slotId?: string; forceRefresh?: boolean }) =>
    request<WeComPreview>('POST', 'api/wecom/preview', {
      ...(wecom ? { wecom } : {}),
      ...(opts?.slotId ? { slotId: opts.slotId } : {}),
      ...(opts?.forceRefresh ? { forceRefresh: true } : {}),
    }),
  wecomTest: (wecom?: WeComConfig, kind: 'test' | 'digest' = 'test', slotId?: string) =>
    request<{ ok: boolean; sentAt: number; markdown: string; state: WeComState }>('POST', 'api/wecom/test', {
      ...(wecom ? { wecom } : {}),
      kind,
      ...(slotId ? { slotId } : {}),
    }),
  lifecycle: () => request<LifecycleResponse>('GET', 'api/lifecycle'),
  lifecycleDetail: (payload: { id: string; range?: string; startMs?: number; endMs?: number; refreshCycles?: boolean }) =>
    request<LifecycleDetailResponse>('POST', 'api/lifecycle/detail', payload),
  syncLifecycle: () => request<LifecycleResponse>('POST', 'api/lifecycle/sync', {}),
  reconcileLifecycle: () => request<LifecycleResponse>('POST', 'api/lifecycle/reconcile', {}),
  updateLifecycle: (patch: Record<string, unknown>) => request<{ profile: LifecycleProfileView }>('POST', 'api/lifecycle/update', patch),
  deleteLifecycle: (ids: string[]) => request<LifecycleResponse & { deleted: number }>('POST', 'api/lifecycle/delete', { ids }),
  resetLifecycle: () => request<LifecycleResponse & { cleared: number }>('POST', 'api/lifecycle/reset', {}),
  previewMigration: (bundle: unknown) => request<MigrationPreview>('POST', 'api/migration/preview', bundle),
  importMigration: (bundle: unknown) => request<{ matchedActive: number; archivedOnly: number; importedCases: number }>('POST', 'api/migration/import', bundle),
  exportSnapshot: () => request<Record<string, unknown>>('GET', 'api/snapshot/export'),
  importSnapshot: (snap: unknown) => request<{ restoredHealth: number; restoredLifecycle: number; configRevision: number }>('POST', 'api/snapshot/import', snap),
  bank: (operation: 'check' | 'apply' | 'rollback' | 'builtin') => request<Banks>('POST', `api/banks/${operation}`, {}),
}
export const date = (value: number | string | null | undefined) => value ? new Date(value).toLocaleString('zh-CN', { hour12: false }) : '—'
export const percent = (n: number | null | undefined) => n == null ? '—' : `${(n * 100).toFixed(1)}%`
export const active = (job?: Job) => !!job && ['queued', 'running'].includes(job.status)
export const verdict = (s: string) => ({ degraded: '确认降智', suspected: '疑似降智', low_confidence: '低置信度复测', inconclusive: '证据不足', no_match: '未降智', queued: '排队中', running: '检测中', failed: '检测失败', interrupted: '已中断', cancelled: '已取消', completed: '已完成' }[s] || s || '尚未检测')
export const statusLabels: Record<string, string> = { normal: '正常', error: '异常', quota_paused: '额度暂停', quota_exhausted: '额度耗尽', rate_limited: '限流' }
export const status = (a: Account) => !a.enabled ? '已停用' : (statusLabels[a.status] || a.status)
