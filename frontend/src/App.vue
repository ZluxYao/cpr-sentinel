<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { Activity, CalendarClock, Check, ChevronRight, CircleAlert, CircleCheck, Copy, Globe, History, Layers, ListChecks, LoaderCircle, MessageSquareText, Play, Radio, RefreshCw, RotateCcw, Scale, ScrollText, Search, SearchX, Send, Settings2, ShieldAlert, SlidersHorizontal, Square, Tag, Trash2, TriangleAlert, Users, Zap } from '@lucide/vue'
import { ZButton } from '@codex-proxy/ui/button'
import { ZInput } from '@codex-proxy/ui/input'
import { ZSelect } from '@codex-proxy/ui/select'
import { ZCheckbox } from '@codex-proxy/ui/checkbox'
import { ZSwitch } from '@codex-proxy/ui/switch'
import { ZTable, type TableColumn, type TableSort } from '@codex-proxy/ui/table'
import { ZPagination } from '@codex-proxy/ui/pagination'
import ViewportDialog from './components/ViewportDialog.vue'
import LogsView from './components/LogsView.vue'
import Observations from './components/Observations.vue'
import HealthCell from './components/HealthCell.vue'
import ProbeBarTooltip from './components/ProbeBarTooltip.vue'
import LifecycleView from './components/LifecycleView.vue'
import QuotaSummaryStrip from './components/QuotaSummaryStrip.vue'
import TimelineModal from './components/TimelineModal.vue'
import SiwcAccountModal from './components/SiwcAccountModal.vue'
import { ZEmpty } from '@codex-proxy/ui/empty'
import { normalizePlanTier, planDisplayName, planSortRank, planStyle, planTierClass } from './plans'
import { normalGroups } from './schedules'
import Settings from './components/Settings.vue'
import TriggerDetails from './components/TriggerDetails.vue'
import ToastRegion from './components/ToastRegion.vue'
import { api, active, date, percent, status, statusLabels, verdict } from './api'
import { copyText } from './clipboard'
import { createRequestId } from './request-id'
import { useVisibleArea } from './visible-area'
import { detectionMethodLabels, detectionMethodsOf, detectionModel, usesDetectionMethod } from './types'
import type { Account, AccountHealthView, AccountTimelineDetail, AudioSignal, Banks, Config, DetectionConfig, ErrorTrigger, FastModeConfig, FastModeTier, FastPricingStatus, Group, Job, OutboundProxy, PromptTestResult, Report, ScheduleStates, SiwcSlotView, SiwcStatus, TodayUsageMode, TriggerCode, WeComState, WeightConfig } from './types'

type Tone = 'success' | 'danger' | 'warning' | 'info' | 'primary' | 'neutral'
type Diagnostics = NonNullable<Report['attempts'][number]['diagnostics']>

const tab = ref('accounts'), busy = ref(false), error = ref(''), notice = ref('')
const configLoading = ref(false), configError = ref('')
const accountsLoading = ref(false), accountsReady = ref(false), accountsError = ref('')
const progressError = ref('')
// Which action is running, so only the control that started it shows a spinner.
const pending = ref(''), scrolled = ref(false)
const tabs = [{ key:'accounts', label:'账户检测', icon:Users }, { key:'logs', label:'请求日志', icon:ScrollText }, { key:'lifecycle', label:'生命周期', icon:Layers }, { key:'settings', label:'参数配置', icon:Settings2 }, { key:'history', label:'检测历史', icon:History }, { key:'observations', label:'请求观测', icon:Radio }]
const focusLifecycleId = ref<string | null>(null)
function openLifecycleFor(accountId: string) {
  focusLifecycleId.value = accountId
  tab.value = 'lifecycle'
}
const tabIndex = computed(() => Math.max(0, tabs.findIndex(t => t.key === tab.value)))
const accounts = ref<Account[]>([]), jobs = ref<Job[]>([]), config = ref<Config>(), banks = ref<Banks>()
const healthAccounts = ref<Record<string, AccountHealthView>>({})
const healthRevision = ref(-1)
const healthOf = (a: Account) => healthAccounts.value[a.id]
const hasHealthSignal = (a: Account) => {
  const h = healthOf(a)
  if (!h) return false
  return h.currentState !== 'unknown' || h.bars.length > 0 || (h.recovery?.phase != null && h.recovery.phase !== 'normal')
}

function expiryInfo(a: Account) {
  const sub = healthOf(a)?.subscription
  if (!sub?.expiresAt) return null
  const ts = Date.parse(sub.expiresAt)
  if (!Number.isFinite(ts)) return null
  const days = Math.ceil((ts - clock.value) / 86_400_000)
  const warnDays = config.value?.quotaEstimate?.expiryWarnDays ?? 7
  const d = new Date(ts)
  const dateText = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
  const tone = days <= 0 ? 'danger' : days <= warnDays ? 'warning' : 'neutral'
  const remain = days <= 0 ? '已到期' : `剩${days}天`
  return { dateText, remain, days, tone, willRenew: sub.willRenew }
}

function effectiveRenew(a: Account): { value: boolean | null; manual: boolean } {
  const h = healthOf(a)
  if (h?.renewOverride != null) return { value: h.renewOverride, manual: true }
  if (h?.subscription?.willRenew != null) return { value: h.subscription.willRenew, manual: false }
  return { value: null, manual: false }
}

const renewSaving = ref<Record<string, boolean>>({})
async function toggleRenew(a: Account) {
  if (renewSaving.value[a.id]) return
  const cur = effectiveRenew(a).value
  const next = cur === true ? false : true
  renewSaving.value = { ...renewSaving.value, [a.id]: true }
  const prevHealth = healthAccounts.value[a.id]
  healthAccounts.value = {
    ...healthAccounts.value,
    [a.id]: {
      ...(prevHealth ?? { currentState: 'unknown', blips: 0, bars: [], recentSegments: [] }),
      renewOverride: next,
    },
  }
  try {
    const res = await api.setRenew(a.id, next)
    healthRevision.value = res.revision
  } catch (e) {
    if (prevHealth) healthAccounts.value = { ...healthAccounts.value, [a.id]: prevHealth }
    error.value = (e as Error).message
  } finally {
    const { [a.id]: _, ...rest } = renewSaving.value
    renewSaving.value = rest
  }
}

function normalizeTierKey(planType: string | null | undefined): string {
  return normalizePlanTier(planType)
}

function compactUsd(v: number): string {
  if (!Number.isFinite(v) || v <= 0) return '$0'
  if (v >= 1000) return `$${(v / 1000).toFixed(1)}K`
  if (v >= 100) return `$${Math.round(v)}`
  return `$${v.toFixed(1)}`
}

function accountQuotaInfo(a: Account) {
  const qe = config.value?.quotaEstimate
  const planQuota = qe?.planQuota ?? { plus: 70, team: 70, team5x: 350, pro: 1100, pro100: 550, pro200: 1100, pro500: 2800, go: 30 }
  const estimateFromUsage = qe?.estimateFromUsage ?? true
  const useLimit = qe?.useLimit ?? true
  const tier = normalizeTierKey(a.planType)
  let cap = planQuota[tier]
    ?? (tier.startsWith('pro') ? planQuota.pro ?? 0
      : tier === 'team5x' ? (planQuota.team && planQuota.team <= 150 ? planQuota.team * 5 : 350)
      : 0)
  let source: 'plan' | 'estimate' = 'plan'
  const share = a.quota7dUsed != null ? Math.min(1, Math.max(0, a.quota7dUsed / 100)) : null
  const usedUsd = a.usageCostUsd ?? null
  if (estimateFromUsage && share != null && share >= 0.03 && usedUsd != null && usedUsd > 0) {
    cap = usedUsd / share
    source = 'estimate'
  }
  const limitPct = a.quota7dLimitPercent != null && a.quota7dLimitPercent >= 0 && a.quota7dLimitPercent < 100
    ? a.quota7dLimitPercent
    : null
  const rawRemainingUsd = cap > 0 ? cap * Math.max(0, 1 - (share ?? 0)) : null
  const limitedCapUsd = cap > 0 && limitPct != null ? cap * (limitPct / 100) : null
  const limitedRemainingUsd = cap > 0 && limitPct != null
    ? cap * Math.max(0, limitPct / 100 - (share ?? 0))
    : rawRemainingUsd
  const canSchedule = a.enabled && a.status === 'normal' && !a.quotaLimitReached
  const remainingUsd = cap > 0
    ? (useLimit ? (canSchedule ? limitedRemainingUsd : 0) : rawRemainingUsd)
    : null
  if (cap <= 0 && usedUsd == null) return null
  const parts: string[] = []
  if (usedUsd != null) parts.push(`已用费用 $${usedUsd.toFixed(2)}`)
  if (cap > 0) parts.push(`7天预估总额 $${cap.toFixed(2)}（${source === 'estimate' ? '按消费÷7天比例反推' : '3% 之前按套餐默认'}）`)
  if (limitedCapUsd != null && limitPct != null) {
    parts.push(`限${limitPct}%可用上限 $${limitedCapUsd.toFixed(2)}`)
  }
  if (remainingUsd != null) {
    if (useLimit && !canSchedule) {
      parts.push(`按限制剩余 $0.00（当前不可调度，不限剩余 $${(rawRemainingUsd ?? 0).toFixed(2)}）`)
    } else if (useLimit && limitPct != null) {
      parts.push(`按限制剩余 $${remainingUsd.toFixed(2)}（不限剩余 $${(rawRemainingUsd ?? 0).toFixed(2)}）`)
    } else {
      parts.push(`预计7天剩余 $${remainingUsd.toFixed(2)}`)
    }
  }
  return { usedUsd, capUsd: cap > 0 ? cap : null, remainingUsd, source, title: parts.join(' · ') }
}

const timelineOpen = ref(false)
const timelineAccount = ref<Account | null>(null)
const timelineDetail = ref<AccountTimelineDetail | null>(null)
const timelineInitialBar = ref<{ seriesKey: string; barIndex: number } | null>(null)
const timelineLoading = ref(false)
const availableJobIds = computed(() => new Set(jobs.value.map(j => j.id)))
async function openTimelineModal(a: Account, barRef?: { seriesKey: string; barIndex: number }) {
  timelineAccount.value = a
  timelineInitialBar.value = barRef ? { ...barRef } : null
  const h = healthOf(a)
  const segs = h?.recentSegments ?? []
  let norm = 0, deg = 0
  for (const s of segs) {
    const dur = Math.max(0, (s.end ?? Math.max(clock.value, s.last)) - s.start)
    if (s.state === 'normal') norm += dur
    else deg += dur
  }
  timelineDetail.value = {
    accountId: a.id,
    currentState: h?.currentState ?? 'unknown',
    stateSince: h?.stateSince,
    streakSince: h?.streakSince,
    blips: h?.blips ?? 0,
    pending: h?.pending,
    suitePassed: h?.suitePassed,
    suiteTotal: h?.suiteTotal,
    lastAt: h?.lastAt,
    totalNormalMs: norm,
    totalDegradedMs: deg,
    normalRatio: norm + deg > 0 ? (norm * 100) / (norm + deg) : null,
    switchCount: Math.max(0, segs.length - 1),
    segments: segs,
    bars: h?.bars ?? [],
    recovery: h?.recovery,
    subscription: h?.subscription,
    renewOverride: h?.renewOverride,
  }
  timelineOpen.value = true
  timelineLoading.value = true
  try {
    const full = await api.healthTimeline(a.id)
    if (timelineAccount.value?.id === a.id) timelineDetail.value = full
  } catch { /* Keep immediate snapshot */ }
  finally {
    if (timelineAccount.value?.id === a.id) timelineLoading.value = false
  }
}

function quotaTone(used: number): string {
  return used >= 95 ? 'danger' : used >= 75 ? 'warning' : 'success'
}

function formatResetShort(iso: string | null | undefined, now: number): string {
  if (!iso) return ''
  const ts = Date.parse(iso)
  if (!Number.isFinite(ts)) return ''
  const diff = ts - now
  if (diff <= 0) return '已重置'
  const mins = Math.ceil(diff / 60_000)
  if (mins < 60) return `${mins}m`
  const hours = Math.floor(mins / 60)
  const remM = mins % 60
  if (hours < 24) return remM ? `${hours}h${remM}m` : `${hours}h`
  const days = Math.floor(hours / 24)
  const remH = hours % 24
  return remH ? `${days}天${remH}h` : `${days}天`
}

function applyStripFilter(payload: { plan?: string; result?: string }) {
  plan.value = payload.plan ?? ''
  resultFilter.value = payload.result ?? ''
  queueOnly.value = false
}

function promptIsolateSetup() {
  settingsSection.value = 'actions'
  tab.value = 'settings'
  notice.value = '请先在「降智处理 → 降智隔离分组」中选择一个隔离分组并保存，之后即可一键移入隔离。'
}
const allGroups = ref<Group[]>([])
const allProxies = ref<OutboundProxy[]>([])
const settingsSection = ref('request')
// Saving remounts the settings form. Keep the user's disclosure state.
const fingerprintOpen = ref(false)
const generalOpen = ref(false)
const keys = ref<{ id:string; name:string }[]>([]), revision = ref(0), settingsKey = ref(0), nextDue = ref<number|null>(null), scheduleError = ref<string|null>(null)
const errorTrigger = ref<ErrorTrigger>()
const wecomState = ref<WeComState>()
const lastHit = ref<ErrorTrigger>()
const hitOpen = ref(false)
const timeOfDay = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' })
const hitField = computed(() => {
  const code = errorTrigger.value?.matchedCode
  if (typeof code === 'number') return 'HTTP ' + code
  return code?.replace(/^(HTTP|WebSocket|WS) · /, '').replace(/ 命中$/, '') || '—'
})
function showLastHit() {
  if (!errorTrigger.value?.matchedAt) return
  lastHit.value = { ...errorTrigger.value }
  hitOpen.value = true
}
const search = ref(''), plan = ref(''), state = ref(''), group = ref(''), regionFilter = ref(''), resultFilter = ref(''), renewFilter = ref(''), siwcFilter = ref(''), paidFilter = ref<'' | 'upgradeable' | 'observing' | 'expiring'>(''), page = ref(1), pageSize = ref(100), selected = ref<string[]>([])
const siwcStatus = ref<SiwcStatus | null>(null)
const siwcModalOpen = ref(false)
const siwcModalAccountId = ref<string | null>(null)
const siwcActive = computed(() => Boolean(config.value?.siwcIntegration && siwcStatus.value?.detected))
const siwcModalAccount = computed(() => accounts.value.find(a => a.id === siwcModalAccountId.value) ?? null)
const siwcFilterOptions = [
  { value: '', label: '全部通道' },
  { value: 'active', label: 'SIWC 推理中' },
  { value: 'bound', label: 'SIWC 已绑定' },
  { value: 'ineligible', label: 'SIWC 403' },
  { value: 'native', label: '仅原生 OA' },
]
function siwcSlotOf(a: Account): SiwcSlotView | null {
  if (!siwcActive.value || !siwcStatus.value) return null
  return siwcStatus.value.slots[a.id] ?? null
}
function siwcBadgeInfo(slot: SiwcSlotView): { label: string; cls: string; title: string } {
  if (slot.eligibility === 'ineligible') {
    return {
      label: 'SIWC 403',
      cls: 'is-ineligible',
      title: `SIWC 资格不可用（403，已保持原生 OA）${slot.eligibilityError ? ' · ' + slot.eligibilityError : ''} · 点击管理`,
    }
  }
  if (slot.enabled) {
    return {
      label: 'SIWC',
      cls: 'is-active',
      title: `SIWC 推理通道已启用（api.openai.com/v1/responses · 应用 ${slot.agentName}）· 点击管理或切回原生 OA`,
    }
  }
  if (slot.eligibility === 'verified') {
    return {
      label: 'SIWC 备',
      cls: 'is-standby',
      title: 'SIWC 资格已验证通过（当前走原生 Codex OA）· 点击可一键切换为 SIWC 推理',
    }
  }
  return {
    label: 'SIWC 待验',
    cls: 'is-pending',
    title: '已绑定 SIWC 凭据，待验证资格（当前走原生 Codex OA）· 点击验证并开启',
  }
}
function openSiwcModal(row: Account) {
  siwcModalAccountId.value = row.id
  siwcModalOpen.value = true
}
let siwcRefreshTimer: ReturnType<typeof setTimeout> | undefined
async function loadSiwcStatus(explicit = false) {
  try {
    const next = await api.siwcStatus()
    if (!explicit && siwcStatus.value?.detected && !next.detected) {
      // cpr-siwc increments syncNonce on enable/disable which triggers a brief hot-reload;
      // keep existing status intact and retry once instead of collapsing table columns.
      if (siwcRefreshTimer) clearTimeout(siwcRefreshTimer)
      siwcRefreshTimer = setTimeout(() => {
        void (async () => {
          try {
            const retried = await api.siwcStatus()
            siwcStatus.value = retried
            if (!siwcActive.value) siwcFilter.value = ''
          } catch { /* keep previous snapshot on transient failure */ }
        })()
      }, 1000)
      return
    }
    siwcStatus.value = next
    if (!siwcActive.value) siwcFilter.value = ''
  } catch { /* Non-fatal: SIWC plugin is optional */ }
}
function handleSiwcUpdated(patch?: { accountId: string; slot: SiwcSlotView | null }) {
  if (patch && siwcStatus.value?.detected) {
    const nextSlots = { ...siwcStatus.value.slots }
    if (patch.slot) nextSlots[patch.accountId] = patch.slot
    else delete nextSlots[patch.accountId]
    const values = Object.values(nextSlots)
    const prevSummary = siwcStatus.value.summary
    siwcStatus.value = {
      ...siwcStatus.value,
      slots: nextSlots,
      summary: {
        totalOAuth: prevSummary?.totalOAuth ?? 0,
        orphans: prevSummary?.orphans ?? 0,
        bound: values.length,
        enabled: values.filter(s => s.enabled && s.eligibility !== 'ineligible').length,
        verified: values.filter(s => s.eligibility === 'verified').length,
        ineligible: values.filter(s => s.eligibility === 'ineligible').length,
      },
    }
  }
  if (siwcRefreshTimer) clearTimeout(siwcRefreshTimer)
  siwcRefreshTimer = setTimeout(() => { void loadSiwcStatus(false) }, 900)
}
const DEFAULT_REGION_PRESETS = ['美区', '菲区', '智利', '埃及', '土区', '印度', '巴西', '尼日利亚', '加拿大', '黑充'] as const
const regionPresets = computed<string[]>(() => {
  const saved = config.value?.regionPresets
  return Array.isArray(saved) && saved.length ? saved : [...DEFAULT_REGION_PRESETS]
})
const editingRegionPresets = ref(false)
const newRegionPreset = ref('')
const savingRegionPresets = ref(false)

async function persistRegionPresets(nextList: string[]) {
  if (!config.value) return
  const clean = Array.from(new Set(nextList.map(s => s.trim()).filter(Boolean))).slice(0, 30)
  savingRegionPresets.value = true
  try {
    const r = await api.save({ ...config.value, regionPresets: clean }, revision.value)
    config.value = r.config
    revision.value = r.revision
  } catch (e) {
    error.value = (e as Error).message
  } finally {
    savingRegionPresets.value = false
  }
}

async function addRegionPreset(raw?: string) {
  const val = (raw ?? newRegionPreset.value).trim()
  if (!val) return
  if (val.length > 20) {
    error.value = '地区标签不能超过 20 个字符'
    return
  }
  if (regionPresets.value.includes(val)) {
    newRegionPreset.value = ''
    return
  }
  await persistRegionPresets([...regionPresets.value, val])
  if (raw === undefined) newRegionPreset.value = ''
}

async function removeRegionPreset(label: string) {
  await persistRegionPresets(regionPresets.value.filter(r => r !== label))
}

async function resetRegionPresets() {
  await persistRegionPresets([...DEFAULT_REGION_PRESETS])
}
const CURRENCY_REGION_MAP: Record<string, string> = {
  USD: '美区', PHP: '菲区', CLP: '智利', EGP: '埃及', TRY: '土区',
  INR: '印度', BRL: '巴西', NGN: '尼日利亚', ARS: '阿根廷', KZT: '哈萨克斯坦',
  JPY: '日区', GBP: '英区', EUR: '欧区', CAD: '加拿大', SGD: '新加坡',
  HKD: '港区', TWD: '台区', KRW: '韩区', AUD: '澳区', MXN: '墨西哥',
}
function proxyIpInfo(a: Account): { label: string; kind: 'proxy' | 'direct' | 'disabled'; title: string } {
  const linked = a.outboundProxyId ? allProxies.value.find(p => p.id === a.outboundProxyId) : null
  const cc = (a.proxyCountry || linked?.country || '').trim().toUpperCase()
  const flag = countryFlag(cc)
  const name = (a.outboundProxyName || linked?.name || '').trim()
  const city = (a.proxyCity || linked?.city || a.proxyRegion || linked?.region || '').trim()
  const ip = (a.proxyExitIp || linked?.exitIp || '').trim()
  const isDisabled = linked ? !linked.enabled : false
  if (!a.outboundProxyId && !name && !cc) {
    return { label: '直连', kind: 'direct', title: '代理 IP：未绑定出口代理（直连）\n点击打开账户设置绑定代理' }
  }
  const label = cc ? `${flag ? `${flag} ` : ''}${cc}` : (name.length > 10 ? `${name.slice(0, 10)}…` : name || '代理')
  const lines = [
    `出口代理：${name || a.outboundProxyId || '已绑定'}${isDisabled ? '（已停用）' : ''}`,
    ...(cc || city ? [`代理 IP 地区：${[cc, city].filter(Boolean).join(' · ')}`] : []),
    ...(ip ? [`出口 IP：${ip}`] : []),
    '点击打开账户设置切换代理',
  ]
  return { label, kind: isDisabled ? 'disabled' : 'proxy', title: lines.join('\n') }
}
function regionFromCurrency(code: string | null | undefined): string {
  const cc = (code || '').trim().toUpperCase()
  if (!cc) return ''
  return CURRENCY_REGION_MAP[cc] || cc
}
function billingRegionInfo(a: Account): { label: string; raw: string; source: 'manual' | 'auto' | 'unset'; currency?: string; title: string } {
  const h = healthOf(a)
  const manual = (h?.regionOverride || '').trim()
  const currency = (h?.subscription?.billingCurrency || '').trim().toUpperCase()
  const autoRegion = regionFromCurrency(currency)
  const proxyBits = [
    a.outboundProxyName ? `出口代理：${a.outboundProxyName}` : '',
    a.proxyCountry ? `代理出口：${[a.proxyCountry, a.proxyCity || a.proxyRegion].filter(Boolean).join(' · ')}` : '',
    a.proxyExitIp ? `出口 IP：${a.proxyExitIp}` : '',
  ].filter(Boolean)
  if (manual) {
    const lines = [
      `充值账单地区：${manual}（手动设置）`,
      ...(currency ? [`订阅账单币种：${currency}${autoRegion ? `（${autoRegion}）` : ''}`] : []),
      ...proxyBits,
      '点击打开该账户设置',
    ]
    return { label: manual, raw: manual, source: 'manual', currency: currency || undefined, title: lines.join('\n') }
  }
  if (autoRegion) {
    const lines = [
      `充值账单地区：${autoRegion}（由账单币种 ${currency} 自动识别）`,
      ...proxyBits,
      '点击可手动修改充值地区或账户设置',
    ]
    return { label: autoRegion, raw: autoRegion, source: 'auto', currency, title: lines.join('\n') }
  }
  const lines = [
    '尚未设置充值账单地区（同步订阅后将按账单币种自动识别，也可手动设置）',
    ...proxyBits,
    '点击设置充值地区与账户参数',
  ]
  return { label: '设地区', raw: '', source: 'unset', title: lines.join('\n') }
}
const regionOptions = computed(() => {
  const counts = new Map<string, number>()
  let unset = 0
  for (const a of accounts.value) {
    const r = billingRegionInfo(a).raw
    if (r) counts.set(r, (counts.get(r) || 0) + 1)
    else unset++
  }
  const presetIdx = (r: string) => {
    const i = regionPresets.value.indexOf(r)
    return i >= 0 ? i : 999
  }
  const sorted = [...counts.keys()].sort((a, b) => presetIdx(a) - presetIdx(b) || a.localeCompare(b, 'zh-CN'))
  return [
    { value: '', label: '全部地区' },
    ...sorted.map(r => ({ value: r, label: `${r} (${counts.get(r)})` })),
    ...(unset > 0 ? [{ value: '__unset__', label: `未设置地区 (${unset})` }] : []),
  ]
})
const upgradeDays = computed(() => Math.max(1, config.value?.wecom?.upgradeStreakDays ?? 7))
const expiryWarnDays = computed(() => Math.max(1, config.value?.quotaEstimate?.expiryWarnDays ?? 7))
function isPaidNonPro(a: Account): boolean {
  const tier = normalizeTierKey(a.planType)
  return tier === 'plus' || tier === 'team' || tier === 'go'
}
function matchesPaidFilter(a: Account, kind: 'upgradeable' | 'observing' | 'expiring'): boolean {
  if (kind === 'expiring') {
    const exp = healthOf(a)?.subscription?.expiresAt
    if (!exp) return false
    const ts = Date.parse(exp)
    if (!Number.isFinite(ts)) return false
    const remainDays = Math.ceil((ts - clock.value) / 86_400_000)
    return remainDays <= expiryWarnDays.value
  }
  if (!isPaidNonPro(a) || !a.supported) return false
  const h = healthOf(a)
  const thresholdMs = upgradeDays.value * 86_400_000
  const streakMs = h?.currentState === 'normal' && h.streakSince ? Math.max(0, clock.value - h.streakSince) : null
  const isNormal = accountResultCategory(a) === 'no_match'
  if (kind === 'upgradeable') {
    return isNormal && streakMs != null && streakMs >= thresholdMs
  }
  // observing < N days: paid non-pro account currently normal or recovering with streak < N days
  return (isNormal && (streakMs == null || streakMs < thresholdMs))
    || (h?.recovery?.phase === 'recovering' && (streakMs == null || streakMs < thresholdMs))
}
const paidFilterCounts = computed(() => {
  let upgradeable = 0, observing = 0, expiring = 0
  for (const a of accounts.value) {
    if (matchesPaidFilter(a, 'upgradeable')) upgradeable++
    if (matchesPaidFilter(a, 'observing')) observing++
    if (matchesPaidFilter(a, 'expiring')) expiring++
  }
  return { upgradeable, observing, expiring }
})
function togglePaidFilter(kind: 'upgradeable' | 'observing' | 'expiring') {
  paidFilter.value = paidFilter.value === kind ? '' : kind
}
function countryFlag(code: string | null | undefined): string {
  const cc = (code || '').trim().toUpperCase()
  if (!/^[A-Z]{2}$/.test(cc)) return ''
  return String.fromCodePoint(0x1F1E6 + cc.charCodeAt(0) - 65, 0x1F1E6 + cc.charCodeAt(1) - 65)
}
function proxyOptionLabel(p: OutboundProxy): string {
  const flag = countryFlag(p.country)
  const loc = [p.country, p.city || p.region].filter(Boolean).join(' · ')
  const suffix = [loc, p.exitIp].filter(Boolean).join(' | ')
  return `${flag ? flag + ' ' : ''}${p.name}${suffix ? ` (${suffix})` : ''}${p.enabled ? '' : ' [已停用]'}`
}
const proxyOptions = computed(() => [
  { value: '', label: '直连（不使用代理）' },
  ...allProxies.value.map(p => ({ value: p.id, label: proxyOptionLabel(p) })),
])
const queueOnly = ref(false)
const resultOptions = [{value:'',label:'全部检测结果'},{value:'degraded',label:'降智'},{value:'no_match',label:'未降智'},{value:'other',label:'其他'}]
const renewOptions = [{value:'',label:'全部续订'},{value:'on',label:'已标续订'},{value:'off',label:'已标不续'},{value:'unset',label:'未标记'}]
const resultCategory = (job?: Job) => job?.status === 'completed' && ['degraded','no_match'].includes(job.verdict) ? job.verdict : 'other'
function accountResultCategory(a: Account): 'degraded' | 'no_match' | 'other' {
  const h = healthOf(a)
  if (h) {
    if (h.recovery?.phase === 'recovering' && h.currentState === 'normal' && (h.recovery.passRounds ?? 0) >= 3) return 'no_match'
    if (h.recovery?.phase === 'degraded' || h.recovery?.phase === 'recovering' || h.currentState === 'degraded') return 'degraded'
    if (h.currentState === 'normal') return 'no_match'
  }
  const j = latestCompleted.value.get(a.id)
  if (j?.verdict === 'degraded' || j?.verdict === 'no_match') return j.verdict
  return 'other'
}
const scheduleStates = ref<ScheduleStates>({})
const historyPlan = ref('')
const historyPlans = computed(() => {
  const names = new Map<string,string>()
  for (const job of jobs.value) if (job.plan && !names.has(job.plan.id)) names.set(job.plan.id,job.plan.name)
  return [{value:'',label:'全部定时计划'}, ...Array.from(names, ([value,label]) => ({value,label}))]
})
const historySearch = ref(''), historyVerdict = ref(''), historyPage = ref(1), historySize = ref(20), historySelected = ref<string[]>([])
const report = ref<Report>(), reportOpen = ref(false), roundIndex = ref(0), showAllModels = ref(false)
const confirmIds = ref<string[]>([]), confirmOpen = ref(false), muteTouched = ref(false)
const confirmMode = ref<'standard' | 'prompt'>('standard')
const PROMPT_TEST_STORAGE_KEY = 'cpr-sentinel:prompt-test:v1'
const promptText = ref('')
const promptSystem = ref('')
const promptShowSystem = ref(false)
const promptModel = ref('')
const promptReasoning = ref('')
const promptMaxTokens = ref('1024')
const promptModels = ref<string[]>([])
const promptRunning = ref(false)
const promptError = ref('')
const promptResults = ref<PromptTestResult[]>([])
const promptCopied = ref('')
const promptReasoningOptions = [
  { value: '', label: '默认（不指定）' },
  { value: 'low', label: 'low（快）' },
  { value: 'medium', label: 'medium' },
  { value: 'high', label: 'high' },
  { value: 'xhigh', label: 'xhigh' },
]
const deleteIds = ref<string[]>([]), deleteOpen = ref(false)
let timer: ReturnType<typeof setTimeout> | undefined, clockTimer: ReturnType<typeof setInterval> | undefined
let disposed = false, failures = 0, progressRevision: string | undefined
let progressEpoch = 0, pollingEpoch: number | undefined, accountsEpoch = 0
const clock = ref(Date.now())
const requestIds = new Map<string,string>()
const plans = computed(() => [{ value:'',label:'全部订阅' }, ...Array.from(new Set(accounts.value.map(a => a.planType || 'unknown'))).sort((a, b) => planSortRank(a).localeCompare(planSortRank(b))).map(p => ({ value:p,label:planDisplayName(p) }))])
const groups = computed(() => [{ value:'',label:'全部分组' }, {value:'__ungrouped__',label:'未分组'}, ...Array.from(new Map(accounts.value.flatMap(a => a.groups).map(g => [g.id,g])).values()).map(g => ({value:g.id,label:g.name}))])
const statuses = computed(() => [{value:'',label:'全部账户状态'},{value:'disabled',label:'已停用'},...Array.from(new Set(accounts.value.map(a => a.status))).map(s => ({ value:s,label:statusLabels[s] || s }))])
const accountTone = (a: Account): Tone => !a.enabled ? 'neutral' : ({ normal:'success', error:'danger', quota_paused:'warning', quota_exhausted:'warning', rate_limited:'warning' } as Record<string,Tone>)[a.status] || 'info'
const latest = computed(() => { const result = new Map<string, Job>(); for (const job of jobs.value) if (!result.has(job.accountId)) result.set(job.accountId, job); return result })
const latestCompleted = computed(() => { const result = new Map<string, Job>(); for (const job of jobs.value) if (job.status === 'completed' && (job.verdict === 'degraded' || job.verdict === 'no_match') && !result.has(job.accountId)) result.set(job.accountId, job); return result })
const jobOf = (a: Account) => latest.value.get(a.id)
const isQuotaBlocked = (a: Account) => Boolean(a.quotaLimitReached || a.status === 'quota_paused' || a.status === 'quota_exhausted')
const canDetect = (a: Account) => !!config.value && a.enabled && a.supported && !isQuotaBlocked(a) && !processingAccounts.value.has(a.id)
const filtered = computed(() => accounts.value.filter(a => {
  const ren = effectiveRenew(a).value
  const reg = billingRegionInfo(a).raw
  const kw = search.value.trim().toLowerCase()
  return (!plan.value || (a.planType || 'unknown') === plan.value)
    && (!state.value || (state.value === 'disabled' ? !a.enabled : a.enabled && a.status === state.value))
    && (!group.value || (group.value === '__ungrouped__' ? !a.groups.length : a.groups.some(g => g.id === group.value)))
    && (!regionFilter.value || (regionFilter.value === '__unset__' ? !reg : reg === regionFilter.value))
    && (!kw || `${a.name} ${a.email || ''} ${a.id} ${reg} ${a.outboundProxyName || ''} ${a.notes || ''}`.toLowerCase().includes(kw))
    && (!queueOnly.value || jobs.value.some(j => j.accountId === a.id && active(j)))
    && (!resultFilter.value || (a.supported ? accountResultCategory(a) : 'other') === resultFilter.value)
    && (!renewFilter.value || (renewFilter.value === 'on' ? ren === true : renewFilter.value === 'off' ? ren === false : ren === null))
    && (!siwcActive.value || !siwcFilter.value || (() => {
      const s = siwcSlotOf(a)
      if (siwcFilter.value === 'active') return Boolean(s?.enabled && s.eligibility !== 'ineligible')
      if (siwcFilter.value === 'bound') return Boolean(s)
      if (siwcFilter.value === 'ineligible') return s?.eligibility === 'ineligible'
      if (siwcFilter.value === 'native') return !(s?.enabled && s.eligibility !== 'ineligible')
      return true
    })())
    && (!paidFilter.value || matchesPaidFilter(a, paidFilter.value))
}))
const accountSort = ref<TableSort | undefined>({ key: 'identity', direction: 'asc' })
const collator = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' })
const statusOrder = ['normal', 'rate_limited', 'quota_exhausted', 'quota_paused', 'error']
function accountSortValue(a: Account, key: string) {
  switch (key) {
    case 'identity': return a.name || a.email || a.id
    case 'plan': return planSortRank(a.planType)
    case 'groups': return a.groups.map(g => g.name).sort(collator.compare).join('、')
    case 'status': return !a.enabled ? 6 : statusOrder.includes(a.status) ? statusOrder.indexOf(a.status) : 5
    case 'time': return jobOf(a)?.finishedAt || jobOf(a)?.createdAt || 0
    case 'result': {
      const job = jobOf(a)
      return !a.supported ? '暂不支持' : job ? verdict(shownVerdict(job)) : '尚未检测'
    }
    default: return ''
  }
}
const sortedAccounts = computed(() => {
  const sort = accountSort.value
  if (!sort) return filtered.value
  const direction = sort.direction === 'asc' ? 1 : -1
  return filtered.value.map(row => ({ row, value: accountSortValue(row, sort.key) }))
    .sort((a,b) => direction * collator.compare(String(a.value), String(b.value)))
    .map(item => item.row)
})
const visible = computed(() => sortedAccounts.value.slice((page.value-1)*pageSize.value,page.value*pageSize.value))
// Fixed destinations are shared. Original memberships belong to each account.
const manualOriginal = computed(() => !!config.value?.manualRestoreOriginal)
const normalTargets = computed(() => config.value ? normalGroups(config.value) : [])
const degradedTargets = computed(() => config.value?.targetGroupId ? [config.value.targetGroupId] : [])
const canSelect = (a: Account) => !processingAccounts.value.has(a.id)
const pageCandidates = computed(() => visible.value.filter(canSelect))
const selectedAccounts = computed(() => {
  const ids = new Set(selected.value)
  return accounts.value.filter(a => ids.has(a.id))
})
const selectedEnabledAccounts = computed(() => selectedAccounts.value.filter(a => a.enabled))
const selectedDisabledAccounts = computed(() => selectedAccounts.value.filter(a => !a.enabled))
const togglingEnabled = ref<Record<string, boolean>>({})

async function toggleAccountsEnabled(rows: Account[], nextEnabled: boolean) {
  const targetRows = rows.filter(r => r.enabled !== nextEnabled)
  if (!targetRows.length) return
  const ids = targetRows.map(r => r.id)
  const nextBusy = { ...togglingEnabled.value }
  for (const id of ids) nextBusy[id] = true
  togglingEnabled.value = nextBusy
  error.value = ''
  try {
    const res = await api.setAccountsEnabled(ids, nextEnabled)
    const updatedSet = new Set(res.updatedIds?.length ? res.updatedIds : ids)
    for (const acct of accounts.value) {
      if (updatedSet.has(acct.id)) acct.enabled = nextEnabled
    }
    if (!nextEnabled && res.cancelledJobs > 0) {
      void refreshJobs()
    }
    const label = targetRows.length === 1
      ? (targetRows[0].email || targetRows[0].name || targetRows[0].id)
      : `${targetRows.length} 个账户`
    if (nextEnabled) {
      notice.value = `已开启 ${label} 的 CPR 调度与哨兵检测。`
    } else if (res.cancelledJobs > 0) {
      notice.value = `已停止 ${label} 的 CPR 调度，并自动停止了 ${res.cancelledJobs} 个进行中/排队检测任务。`
    } else {
      notice.value = `已停止 ${label} 的 CPR 调度与哨兵检测。`
    }
  } catch (e) {
    error.value = (e as Error).message
  } finally {
    const cleared = { ...togglingEnabled.value }
    for (const id of ids) delete cleared[id]
    togglingEnabled.value = cleared
  }
}
const chosen = computed(() => selectedAccounts.value.filter(canDetect))
const allPage = computed(() => pageCandidates.value.length > 0 && pageCandidates.value.every(a => selected.value.includes(a.id)))
const activeJobs = computed(() => jobs.value.filter(j => active(j)).length)
const manualJobs = computed(() => jobs.value.filter(j => j.source === 'manual' && active(j)).length)
const scheduledJobs = computed(() => jobs.value.filter(j => j.source === 'schedule' && active(j)).length)
const passiveJobs = computed(() => jobs.value.filter(j => j.source === 'passive' && active(j)).length)
const triggeredJobs = computed(() => jobs.value.filter(j => j.source === 'error_code' && active(j)).length)
const runningJobs = computed(() => jobs.value.filter(j => j.status === 'running').length)
const queueBreakdown = computed(() => [['手动', manualJobs.value], ['定时', scheduledJobs.value], ['日志触发', triggeredJobs.value], ['被动触发', passiveJobs.value]].filter(([, n]) => n).map(([label, n]) => `${label} ${n}`).join(' · '))
const detectable = computed(() => accounts.value.filter(a => a.enabled && a.supported && !isQuotaBlocked(a)).length)
const quotaPausedCount = computed(() => accounts.value.filter(a => a.enabled && a.supported && isQuotaBlocked(a)).length)
const disabledCount = computed(() => accounts.value.filter(a => !a.enabled).length)
const degradedCount = computed(() => accounts.value.filter(a => a.supported && accountResultCategory(a) === 'degraded').length)
const noMatchCount = computed(() => accounts.value.filter(a => a.supported && accountResultCategory(a) === 'no_match').length)
const untestedCount = computed(() => accounts.value.filter(a => a.supported && !jobOf(a) && !hasHealthSignal(a)).length)
const listMode = computed(() => queueOnly.value ? 'queue' : resultFilter.value === 'degraded' ? 'degraded' : resultFilter.value ? '' : 'all')
const filtersActive = computed(() => !!(search.value.trim() || plan.value || state.value || group.value || regionFilter.value || resultFilter.value || renewFilter.value || (siwcActive.value && siwcFilter.value) || paidFilter.value || queueOnly.value))
function clearFilters() { search.value=''; plan.value=''; state.value=''; group.value=''; regionFilter.value=''; resultFilter.value=''; renewFilter.value=''; siwcFilter.value=''; paidFilter.value=''; queueOnly.value=false }
const historyFiltersActive = computed(() => !!(historySearch.value.trim() || historyVerdict.value || historyPlan.value))
function clearHistoryFilters() { historySearch.value=''; historyVerdict.value=''; historyPlan.value='' }
const firstLoad = computed(() => accountsLoading.value && !accountsReady.value)
const enabledPlans = computed(() => config.value?.schedules?.filter(p => p.schedule.enabled) ?? [])
const firstPlan = computed(() => enabledPlans.value.find(p => scheduleStates.value[p.id]?.nextDue === nextDue.value) ?? enabledPlans.value[0])
const autoEnabled = computed(() => !!enabledPlans.value.length || !!config.value?.schedule.enabled)
const autoPeriod = computed(() => {
  if (enabledPlans.value.length > 1) return `${enabledPlans.value.length} / ${config.value?.schedules?.length} 个计划启用`
  const s = firstPlan.value?.schedule ?? config.value?.schedule
  if (!s?.enabled) return '已关闭'
  if (s.kind === 'daily') return `每日 ${s.time}`
  const m = s.intervalMinutes
  if (m < 60) return `每 ${m} 分钟`
  if (m % 60 === 0) return `每 ${m / 60} 小时`
  return `每 ${Math.floor(m / 60)} 小时 ${m % 60} 分`
})
const autoTitle = computed(() => {
  const s = firstPlan.value?.schedule ?? config.value?.schedule
  if (!s?.enabled) return '定时检测已关闭，可在参数配置中开启'
  return s.kind === 'daily' ? `定时检测：每日 ${s.time}（${s.timezone}）` : `定时检测：每 ${s.intervalMinutes} 分钟`
})
const pad = (n: number) => String(n).padStart(2, '0')
const dayStart = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime()
function shortWhen(value: number) {
  const at = new Date(value), now = new Date(clock.value)
  const time = `${pad(at.getHours())}:${pad(at.getMinutes())}`
  const days = Math.round((dayStart(at) - dayStart(now)) / 86_400_000)
  if (days === 0) return time
  if (days === 1) return `明天 ${time}`
  return `${at.getMonth() + 1}月${at.getDate()}日 ${time}`
}
/** Compact past timestamp for dense lists; the full value goes into a tooltip. */
function when(value?: number | null) {
  if (!value) return '—'
  const diff = clock.value - value
  if (diff >= 0 && diff < 45_000) return '刚刚'
  if (diff >= 0 && diff < 3_600_000) return `${Math.max(1, Math.round(diff / 60_000))} 分钟前`
  const at = new Date(value), now = new Date(clock.value)
  const time = `${pad(at.getHours())}:${pad(at.getMinutes())}`
  const days = Math.round((dayStart(now) - dayStart(at)) / 86_400_000)
  if (days === 0) return `今天 ${time}`
  if (days === 1) return `昨天 ${time}`
  if (at.getFullYear() === now.getFullYear()) return `${at.getMonth() + 1}月${at.getDate()}日 ${time}`
  return `${at.getFullYear()}/${at.getMonth() + 1}/${at.getDate()}`
}
const nextRun = computed(() => autoEnabled.value ? nextDue.value : null)
const runWhen = computed(() => nextRun.value == null ? '—' : nextRun.value <= clock.value + 2000 ? '现在' : shortWhen(nextRun.value))
const triggerTone = computed<Tone>(() => !errorTrigger.value?.enabled ? 'neutral' : errorTrigger.value.error ? 'warning' : 'success')

const isActive = (s: string) => ['queued','running'].includes(s)
const shownVerdict = (j: Job | Report) => isActive(j.status) || j.status !== 'completed' ? j.status : j.verdict
const verdictTone = (v: string): Tone => ({ degraded:'danger', suspected:'warning', low_confidence:'warning', inconclusive:'neutral', no_match:'success', queued:'info', running:'primary', failed:'warning', interrupted:'warning', cancelled:'neutral' } as Record<string,Tone>)[v] || 'neutral'
const sourceLabel = (source?: string, code?: TriggerCode | null, name?: string) => source === 'schedule' ? (name ? '定时 · '+name : '定时') : source === 'passive' ? '被动触发' : source === 'error_code' ? `日志触发${code ? ` ${code}` : ''}` : '手动'
const degradedModels = computed(() => new Set(config.value?.degradedModels ?? []))

const history = computed(() => jobs.value.filter(j => (!historyPlan.value || j.plan?.id === historyPlan.value) && (!historySearch.value || `${j.accountName} ${j.accountId}`.toLowerCase().includes(historySearch.value.toLowerCase())) && (!historyVerdict.value || resultCategory(j) === historyVerdict.value)))
const historyCounts = computed(() => { const c: Record<string, number> = { degraded:0, no_match:0, other:0 }; for (const j of jobs.value) { const k = resultCategory(j); c[k] = (c[k] ?? 0) + 1 } return c })
const historyDeletable = (j: Job) => !active(j) && !['pending','attempting'].includes(j.disableState) && !['pending','attempting'].includes(j.groupState)
const historyCandidates = computed(() => history.value.filter(historyDeletable))
const selectedHistory = computed(() => jobs.value.filter(j => historySelected.value.includes(j.id) && historyDeletable(j)))
const allHistory = computed(() => historyCandidates.value.length > 0 && historyCandidates.value.every(j => historySelected.value.includes(j.id)))
const visibleHistory = computed(() => history.value.slice((historyPage.value-1)*historySize.value,historyPage.value*historySize.value))
const currentRound = computed(() => report.value?.rounds[roundIndex.value])
watch([search,plan,state,group,regionFilter,resultFilter,renewFilter,siwcFilter,paidFilter,queueOnly,pageSize,accountSort], () => { page.value=1 })
watch([historySearch,historyVerdict,historyPlan,historySize], () => { historyPage.value=1 })
watch(filtered, a => { page.value=Math.min(page.value,Math.max(1,Math.ceil(a.length/pageSize.value))) })
watch(history, a => { historyPage.value=Math.min(historyPage.value,Math.max(1,Math.ceil(a.length/historySize.value))) })
watch(() => report.value?.id, () => { showAllModels.value=false })

const baseColumns: TableColumn<Account>[] = [{key:'select',label:'',kind:'selection',width:40},{key:'identity',label:'账户',sortable:true,kind:'identity',minWidth:164},{key:'plan',label:'订阅 / 额度 / 到期',sortable:true,kind:'custom',minWidth:200},{key:'groups',label:'分组 / 地区',sortable:true,kind:'custom',minWidth:114},{key:'status',label:'状态 / 负载',sortable:true,kind:'custom',width:130},{key:'result',label:'检测结果',sortable:true,kind:'custom',minWidth:224},{key:'time',label:'检测时间',sortable:true,kind:'custom',width:92},{key:'actions',label:'操作',kind:'actions',width:402}]
const columns = computed<TableColumn<Account>[]>(() =>
  baseColumns.map(c => c.key === 'actions' ? { ...c, width: siwcActive.value ? 458 : 402 } : c),
)
const mobileSortOptions = [{value:'',label:'默认排序'}, ...baseColumns.filter(c => c.sortable).flatMap(c => [
  { value:c.key, label:c.label + '升序' }, { value:'-' + c.key, label:c.label + '降序' },
])]
const mobileSort = computed({
  get: () => accountSort.value ? (accountSort.value.direction === 'desc' ? '-' : '') + accountSort.value.key : '',
  set: (key: string) => { accountSort.value = key ? {key:key.replace(/^-/, ''), direction:key.startsWith('-') ? 'desc' : 'asc'} : undefined },
})
const historyColumns: TableColumn<Job>[] = [{key:'select',label:'',kind:'selection',width:48},{key:'account',label:'账户',kind:'identity',minWidth:230},{key:'result',label:'结论',kind:'custom',minWidth:240},{key:'model',label:'最高候选',kind:'custom',minWidth:200},{key:'createdAt',label:'检测时间',kind:'custom',width:196},{key:'actions',label:'操作',kind:'actions',width:132}]

function selectOne(id:string,checked:boolean) { selected.value=checked ? Array.from(new Set([...selected.value,id])) : selected.value.filter(x => x !== id) }
function selectPage(checked:boolean) { const ids=pageCandidates.value.map(a => a.id); selected.value=checked ? Array.from(new Set([...selected.value,...ids])) : selected.value.filter(id => !ids.includes(id)) }
function selectHistoryOne(id:string,checked:boolean) { historySelected.value=checked ? Array.from(new Set([...historySelected.value,id])) : historySelected.value.filter(x => x !== id) }
function selectHistoryAll(checked:boolean) { const ids=historyCandidates.value.map(j => j.id); historySelected.value=checked ? Array.from(new Set([...historySelected.value,...ids])) : historySelected.value.filter(id => !ids.includes(id)) }
// 旧的轮询可能还在分页，不能让它覆盖新配置对应的任务和计划。
function invalidateProgress() {
  progressEpoch++
  progressRevision = undefined
  failures = 0
  progressError.value = ''
}
async function refreshJobs() {
  const r = await api.jobs()
  invalidateProgress()
  jobs.value = r.jobs
  banks.value = r.banks
  scheduleStates.value = r.scheduleStates ?? {}
  nextDue.value = r.nextDue
  scheduleError.value = r.scheduleError
  errorTrigger.value = r.errorTrigger ?? errorTrigger.value
}
function byteSize(bytes: number) {
  return bytes < 100 ? `${bytes} B` : `${(bytes/1024).toFixed(1)} KB`
}
function progressText(j: Job | Report) {
  const p=j.progress
  if (j.status==='queued' && !p) return `${j.message} · 已排队 ${Math.max(0,Math.floor((clock.value-(j.createdAt ?? clock.value))/1000))} 秒`
  if (!p || !active(j as Job)) return j.message
  const labels: Record<string,string>={preparing:'正在准备挑战',requesting:'正在发送请求',waiting_response:'等待模型响应',receiving:'正在接收回答',waiting_validation:'已保存回答，等待校验',validating:'正在校验样本',waiting_score:'已获得有效样本，等待评分',scoring:'正在分析结果',waiting_retry:'等待重试',waiting_retest:'等待复测',cancelling:'正在取消检测',waiting_request:'本次调用剩余时间不足，等待下一次执行',next_challenge:j.message}
  const remaining=p.detail.nextAt ? Math.max(0,Math.ceil((p.detail.nextAt-clock.value)/1000)) : 0
  const attemptLimit='config' in j ? j.config.failureRetries+1 : j.attemptLimit ?? 5
  if (p.stage==='waiting_retry' || p.stage==='waiting_retest') {
    const overdue=Math.max(0,Math.floor((clock.value-(p.detail.nextAt ?? clock.value))/1000))
    return `${j.message || labels[p.stage]}${j.roundAttempts ? `（本轮已尝试 ${j.roundAttempts}/${attemptLimit} 次）` : ''} · ${remaining>0 ? `${remaining} 秒后可执行` : `已到执行时间，排队 ${overdue} 秒`}`
  }
  const stale=Math.max(0,Math.floor((clock.value-(p.updatedAt || p.stageStartedAt))/1000))
  if (p.stage==='receiving' && stale>=8) return `进度已过期（${stale} 秒未更新），等待后台恢复`
  if (stale>=90) return `进度长时间未更新（${stale} 秒），等待后台恢复`
  const elapsed=Math.max(0,Math.floor((clock.value-p.stageStartedAt)/1000))
  const d=p.detail
  const traffic=d.outputBytes != null ? ` · 正文 ${byteSize(d.outputBytes)}` : d.receivedBytes ? ` · 流数据 ${byteSize(d.receivedBytes)}` : ''
  return `${labels[p.stage] || j.message} · ${elapsed} 秒${traffic}`
}
/** Secondary line under a verdict: live progress, failures and follow-up
    actions. Parts that only restate the verdict are dropped. */
const verdictLabels = new Set(['degraded','suspected','low_confidence','inconclusive','no_match','queued','running','failed','interrupted','cancelled','completed'].flatMap(v => [verdict(v), `已${verdict(v)}`]))
function detailText(j: Job | Report) {
  const running = isActive(j.status)
  const message = running ? progressText(j) : (j.message || '').split('；').map(s => s.trim()).filter(s => s && !verdictLabels.has(s)).join('；')
  if (j.status !== 'failed' && (!running || (j.progress && j.progress.stage !== 'waiting_retry'))) return message
  const failure = 'attempts' in j
    ? (j.progress || !running ? j.attempts.at(-1)?.diagnostics?.failure : jobs.value.find(job => job.id === j.id)?.failure)
    : j.failure
  const code = failure?.code ?? failure?.httpStatus
  const reason = code != null ? `错误码 · ${code}` : failure?.classification ? `失败分类 · ${failure.classification}` : ''
  return [reason, message].filter(Boolean).join('；')
}
// A check that failed says nothing about degradation, so it stays out of red.
const detailClass = (j: Job | Report) => j.status === 'failed' ? 'text-warning' : /失败/.test(j.message || '') ? 'text-danger' : ''
function diagText(d: Diagnostics) {
  return `耗时 ${(d.elapsedMs/1000).toFixed(1)} 秒${d.outputBytes != null ? ` · 正文 ${byteSize(d.outputBytes)}` : ''} · 流数据 ${byteSize(d.receivedBytes)}${d.budgetMs != null ? ` · 本次请求窗口 ${(d.budgetMs/1000).toFixed(1)} 秒` : ''}`
}
function retryWait(ms: number) {
  const seconds = Math.ceil(ms / 1000)
  const minutes = Math.floor(seconds / 60)
  const remainder = seconds % 60
  return minutes ? `${minutes} 分钟${remainder ? ` ${remainder} 秒` : ''}` : `${seconds} 秒`
}

const reportTop = computed(() => {
  const s = report.value?.rounds.slice().reverse().find(round => round.score != null)?.score
  if (!s) return undefined
  return { model: s.prediction, label: s.results.find(r => r.model === s.prediction)?.label || s.prediction, probability: s.probability }
})
const thresholdShown = computed(() => { const p = report.value?.config?.degradedPercent ?? 0; return p > 0 && p < 100 })
const reportDegraded = computed(() => new Set(report.value?.config?.degradedModels ?? []))
const sortedResults = computed(() => [...(currentRound.value?.score?.results ?? [])].sort((a, b) => (b.probability ?? b.score ?? 0) - (a.probability ?? a.score ?? 0)))
// Ranking-only rounds have no probability: scale the bar by ranking score relative to the top candidate.
const barWidth = (r: { probability: number | null; score?: number }) => {
  if (r.probability != null) return r.probability * 100
  const scores = sortedResults.value.map(x => x.score ?? 0), max = Math.max(...scores), min = Math.min(...scores)
  return max > min ? ((r.score ?? 0) - min) / (max - min) * 100 : 0
}
const rankingOnly = computed(() => currentRound.value?.score != null && currentRound.value.score.probability == null)
const TOP_MODELS = 8
const shownResults = computed(() => showAllModels.value ? sortedResults.value : sortedResults.value.filter((r, i) => i < TOP_MODELS || reportDegraded.value.has(r.model)))
const hiddenModels = computed(() => sortedResults.value.length - sortedResults.value.filter((r, i) => i < TOP_MODELS || reportDegraded.value.has(r.model)).length)
const audioLabels: Record<AudioSignal, string> = {
  unsupported: '模型明确拒绝音频输入，计入降智确认轮数。',
  too_short: '上游返回 audio_too_short（音频太短），判为未降智。',
  accepted: '上游完整回复 AUDIO，判为未降智。',
  not_detected: '模型回复 NONE，未识别到音频附件。计入降智确认轮数。',
}
const roundMethod = computed(() => currentRound.value?.method ?? report.value?.config.detectionMethod)
const methodNames = (c: DetectionConfig | undefined) => detectionMethodsOf(c).map(method => detectionMethodLabels[method]).join(' → ')
const checkModels = (c: DetectionConfig) => {
  const methods = new Set(detectionMethodsOf(c))
  if (c.confirmationMethod) methods.add(c.confirmationMethod)
  const models = [...methods].map(method => detectionModel(c, method))
  if (new Set(models).size === 1) return models[0]
  return [...methods].map(method => `${detectionMethodLabels[method]} · ${detectionModel(c, method)}`).join('，')
}
const snapshot = computed(() => {
  const r = report.value, c = r?.config
  if (!r || !c) return []
  const planRows = r.plan ? [
    ['定时计划', r.plan.name], ['计量 Key', c.keyId], ['并行上限', c.maxConcurrency === 0 ? '不限（最多 100）' : c.maxConcurrency],
    ['确认降智后停用', c.autoDisable?'是':'否'], ['降智移组',c.autoMoveGroup?groupName(c.targetGroupId):'关闭'],
  ] : []
  const common = [
    ...planRows,
    ['检测前移组', c.moveBeforeDetection ? groupName(c.pendingGroupId) : '关闭'],
    ['未降智自动移回', c.autoRestore || r.plan?.autoRestore ? restoreLabel(c, r.originalGroupIds) : '关闭'],
    ['检测顺序', methodNames(c)], ['确认复检', c.confirmationMethod ? detectionMethodLabels[c.confirmationMethod] : '不要求'],
    ['请求模型', checkModels(c)],
    ['连续确认轮数', `${c.confirmationRounds} 轮`], ['失败后重试', `${c.failureRetries} 次`], ['复测与重试间隔', `${c.retryDelaySeconds} 秒`],
    ['单次请求超时', `${c.timeoutSeconds} 秒`], ['请求被拒绝后', c.requestRejectedAction === 'disable' ? '停止账户调度' : '保留调度'],
  ] as [string, string | number][]
  if (usesDetectionMethod(c, 'audio')) {
    common.push(['音频样本', 'demo.wav · 10 ms'])
  }
  if (!usesDetectionMethod(c, 'fingerprint')) return common
  return [
    ...common,
    ['指纹推理强度', c.reasoningEffort || '默认'], ['温度', c.temperature ?? '默认'], ['最大输出', `${c.maxOutputTokens} tokens`],
    ['降智判定阈值', `${c.degradedPercent}%`], ['低置信度阈值', `${c.lowConfidencePercent}%`],
    ['低置信度复测', `${c.lowConfidenceRetries} 次`], ['每轮挑战数', `${c.challengesPerRound ?? 1} 个`], ['判定规则', c.degradeRule === 'target_mismatch' ? '与目标模型不匹配' : '出现降级模型'], ['降智模型', c.degradedModels?.join('、') || '—'], ['检测器版本', r.bankCommit?.slice(0,12) || '—'], ['lm-detector 提交', r.engineCommit?.slice(0,12) || '—'],
  ] as [string, string | number][]
})
const confirmAccounts = computed(() => confirmIds.value.map(id => accounts.value.find(a => a.id === id)).map(a => a ? a.email || a.name : ''))
const keyName = computed(() => keys.value.find(k => k.id === config.value?.keyId)?.name || config.value?.keyId || '—')

// A separate POST owns the model streams. Never block submit, progress or
// cancellation on it. CPR maintenance remains available without an open page.
let dispatching=false, dispatchAfter=0
async function dispatchQueue() {
  if (disposed || dispatching || Date.now()<dispatchAfter) return
  dispatching=true
  try {
    await api.dispatch()
  } catch (e) {
    dispatchAfter=Date.now()+10000
    if (!disposed) error.value=`即时调度未完成，后台将检查队列。${(e as Error).message}`
  } finally {
    dispatching=false
  }
}

async function refreshProgress(epoch: number) {
  const r=await api.progress(progressRevision)
  if (disposed || epoch !== progressEpoch) return
  progressRevision=r.revision; scheduleStates.value=r.scheduleStates??{}; nextDue.value=r.nextDue; scheduleError.value=r.scheduleError; errorTrigger.value=r.errorTrigger ?? errorTrigger.value
  if (r.healthRevision != null && r.healthRevision !== healthRevision.value) void loadHealth()
  if (r.dispatchReady) void dispatchQueue()
  if (!r.changed || !r.jobs) return
  const previousActions=new Map(jobs.value.map(j=>[j.id,j]))
  jobs.value=r.jobs
  if (r.jobs.some(j=>{
    const prev=previousActions.get(j.id)
    return (j.triggerGroupVerified && !prev?.triggerGroupVerified)
      || (j.disableState==='disabled' && prev?.disableState!==j.disableState)
      || (j.groupState==='moved' && prev?.groupState!==j.groupState)
  })) void loadAccounts()
  const current=report.value
  if (reportOpen.value && current) {
    const job=r.jobs.find(j=>j.id===current.id)
    if (job && (job.attemptCount!==current.attempts.length || job.roundCount!==current.rounds.length || job.status!==current.status || job.disableState!==current.disableState || job.groupState!==current.groupState || job.triggerGroupVerified!==current.triggerGroupVerified)) {
      const updated=await api.report(current.id)
      if (!disposed && epoch === progressEpoch && reportOpen.value && report.value === current) {
        const followingLatest=roundIndex.value>=current.rounds.length-1
        report.value=updated
        if (followingLatest) roundIndex.value=Math.max(0,updated.rounds.length-1)
      }
    } else if (job && report.value?.id===current.id) {
      report.value={...current,progress:job.progress,message:job.message}
    }
  }
}
function schedulePoll(delay?: number) {
  if (timer) clearTimeout(timer)
  if (disposed || document.hidden || !config.value) return
  timer=setTimeout(poll,delay ?? (failures ? Math.min(30000,1000*2**failures) : (activeJobs.value || jobs.value.some(j=>[j.disableState,j.groupState].some(s=>['pending','attempting'].includes(s)))) ? 1000 : 10000))
}
async function poll() {
  if (disposed || document.hidden || pollingEpoch === progressEpoch) return
  const epoch = progressEpoch
  pollingEpoch = epoch
  try {
    await refreshProgress(epoch)
    if (epoch !== progressEpoch) return
    failures = 0
    progressError.value = ''
  } catch (e) {
    if (epoch !== progressEpoch) return
    failures++
    if (!progressRevision || failures >= 3) progressError.value = (e as Error).message
  } finally {
    if (pollingEpoch === epoch) {
      pollingEpoch = undefined
      schedulePoll(epoch === progressEpoch ? undefined : 0)
    }
  }
}
function visibilityChanged() { if (document.hidden) {if(timer) clearTimeout(timer)} else {clock.value=Date.now(); schedulePoll(0)} }

// 首屏、手动刷新、任务状态变化和移组核对都只允许最新一次读取更新页面。
async function loadAccounts(mode: 'refresh' | 'verify' = 'refresh') {
  const epoch = ++accountsEpoch
  accountsLoading.value = true
  accountsError.value = ''
  try {
    const { accounts: rows } = await api.accounts()
    if (!disposed && epoch === accountsEpoch) {
      accounts.value = rows
      accountsReady.value = true
      if (config.value?.siwcIntegration) void loadSiwcStatus()
    }
    return rows
  } catch (e) {
    if (mode === 'verify') throw e
    if (!disposed && epoch === accountsEpoch) accountsError.value = (e as Error).message
    return []
  } finally {
    if (epoch === accountsEpoch) accountsLoading.value = false
  }
}
async function action(fn: () => Promise<void>, key = '') { if(busy.value) return; busy.value=true; pending.value=key; error.value=''; notice.value=''; try { await fn() } catch(e) { error.value=(e as Error).message } finally { busy.value=false; pending.value=''; schedulePoll(0) } }
async function loadHealth() {
  try {
    const h = await api.health()
    if (!disposed) {
      healthAccounts.value = h.accounts ?? {}
      healthRevision.value = h.revision ?? 0
    }
  } catch { /* Non-fatal: keep previous snapshot */ }
}
async function loadConfig() {
  if (configLoading.value) return
  configLoading.value = true
  configError.value = ''
  try {
    const b = await api.bootstrap()
    invalidateProgress()
    config.value = b.config
    if (!b.configRevision) config.value.schedule.timezone = Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
    revision.value = b.configRevision
    banks.value = b.banks
    keys.value = b.keys
    allGroups.value = b.groups
    allProxies.value = b.proxies ?? []
    jobs.value = b.jobs
    scheduleStates.value = b.scheduleStates ?? {}
    nextDue.value = b.nextDue
    scheduleError.value = b.scheduleError
    errorTrigger.value = b.errorTrigger
    wecomState.value = b.wecomState
    settingsKey.value++
    void loadHealth()
    void loadSiwcStatus()
    schedulePoll(0)
  } catch (e) { configError.value = (e as Error).message }
  finally { configLoading.value = false }
}
function loadPromptTestDraft() {
  try {
    const raw = localStorage.getItem(PROMPT_TEST_STORAGE_KEY)
    if (raw) {
      const saved = JSON.parse(raw) as { prompt?: string; system?: string; model?: string; reasoning?: string; maxTokens?: number }
      if (typeof saved.prompt === 'string' && !promptText.value) promptText.value = saved.prompt
      if (typeof saved.system === 'string' && !promptSystem.value) promptSystem.value = saved.system
      if (typeof saved.model === 'string' && saved.model.trim()) promptModel.value = saved.model.trim()
      if (typeof saved.reasoning === 'string') promptReasoning.value = saved.reasoning
      if (typeof saved.maxTokens === 'number' && saved.maxTokens >= 16) promptMaxTokens.value = String(saved.maxTokens)
    }
  } catch {}
  if (!promptModel.value.trim()) {
    promptModel.value = (config.value?.probeModel || config.value?.requestModel || '').trim()
  }
}

function savePromptTestDraft() {
  try {
    localStorage.setItem(PROMPT_TEST_STORAGE_KEY, JSON.stringify({
      prompt: promptText.value,
      system: promptSystem.value,
      model: promptModel.value.trim(),
      reasoning: promptReasoning.value,
      maxTokens: Number(promptMaxTokens.value) || 1024,
    }))
  } catch {}
}

async function ensurePromptModels() {
  const keyId = config.value?.keyId?.trim()
  if (!keyId || promptModels.value.length) return
  try {
    const res = await api.models(keyId)
    promptModels.value = res.models ?? []
  } catch {}
}

function prepareConfirmDialog(ids: string[], mode: 'standard' | 'prompt') {
  confirmIds.value = ids
  confirmMode.value = mode
  muteTouched.value = false
  error.value = ''
  promptError.value = ''
  promptResults.value = []
  loadPromptTestDraft()
  if (mode === 'prompt') void ensurePromptModels()
  confirmOpen.value = true
}

async function openSubmit(ids:string[]) {
  if (busy.value) return
  if (config.value?.skipDetectConfirm) { confirmIds.value=ids; await submit(); return }
  prepareConfirmDialog(ids, 'standard')
}

function openPromptTest(ids: string[]) {
  if (busy.value || !ids.length) return
  prepareConfirmDialog(ids, 'prompt')
}

watch(confirmMode, mode => {
  if (mode === 'prompt') {
    loadPromptTestDraft()
    void ensurePromptModels()
  }
})

async function runPromptTest() {
  if (promptRunning.value) return
  const targetIds = confirmIds.value.slice(0, 10)
  if (!targetIds.length) { promptError.value = '请先选择至少一个账户'; return }
  const prompt = promptText.value.trim()
  if (!prompt) { promptError.value = '请输入要发送的提示词'; return }
  savePromptTestDraft()
  promptError.value = ''
  promptRunning.value = true
  promptResults.value = []
  try {
    const maxTok = Math.min(16384, Math.max(16, Math.round(Number(promptMaxTokens.value) || 1024)))
    const res = await api.promptTest({
      accountIds: targetIds,
      prompt,
      ...(promptSystem.value.trim() ? { systemPrompt: promptSystem.value.trim() } : {}),
      ...(promptModel.value.trim() ? { model: promptModel.value.trim() } : {}),
      reasoningEffort: promptReasoning.value,
      maxOutputTokens: maxTok,
    })
    if (res.model && !promptModel.value.trim()) promptModel.value = res.model
    promptResults.value = res.results ?? []
  } catch (e) {
    promptError.value = (e as Error).message
  } finally {
    promptRunning.value = false
  }
}

function promptAccountLabel(accountId: string): string {
  const a = accounts.value.find(x => x.id === accountId)
  return a ? (a.email || a.name || accountId) : accountId
}

function formatPromptRawError(raw?: string | null): string {
  if (!raw) return ''
  const s = raw.trim()
  try { return JSON.stringify(JSON.parse(s), null, 2) } catch { return s }
}

async function copyPromptVal(key: string, text: string | null | undefined) {
  if (!text) return
  if (await copyText(text)) {
    promptCopied.value = key
    setTimeout(() => { if (promptCopied.value === key) promptCopied.value = '' }, 1600)
  }
}
async function toggleConfirm() {
  await action(async () => {
    const r=await api.save({...config.value!, skipDetectConfirm:!config.value!.skipDetectConfirm},revision.value)
    config.value=r.config; revision.value=r.revision; muteTouched.value=true
  }, 'mute-confirm')
}
async function submit() {
  await action(async () => {
    const signature=[...confirmIds.value].sort().join(',')
    let id=requestIds.get(signature)
    if (!id) { id=createRequestId(); requestIds.set(signature,id) }
    const {submitted} = await api.submit(confirmIds.value,id)
    const skipped = confirmIds.value.length - submitted.length
    requestIds.delete(signature)
    if (submitted.length) { dispatchAfter=0; void dispatchQueue() }
    confirmOpen.value=false
    selected.value=selected.value.filter(id => !confirmIds.value.includes(id))
    await refreshJobs()
    notice.value=skipped ? `已提交 ${submitted.length} 个账户，跳过 ${skipped} 个已有任务的账户。` : '检测任务已保存，已请求立即执行。'
  }, 'submit')
}
async function save(c: Config) {
  await action(async () => {
    const r = await api.save(c, revision.value)
    config.value = r.config
    revision.value = r.revision
    settingsKey.value++
    // action 结束即触发全量进度刷新，保存成功不依赖历史列表的分页结果。
    invalidateProgress()
    void loadHealth()
    void loadSiwcStatus()
    notice.value = '参数已保存。'
  }, 'save')
}
async function syncSubscriptions() {
  await action(async () => {
    const r = await api.syncSubscriptions()
    await loadHealth()
    if (r.refreshed) void loadAccounts()
    notice.value = `订阅到期已同步：成功 ${r.synced} 个${r.refreshed ? `（自动刷令牌 ${r.refreshed} 个）` : ''}${r.missing ? `，无订阅信息 ${r.missing} 个` : ''}${r.failed ? `，失败 ${r.failed} 个` : ''}。`
  }, 'sync-subs')
}
// ── One-click tier weight (CPR priority) modal ───────────────────────────────
const WEIGHT_TIERS = [
  { key: 'team5x', label: 'Team 5x' },
  { key: 'team', label: 'Team 1x' },
  { key: 'pro500', label: 'Pro 500' },
  { key: 'pro200', label: 'Pro 200' },
  { key: 'pro100', label: 'Pro 100' },
  { key: 'plus', label: 'Plus' },
  { key: 'go', label: 'Go' },
  { key: 'free', label: 'Free' },
] as const
function defaultWeightConfig(): WeightConfig {
  return {
    defaultWeight: 1,
    tiers: { team5x: 100, team: 100, pro500: 1, pro200: 1, pro100: 1, pro: 1, plus: 1, go: 1, free: 1, unknown: 1 },
  }
}
const weightsOpen = ref(false)
const weightsDraft = ref<WeightConfig>(defaultWeightConfig())
const weightsError = ref('')
const weightsTargetRows = computed(() => {
  const base = selectedAccounts.value.length ? selectedAccounts.value : accounts.value
  return base.filter(a => a.supported)
})
const weightsTierCounts = computed(() => {
  const counts: Record<string, number> = {}
  for (const a of weightsTargetRows.value) {
    const k = normalizeTierKey(a.planType) || 'unknown'
    counts[k] = (counts[k] || 0) + 1
  }
  return counts
})
function draftWeightForAccount(a: Account, w: WeightConfig): number {
  const k = normalizeTierKey(a.planType)
  if (k && Number.isFinite(Number(w.tiers[k]))) return Number(w.tiers[k])
  if (k === 'pro200' && Number.isFinite(Number(w.tiers.pro))) return Number(w.tiers.pro)
  if (k === 'team5x' && Number.isFinite(Number(w.tiers.team))) return Number(w.tiers.team)
  return Number(w.defaultWeight) || 1
}
const weightsPreviewDiff = computed(() => {
  let change = 0, same = 0
  for (const a of weightsTargetRows.value) {
    const target = draftWeightForAccount(a, weightsDraft.value)
    if ((a.weight ?? 1) === target) same++
    else change++
  }
  return { change, same }
})
function openWeightsDialog() {
  weightsError.value = ''
  const src = config.value?.weights
  const def = defaultWeightConfig()
  const clamp = (v: unknown, fb: number) => {
    const n = Math.round(Number(v))
    return Number.isFinite(n) && n >= 1 ? Math.min(100, n) : fb
  }
  const mergedTiers: Record<string, number> = { ...def.tiers }
  if (src?.tiers) {
    for (const [k, v] of Object.entries(src.tiers)) {
      mergedTiers[k] = clamp(v, def.tiers[k] ?? 1)
    }
  }
  weightsDraft.value = {
    defaultWeight: clamp(src?.defaultWeight, def.defaultWeight),
    tiers: mergedTiers,
  }
  weightsOpen.value = true
}
function applyWeightPreset(kind: 'team_top' | 'all_default' | 'tiered') {
  weightsError.value = ''
  if (kind === 'team_top') {
    weightsDraft.value = defaultWeightConfig()
  } else if (kind === 'all_default') {
    weightsDraft.value = {
      defaultWeight: 1,
      tiers: { team5x: 1, team: 1, pro500: 1, pro200: 1, pro100: 1, pro: 1, plus: 1, go: 1, free: 1, unknown: 1 },
    }
  } else {
    weightsDraft.value = {
      defaultWeight: 1,
      tiers: { team5x: 100, team: 90, pro500: 50, pro200: 20, pro100: 10, pro: 20, plus: 5, go: 2, free: 1, unknown: 1 },
    }
  }
}
async function submitWeights(fromSettings = false) {
  weightsError.value = ''
  const draft = fromSettings ? (config.value?.weights ?? defaultWeightConfig()) : weightsDraft.value
  const tiers: Record<string, number> = {}
  const defW = Math.round(Number(draft.defaultWeight))
  if (!Number.isInteger(defW) || defW < 1 || defW > 100) {
    weightsError.value = '默认权重须为 1 至 100 的整数'
    return
  }
  for (const [k, raw] of Object.entries(draft.tiers)) {
    const n = Math.round(Number(raw))
    if (!Number.isInteger(n) || n < 1 || n > 100) {
      weightsError.value = `套餐 ${k} 的权重须为 1 至 100 的整数`
      return
    }
    tiers[k] = n
  }
  tiers.pro = tiers.pro200 ?? tiers.pro ?? defW
  const payloadWeights: WeightConfig = { defaultWeight: defW, tiers }
  const accountIds = !fromSettings && selectedAccounts.value.length ? selectedAccounts.value.map(a => a.id) : undefined
  busy.value = true
  pending.value = 'apply-weights'
  error.value = ''
  try {
    const res = await api.applyWeights({
      ...(accountIds ? { accountIds } : {}),
      weights: payloadWeights,
      saveRule: !fromSettings,
    })
    if (res.weights && config.value) {
      config.value = { ...config.value, weights: res.weights }
    }
    const map = res.updatedWeights ?? {}
    if (Object.keys(map).length) {
      accounts.value = accounts.value.map(a => map[a.id] != null ? { ...a, weight: map[a.id] } : a)
    }
    weightsOpen.value = false
    notice.value = res.updated > 0
      ? `已按权重规则更新 ${res.updated} 个账户（${res.skipped} 个已符合跳过）。`
      : `全部 ${res.skipped} 个目标账户均已符合当前权重规则，无需改动。`
  } catch (e) {
    const msg = (e as Error).message
    if (fromSettings) error.value = msg
    else weightsError.value = msg
  } finally {
    busy.value = false
    pending.value = ''
  }
}

// ── Per-plan & per-account Fast / Ultrafast acceleration modal ───────────────
const FAST_MODE_OPTIONS: { value: FastModeTier; label: string }[] = [
  { value: 'default', label: '跟随客户端' },
  { value: 'fast', label: '强制 Fast (priority)' },
  { value: 'ultrafast', label: '强制 Ultrafast' },
  { value: 'disabled', label: '强制关闭 Fast' },
]
const FAST_MODE_SHORT: Record<FastModeTier, string> = {
  default: '跟随',
  fast: 'Fast',
  ultrafast: 'Ultrafast',
  disabled: '禁Fast',
}
function defaultFastModeConfig(): FastModeConfig {
  return {
    enabled: false,
    defaultMode: 'default',
    tiers: { team5x: 'fast', team: 'fast', pro500: 'default', pro200: 'default', pro100: 'default', pro: 'default', plus: 'default', go: 'default', free: 'default', unknown: 'default' },
    accounts: {},
  }
}
function fastModeTierForPlan(fm: FastModeConfig, planType?: string | null): FastModeTier {
  const k = normalizeTierKey(planType)
  if (k && fm.tiers[k]) return fm.tiers[k]!
  if (k === 'pro200' && fm.tiers.pro) return fm.tiers.pro
  if (k === 'team5x' && fm.tiers.team) return fm.tiers.team
  return fm.defaultMode || 'default'
}
function effectiveFastModeForAccount(a: Account): { mode: FastModeTier; source: 'off' | 'account' | 'tier'; inherited: FastModeTier } {
  const fm = config.value?.fastMode
  const inherited = fm ? fastModeTierForPlan(fm, a.planType) : 'default'
  if (!fm?.enabled) return { mode: 'default', source: 'off', inherited }
  const ov = fm.accounts?.[a.id]
  if (ov) return { mode: ov, source: 'account', inherited }
  return { mode: inherited, source: 'tier', inherited }
}
const fastModeToolbarSummary = computed(() => {
  const fm = config.value?.fastMode
  if (!fm?.enabled) return ''
  const active = WEIGHT_TIERS.filter(t => fm.tiers[t.key] && fm.tiers[t.key] !== 'default')
  const ovCount = Object.keys(fm.accounts ?? {}).length
  if (active.length === 2 && active.every(t => t.key === 'team' || t.key === 'team5x') && fm.tiers.team === fm.tiers.team5x && ovCount === 0) {
    return `Team ${FAST_MODE_SHORT[fm.tiers.team!]}`
  }
  if (active.length === 1 && ovCount === 0) {
    return `${active[0]!.label} ${FAST_MODE_SHORT[fm.tiers[active[0]!.key]!]}`
  }
  return ovCount > 0 ? `已开 · ${ovCount}单号` : '已开启'
})
const fastModeOpen = ref(false)
const fastModeDraft = ref<FastModeConfig>(defaultFastModeConfig())
const fastModeError = ref('')
const fastPricingStatus = ref<FastPricingStatus | null>(null)
const fastPricingBusy = ref<'' | 'status' | 'apply_1x' | 'restore'>('')
const fastPricingIncludeUltra = ref(false)
const fastPricingNote = ref('')
const fastModeAllTierCounts = computed(() => {
  const counts: Record<string, number> = {}
  for (const a of accounts.value) {
    if (!a.supported) continue
    const k = normalizeTierKey(a.planType) || 'unknown'
    counts[k] = (counts[k] || 0) + 1
  }
  return counts
})
const fastModeDraftPreview = computed(() => {
  let fast = 0, ultrafast = 0, disabled = 0
  if (!fastModeDraft.value.enabled) return { fast, ultrafast, disabled }
  for (const a of accounts.value) {
    if (!a.supported) continue
    const m = fastModeDraft.value.accounts?.[a.id] ?? fastModeTierForPlan(fastModeDraft.value, a.planType)
    if (m === 'fast') fast++
    else if (m === 'ultrafast') ultrafast++
    else if (m === 'disabled') disabled++
  }
  return { fast, ultrafast, disabled }
})
function openFastModeDialog() {
  fastModeError.value = ''
  const src = config.value?.fastMode
  const def = defaultFastModeConfig()
  fastModeDraft.value = {
    enabled: Boolean(src?.enabled),
    defaultMode: src?.defaultMode ?? def.defaultMode,
    tiers: { ...def.tiers, ...(src?.tiers ?? {}) },
    accounts: { ...(src?.accounts ?? {}) },
  }
  fastModeOpen.value = true
  fastPricingNote.value = ''
  void loadFastPricingStatus()
}
async function loadFastPricingStatus() {
  fastPricingBusy.value = 'status'
  try {
    const res = await api.fastModePricing('status')
    fastPricingStatus.value = res.status
  } catch (e) {
    fastModeError.value = (e as Error).message
  } finally {
    if (fastPricingBusy.value === 'status') fastPricingBusy.value = ''
  }
}
async function runFastPricingAction(action: 'apply_1x' | 'restore') {
  if (fastPricingBusy.value) return
  fastModeError.value = ''
  fastPricingNote.value = ''
  fastPricingBusy.value = action
  try {
    const res = await api.fastModePricing(action, fastPricingIncludeUltra.value)
    fastPricingStatus.value = res.status
    if (action === 'apply_1x') {
      fastPricingNote.value = res.updated > 0
        ? `已将 ${res.updated} 个 OpenAI 模型的 Fast 档位设为 1x 标准价（当前 ${res.status.fast1xModels}/${res.status.totalFastModels} 个 1x）。`
        : `全部 ${res.status.totalFastModels} 个 OpenAI Fast 模型均已是 1x 标准价。`
    } else {
      const changed = res.updated + res.reset
      fastPricingNote.value = changed > 0
        ? `已恢复 ${changed} 个 OpenAI 模型的官方 Fast 价格（其他自定义单价与倍率已保留）。`
        : '当前没有需要恢复的 Fast 价格覆盖。'
    }
  } catch (e) {
    fastModeError.value = (e as Error).message
  } finally {
    fastPricingBusy.value = ''
  }
}
function applyFastModeModalPreset(kind: 'team_fast' | 'team_fast_strict' | 'team_ultrafast' | 'all_default') {
  fastModeError.value = ''
  const base: Record<string, FastModeTier> = {
    team5x: 'default', team: 'default', pro500: 'default', pro200: 'default', pro100: 'default', pro: 'default', plus: 'default', go: 'default', free: 'default', unknown: 'default',
  }
  if (kind === 'team_fast') {
    fastModeDraft.value.enabled = true
    base.team5x = 'fast'
    base.team = 'fast'
    fastModeDraft.value.defaultMode = 'default'
  } else if (kind === 'team_fast_strict') {
    fastModeDraft.value.enabled = true
    base.team5x = 'fast'
    base.team = 'fast'
    base.pro500 = 'disabled'
    base.pro200 = 'disabled'
    base.pro100 = 'disabled'
    base.pro = 'disabled'
    base.plus = 'disabled'
    base.go = 'disabled'
    base.free = 'disabled'
    fastModeDraft.value.defaultMode = 'disabled'
  } else if (kind === 'team_ultrafast') {
    fastModeDraft.value.enabled = true
    base.team5x = 'ultrafast'
    base.team = 'ultrafast'
    fastModeDraft.value.defaultMode = 'default'
  } else {
    fastModeDraft.value.enabled = false
    fastModeDraft.value.defaultMode = 'default'
  }
  fastModeDraft.value.tiers = base
}
async function submitFastModeDialog() {
  if (!config.value) return
  fastModeError.value = ''
  const tiers = { ...fastModeDraft.value.tiers }
  tiers.pro = tiers.pro200 ?? tiers.pro ?? fastModeDraft.value.defaultMode
  const nextFast: FastModeConfig = {
    enabled: fastModeDraft.value.enabled,
    defaultMode: fastModeDraft.value.defaultMode,
    tiers,
    accounts: { ...(fastModeDraft.value.accounts ?? {}) },
  }
  busy.value = true
  pending.value = 'save-fast-mode'
  error.value = ''
  try {
    const res = await api.save({ ...config.value, fastMode: nextFast }, revision.value)
    config.value = res.config
    revision.value = res.revision
    fastModeOpen.value = false
    notice.value = nextFast.enabled
      ? `已保存并立即生效 Fast 加速策略（当前命中 ${fastModeDraftPreview.value.fast} 个 Fast / ${fastModeDraftPreview.value.ultrafast} 个 Ultrafast 账号）。`
      : '已关闭 Fast / Ultrafast 自动加速策略。'
  } catch (e) {
    fastModeError.value = (e as Error).message
  } finally {
    busy.value = false
    pending.value = ''
  }
}

async function applyNamingAll(accountIds?: string[]) {
  await action(async () => {
    const r = await api.applyNaming(accountIds?.length ? accountIds : undefined)
    await loadAccounts()
    notice.value = `批量改名完成：更新 ${r.updated} 个，跳过 ${r.skipped} 个${r.failed ? `，失败 ${r.failed} 个` : ''}。`
    if (r.errors?.length) error.value = r.errors.join('；')
  }, 'apply-naming')
}
async function runPlan(id:string) {
  await action(async () => {
    const key='plan:'+id
    const request=requestIds.get(key) ?? createRequestId()
    requestIds.set(key,request)
    const state=await api.runPlan(id,revision.value,request)
    requestIds.delete(key)
    await refreshJobs()
    if(state.error) throw new Error(state.error)
    notice.value=`已提交 ${state.submitted} 个账户，跳过 ${state.busy} 个正在检测的账户。定时时间保持不变。`
    if(state.submitted){dispatchAfter=0; void dispatchQueue()}
  }, 'run:'+id)
}
async function downgrade() {
  await action(async () => {
    await api.downgrade(revision.value)
    await loadConfig()
    void loadAccounts()
    notice.value='已清理在线指纹库和定时计划，可切换到 2.2.1。'
  }, 'downgrade')
}
async function bank(operation:'check'|'apply'|'rollback'|'builtin') { await action(async () => { banks.value=await api.bank(operation); notice.value=operation==='check' ? (banks.value.update.error ? '' : banks.value.update.available ? '发现可用更新。' : '当前指纹库已是最新内容。') : '指纹库版本已切换，新任务将使用此版本。' }, 'bank:'+operation) }
async function openReport(id:string) { await action(async () => { const next=await api.report(id); report.value=next; roundIndex.value=0; reportOpen.value=true }, 'report:'+id) }
async function cancel(id?:string, source?:'manual'|'schedule'|'error_code'|'passive') { await action(async () => { await api.cancel(id,source); await refreshJobs() }, 'cancel:'+(id ?? source)) }
async function remove(id:string) { await action(async () => { await api.delete(id); historySelected.value=historySelected.value.filter(x=>x!==id); await refreshJobs() }, 'delete:'+id) }
function openDelete(ids:string[]) { deleteIds.value=ids; deleteOpen.value=true }
async function removeSelected() { await action(async () => { const ids=deleteIds.value; const r=await api.deleteMany(ids); deleteOpen.value=false; historySelected.value=historySelected.value.filter(id=>!ids.includes(id)); await refreshJobs(); notice.value=`已删除 ${r.deleted} 条检测记录${r.skipped ? `，${r.skipped} 条正在执行或处理操作已跳过` : ''}。` }, 'delete-selected') }
async function retryDisable(id:string) { await action(async () => { await api.retryDisable(id); await refreshJobs(); await loadAccounts('verify'); if(report.value?.id===id) report.value=await api.report(id) }, 'retry-disable') }
const groupName = (id: string) => allGroups.value.find(g => g.id === id)?.name || id
const groupNames = (ids: string[]) => ids.map(groupName).join('、')
const originalName = (ids: string[]) => ids.length ? groupNames(ids) : '未分组'
const restoreLabel = (c: Config, original?: string[]) => c.restoreOriginal
  ? (original ? `原分组（${originalName(original)}）` : '各账户原分组')
  : groupNames(normalGroups(c))
const inGroups = (a: Account, ids: string[]) => a.groups.length === ids.length && a.groups.every(g => ids.includes(g.id))
const moveHint = (a: Account, ids: string[]) => `${inGroups(a, ids) ? '已在' : '移入'}「${groupNames(ids)}」`
const processingAccounts = computed(() => new Set(jobs.value.filter(j => !historyDeletable(j)).map(j => j.accountId)))
const movingAccounts = ref<Record<string, 'normal' | 'degraded'>>({})
const canMoveGroup = (a: Account, ids?: string[]) => a.supported && !busy.value && !movingAccounts.value[a.id] && !processingAccounts.value.has(a.id) && (!ids || !inGroups(a, ids))
const canMoveRow = (a: Account, ids?: string[]) => a.supported && !movingAccounts.value[a.id] && !processingAccounts.value.has(a.id) && (!ids || !inGroups(a, ids))
type MoveGroup = 'normal' | 'degraded' | 'original'
const moveOpen = ref(false)
useVisibleArea(computed(() => !!error.value || !!notice.value))
const pendingMove = ref<{ group: MoveGroup; target: string[]; rows: Account[]; skipped: number; missing: number; single: boolean }>()
const moveOptions = computed(() => {
  function fixed(group: 'normal' | 'degraded', label: string, target: string[], setting: string) {
    const rows = target.length ? selectedAccounts.value.filter(a => canMoveGroup(a, target)) : []
    return {
      group, label, target, rows,
      hint: !target.length ? `请先在参数配置中选择${setting}` : rows.length ? `移入「${groupNames(target)}」` : '所选账户已在目标分组或暂不可移组',
    }
  }
  const restore = manualOriginal.value
    ? { group: 'original' as const, label: '全部移回原分组', target: [], hint: '按账户分别恢复原分组',
        rows: selectedAccounts.value.filter(a => canMoveGroup(a, a.originalGroupIds)) }
    : fixed('normal', '全部移回正常', normalTargets.value, '正常分组')
  return [restore, fixed('degraded', '全部移入隔离', degradedTargets.value, '降智隔离分组')]
})
function openMove(group: MoveGroup, target: string[], candidates: Account[], single = false) {
  const rows = group === 'original' ? candidates.filter(a => a.originalGroupIds !== undefined) : candidates
  if (!rows.length) {
    notice.value = ''
    error.value = `${single ? candidates[0].email || candidates[0].name : '所选账户'} 无历史原分组信息，请核对账户分组。`
    return
  }
  pendingMove.value = { group, target, rows, missing: candidates.length - rows.length, single, skipped: single ? 0 : selectedAccounts.value.length - rows.length }
  moveOpen.value = true
}
async function moveSelected() {
  const move = pendingMove.value
  if (!move) return
  await action(async () => {
    const targets = new Map<string, string[]>()
    const batches = new Map<string, { target: string[]; ids: string[] }>()
    for (const row of move.rows) {
      const target = move.group === 'original' ? row.originalGroupIds! : move.target
      targets.set(row.id, target)
      const key = JSON.stringify([...target].sort())
      if (!batches.has(key)) batches.set(key, { target, ids: [] })
      batches.get(key)!.ids.push(row.id)
    }
    const updated = new Set<string>()
    let submitted = 0
    let failure = ''
    try {
      // CPR accepts at most 1000 distinct accounts in one transaction.
      for (const { target, ids } of batches.values()) {
        for (let start = 0; start < ids.length; start += 1000) {
          const batch = ids.slice(start, start + 1000)
          const result = await api.moveAccounts(batch, move.group, target)
          for (const id of result.movedIds) updated.add(id)
          submitted += batch.length
        }
      }
    } catch (e) {
      failure = (e as Error).message
    }
    moveOpen.value = false
    let rows: Account[]
    try {
      rows = await loadAccounts('verify')
    } catch (e) {
      throw new Error(`${failure} 无法核对移组结果，请刷新账户后确认。${(e as Error).message}`)
    }
    const verified = new Set(rows.filter(a => updated.has(a.id) && inGroups(a, targets.get(a.id)!)).map(a => a.id))
    void loadHealth()
    selected.value = selected.value.filter(id => !verified.has(id))
    const skipped = move.skipped + submitted - updated.size
    const actionText = move.group === 'original'
      ? (move.single ? '移回原分组' : '移回各自的原分组')
      : `移入「${groupNames(move.target)}」`
    const summary = `已将 ${verified.size} 个账户${actionText}${skipped ? `，跳过 ${skipped} 个` : ''}。`
    if (failure || updated.size !== verified.size) {
      error.value = `${summary}${move.rows.length - submitted + updated.size - verified.size} 个账户未确认移组，请核对后重试。${failure}`
    } else if (move.missing) {
      error.value = summary + `${move.missing} 个账户无历史原分组信息。`
    } else {
      notice.value = summary
    }
  }, 'move-selected')
}
const refreshingTokens = ref<Record<string, boolean>>({})
function effectiveConcurrencyTotal(a: Account): number | null {
  const total = a.capacityTotal ?? a.concurrencyLimit ?? null
  return total != null && total > 0 ? total : null
}
function concurrencyCells(a: Account): { segs: number; lit: number; tone: 'idle' | 'ok' | 'warn' | 'full'; label: string } {
  const used = Math.max(0, a.capacityUsed ?? 0)
  const total = effectiveConcurrencyTotal(a)
  if (total == null || total <= 0) {
    return { segs: 0, lit: 0, tone: used > 0 ? 'ok' : 'idle', label: `${used}/∞` }
  }
  const segs = Math.min(8, total)
  const lit = used <= 0 ? 0 : Math.min(segs, Math.max(1, Math.round((used / total) * segs)))
  const ratio = used / total
  const tone: 'idle' | 'ok' | 'warn' | 'full' = used <= 0 ? 'idle' : ratio >= 1 ? 'full' : ratio >= 0.75 ? 'warn' : 'ok'
  return { segs, lit, tone, label: `${used}/${total}` }
}
function concurrencyTone(a: Account): string {
  const used = a.capacityUsed ?? 0
  const total = effectiveConcurrencyTotal(a)
  if (total != null && used >= total) return 'tone-danger'
  if (used > 0) return 'tone-active'
  return ''
}
function rpmTone(a: Account): string {
  const rpm = a.currentRpm ?? 0
  const limit = a.rpmLimit && a.rpmLimit > 0 ? a.rpmLimit : null
  if (limit != null && rpm >= limit) return 'tone-danger'
  if (rpm > 0) return 'tone-active'
  return ''
}
function tpsTone(a: Account): string {
  if (a.avgTps == null) return 'tone-muted'
  if (a.avgTps >= 50) return 'tone-ok'
  if (a.avgTps < 20) return 'tone-warn'
  return ''
}
function errorRateTone(a: Account): string {
  if (a.errorRate == null) return 'tone-muted'
  if (a.errorRate >= 10) return 'tone-danger'
  if (a.errorRate > 0) return 'tone-warn'
  return 'tone-ok'
}
function formatTps(v: number | null | undefined): string {
  if (v == null || !Number.isFinite(v)) return '—'
  return v >= 100 ? `${Math.round(v)}` : v.toFixed(1)
}
function formatErrorRate(v: number | null | undefined): string {
  if (v == null || !Number.isFinite(v)) return '—'
  if (v === 0) return '0%'
  return v >= 10 ? `${v.toFixed(0)}%` : `${v.toFixed(1)}%`
}
function loadTooltip(a: Account): string {
  const used = a.capacityUsed ?? 0
  const total = effectiveConcurrencyTotal(a)
  const sessions = a.activeSessions ?? 0
  const rpm = a.currentRpm ?? 0
  const rpmLim = a.rpmLimit && a.rpmLimit > 0 ? a.rpmLimit : null
  const winLabel = a.statsWindow === 'today' ? '今日累计' : '近 1 小时'
  const lines = [
    `并发：${used} / ${total ?? '∞'}（CPR 实时占用槽位 / 上限）`,
    `会话：${sessions}（近 15 分钟活跃会话，哨兵实时观测）`,
    `RPM：${rpm} / ${rpmLim ?? '∞'}（近 60 秒请求数 / 上限）`,
    `平均 TPS：${a.avgTps != null ? `${a.avgTps.toFixed(1)} tok/s（${winLabel}按输出 Token 加权）` : '暂无样本'}`,
    `错误率：${a.errorRate != null ? `${a.errorRate.toFixed(1)}%（${winLabel}失败 ${a.statsFailed ?? 0} / 共 ${a.statsRequests ?? 0} 次）` : '暂无样本'}`,
    `权重：${a.weight ?? 1}（1–100，数值越大优先级越高，默认 1）`,
    '点击负载行可修改并发 / RPM 上限，点击权重行可修改调度权重',
  ]
  if (a.accessTokenExpiresAt) lines.push(`令牌到期：${date(a.accessTokenExpiresAt)}`)
  return lines.join('\n')
}
function tokenRefreshTitle(a: Account): string {
  return a.accessTokenExpiresAt
    ? `刷新 OAuth 令牌（当前到期：${date(a.accessTokenExpiresAt)}）`
    : '立即刷新该账户 OAuth 访问令牌'
}
async function refreshAccountToken(a: Account) {
  if (refreshingTokens.value[a.id]) return
  error.value = ''
  refreshingTokens.value = { ...refreshingTokens.value, [a.id]: true }
  try {
    const res = await api.refreshAccountToken(a.id)
    const target = accounts.value.find(item => item.id === a.id)
    if (target) {
      if (res.status) target.status = res.status
      if (typeof res.enabled === 'boolean') target.enabled = res.enabled
      if (res.accessTokenExpiresAt !== undefined) target.accessTokenExpiresAt = res.accessTokenExpiresAt
    }
    if (res.subscription) {
      const existing = healthAccounts.value[a.id]
      if (existing) {
        existing.subscription = res.subscription
      } else {
        void loadHealth()
      }
    }
    const label = a.email || a.name
    const expText = res.accessTokenExpiresAtDisplay || (res.accessTokenExpiresAt ? date(res.accessTokenExpiresAt) : '')
    const subDate = res.subscription?.expiresAt ? ` · 已同步订阅到期` : ''
    notice.value = expText ? `已刷新 ${label} 的令牌（到期：${expText}${subDate}）。` : `已刷新 ${label} 的令牌${subDate}。`
  } catch (e) {
    error.value = (e as Error).message
  } finally {
    const next = { ...refreshingTokens.value }
    delete next[a.id]
    refreshingTokens.value = next
  }
}
const limitsOpen = ref(false)
const limitsSingleAccount = ref<Account | null>(null)
const limitsScope = ref<'selected' | 'filtered'>('filtered')
const limitsConcurrencyMode = ref<'keep' | 'set' | 'by_tier' | 'clear'>('set')
const limitsConcurrencyValue = ref('5')
const limitsTierConcurrency = ref<Record<string, string>>({})
const limitsRpmMode = ref<'keep' | 'set' | 'clear'>('keep')
const limitsRpmValue = ref('')
const limitsQuotaMode = ref<'keep' | 'set' | 'by_tier' | 'clear'>('keep')
const limitsQuota5hValue = ref('')
const limitsQuota7dValue = ref('')
const limitsTierQuota = ref<Record<string, { q5: string; q7: string }>>({})
const limitsRegionMode = ref<'keep' | 'set' | 'clear'>('keep')
const limitsRegionValue = ref('')
const limitsProxyMode = ref<'keep' | 'set' | 'direct'>('keep')
const limitsProxyId = ref('')
const limitsError = ref('')
const limitsTargetRows = computed(() => {
  if (limitsSingleAccount.value) return [limitsSingleAccount.value]
  if (limitsScope.value === 'selected' && selectedAccounts.value.length) return selectedAccounts.value
  return filtered.value
})
const trimInput = (v: unknown) => String(v ?? '').trim()
const TIER_LIMIT_ORDER = ['pro500', 'pro200', 'pro', 'pro100', 'team5x', 'plus', 'team', 'go', 'free', 'unknown'] as const
const limitsTierBreakdown = computed(() => {
  const map = new Map<string, Account[]>()
  for (const a of limitsTargetRows.value) {
    const k = normalizeTierKey(a.planType) || 'unknown'
    const arr = map.get(k) || []
    arr.push(a)
    map.set(k, arr)
  }
  return TIER_LIMIT_ORDER
    .filter(k => map.has(k))
    .map(k => {
      const list = map.get(k)!
      const has5h = list.some(a => a.quotaSettingsSupported !== false && Boolean(a.quota5hKey || a.quota5hUsed != null || a.quota5hLimitPercent != null))
      return { tier: k, label: k === 'unknown' ? '其他' : planDisplayName(k), accounts: list, has5h }
    })
})
function seedTierConcurrency(rows: Account[]) {
  const next: Record<string, string> = {}
  for (const a of rows) {
    const k = normalizeTierKey(a.planType) || 'unknown'
    if (next[k] === undefined) {
      const cur = a.concurrencyLimit ?? a.capacityTotal
      next[k] = cur != null && cur > 0 ? String(cur) : ''
    }
  }
  limitsTierConcurrency.value = next
}
function seedTierQuota(rows: Account[]) {
  const next: Record<string, { q5: string; q7: string }> = {}
  for (const a of rows) {
    const k = normalizeTierKey(a.planType) || 'unknown'
    if (!next[k]) {
      next[k] = {
        q5: a.quota5hLimitPercent != null ? String(a.quota5hLimitPercent) : '',
        q7: a.quota7dLimitPercent != null ? String(a.quota7dLimitPercent) : '',
      }
    }
  }
  limitsTierQuota.value = next
}
function ensureTierQuota(tier: string): { q5: string; q7: string } {
  return (limitsTierQuota.value[tier] ??= { q5: '', q7: '' })
}
function openLimitsDialog(single?: Account) {
  limitsError.value = ''
  if (single) {
    limitsSingleAccount.value = single
    limitsConcurrencyMode.value = 'set'
    limitsConcurrencyValue.value = String(single.concurrencyLimit ?? single.capacityTotal ?? 5)
    limitsRpmMode.value = 'keep'
    limitsRpmValue.value = single.rpmLimit != null ? String(single.rpmLimit) : ''
    limitsQuotaMode.value = 'keep'
    limitsQuota5hValue.value = single.quota5hLimitPercent != null ? String(single.quota5hLimitPercent) : ''
    limitsQuota7dValue.value = single.quota7dLimitPercent != null ? String(single.quota7dLimitPercent) : ''
    limitsRegionMode.value = 'keep'
    limitsRegionValue.value = healthOf(single)?.regionOverride || ''
    limitsProxyMode.value = 'keep'
    limitsProxyId.value = single.outboundProxyId || allProxies.value[0]?.id || ''
  } else {
    limitsSingleAccount.value = null
    limitsScope.value = selectedAccounts.value.length ? 'selected' : 'filtered'
    const rows = limitsTargetRows.value
    seedTierConcurrency(rows)
    seedTierQuota(rows)
    limitsConcurrencyMode.value = limitsTierBreakdown.value.length > 1 ? 'by_tier' : 'set'
    const sample = (selectedAccounts.value[0] ?? filtered.value[0])
    limitsConcurrencyValue.value = String(sample?.concurrencyLimit ?? sample?.capacityTotal ?? 5)
    limitsRpmMode.value = 'keep'
    limitsRpmValue.value = ''
    limitsQuotaMode.value = 'keep'
    limitsQuota5hValue.value = ''
    limitsQuota7dValue.value = ''
    limitsRegionMode.value = 'keep'
    limitsRegionValue.value = ''
    limitsProxyMode.value = 'keep'
    limitsProxyId.value = allProxies.value[0]?.id || ''
  }
  limitsOpen.value = true
}
async function submitLimits() {
  limitsError.value = ''
  const rows = limitsTargetRows.value
  if (!rows.length) {
    limitsError.value = '没有可修改的目标账户。'
    return
  }
  if (
    limitsConcurrencyMode.value === 'keep'
    && limitsRpmMode.value === 'keep'
    && limitsQuotaMode.value === 'keep'
    && limitsRegionMode.value === 'keep'
    && limitsProxyMode.value === 'keep'
  ) {
    limitsError.value = '请至少修改并发上限、RPM 上限、使用额度上限、充值地区或出口代理中的一项。'
    return
  }
  const tierValues = new Map<string, number>()
  const parts: string[] = []
  let fixedConcurrency: number | null | undefined
  if (limitsConcurrencyMode.value === 'set') {
    const n = Number(trimInput(limitsConcurrencyValue.value))
    if (!Number.isInteger(n) || n < 1 || n > 100000) {
      limitsError.value = '并发上限须为大于 0 的整数（例如 3、5、10）。'
      return
    }
    fixedConcurrency = n
    parts.push(`并发上限设为 ${n}`)
  } else if (limitsConcurrencyMode.value === 'by_tier') {
    const tierSummary: string[] = []
    for (const tb of limitsTierBreakdown.value) {
      const raw = trimInput(limitsTierConcurrency.value[tb.tier])
      if (!raw) continue
      const n = Number(raw)
      if (!Number.isInteger(n) || n < 1 || n > 100000) {
        limitsError.value = `「${tb.label}」的并发上限须为大于 0 的整数。`
        return
      }
      tierValues.set(tb.tier, n)
      tierSummary.push(`${tb.label}=${n}`)
    }
    if (!tierValues.size && limitsRpmMode.value === 'keep' && limitsQuotaMode.value === 'keep' && limitsRegionMode.value === 'keep' && limitsProxyMode.value === 'keep') {
      limitsError.value = '请至少填写一个付费等级的并发上限（留空的等级保持不变）。'
      return
    }
    if (tierSummary.length) parts.push(`按等级设并发（${tierSummary.join('，')}）`)
  } else if (limitsConcurrencyMode.value === 'clear') {
    fixedConcurrency = null
    parts.push('并发上限恢复全局默认')
  }
  let rpmPatch: number | null | undefined
  if (limitsRpmMode.value === 'set') {
    const n = Number(trimInput(limitsRpmValue.value))
    if (!Number.isInteger(n) || n < 0 || n > 1000000) {
      limitsError.value = 'RPM 上限须为大于等于 0 的整数（0 表示不限）。'
      return
    }
    rpmPatch = n
    parts.push(n === 0 ? 'RPM 上限设为不限' : `RPM 上限设为 ${n}`)
  } else if (limitsRpmMode.value === 'clear') {
    rpmPatch = null
    parts.push('RPM 上限恢复全局默认')
  }
  let quota5hPatch: number | null | undefined
  let quota7dPatch: number | null | undefined
  const tierQuotaValues = new Map<string, { q5?: number; q7?: number }>()
  if (limitsQuotaMode.value === 'set') {
    const raw5 = trimInput(limitsQuota5hValue.value)
    const raw7 = trimInput(limitsQuota7dValue.value)
    if (!raw5 && !raw7) {
      limitsError.value = '请至少填写 5h 或 7d 额度上限（1–100 的整数）。'
      return
    }
    const qParts: string[] = []
    if (raw5) {
      const n = Number(raw5)
      if (!Number.isInteger(n) || n < 1 || n > 100) {
        limitsError.value = '5h 额度上限须为 1–100 的整数。'
        return
      }
      quota5hPatch = n
      qParts.push(`5h=${n}%`)
    }
    if (raw7) {
      const n = Number(raw7)
      if (!Number.isInteger(n) || n < 1 || n > 100) {
        limitsError.value = '7d 额度上限须为 1–100 的整数。'
        return
      }
      quota7dPatch = n
      qParts.push(`7d=${n}%`)
    }
    parts.push(`使用额度上限设为 ${qParts.join(' / ')}`)
  } else if (limitsQuotaMode.value === 'by_tier') {
    const tierQSummary: string[] = []
    for (const tb of limitsTierBreakdown.value) {
      const entry = limitsTierQuota.value[tb.tier]
      const raw5 = tb.has5h ? trimInput(entry?.q5) : ''
      const raw7 = trimInput(entry?.q7)
      if (!raw5 && !raw7) continue
      const item: { q5?: number; q7?: number } = {}
      const segs: string[] = []
      if (raw5) {
        const n = Number(raw5)
        if (!Number.isInteger(n) || n < 1 || n > 100) {
          limitsError.value = `「${tb.label}」的 5h 额度上限须为 1–100 的整数。`
          return
        }
        item.q5 = n
        segs.push(`5h=${n}%`)
      }
      if (raw7) {
        const n = Number(raw7)
        if (!Number.isInteger(n) || n < 1 || n > 100) {
          limitsError.value = `「${tb.label}」的 7d 额度上限须为 1–100 的整数。`
          return
        }
        item.q7 = n
        segs.push(`7d=${n}%`)
      }
      tierQuotaValues.set(tb.tier, item)
      tierQSummary.push(`${tb.label}(${segs.join('/')})`)
    }
    if (
      !tierQuotaValues.size
      && fixedConcurrency === undefined
      && !tierValues.size
      && rpmPatch === undefined
      && limitsRegionMode.value === 'keep'
      && limitsProxyMode.value === 'keep'
    ) {
      limitsError.value = '请至少为一个付费等级填写 5h 或 7d 额度上限（留空的等级保持不变）。'
      return
    }
    if (tierQSummary.length) parts.push(`按等级设限额（${tierQSummary.join('，')}）`)
  } else if (limitsQuotaMode.value === 'clear') {
    quota5hPatch = null
    quota7dPatch = null
    parts.push('使用额度上限清除（不限制）')
  }
  const hasQuotaPatch = quota5hPatch !== undefined || quota7dPatch !== undefined || tierQuotaValues.size > 0
  let nextRegion: string | null | undefined
  if (limitsRegionMode.value === 'set') {
    const r = limitsRegionValue.value.trim()
    if (!r || [...r].length > 20) {
      limitsError.value = '充值地区名称须为 1–20 个字符。'
      return
    }
    nextRegion = r
    parts.push(`充值地区设为「${r}」`)
  } else if (limitsRegionMode.value === 'clear') {
    nextRegion = null
    parts.push('已清空手动充值地区')
  }
  let proxyPatch: string | undefined
  if (limitsProxyMode.value === 'set') {
    if (!limitsProxyId.value) {
      limitsError.value = '请选择要绑定的出口代理。'
      return
    }
    proxyPatch = limitsProxyId.value
    const p = allProxies.value.find(item => item.id === limitsProxyId.value)
    parts.push(`出口代理设为 ${p?.name || limitsProxyId.value}`)
  } else if (limitsProxyMode.value === 'direct') {
    proxyPatch = ''
    parts.push('出口代理改为直连')
  }
  await action(async () => {
    const applyLocalCprPatch = (
      ids: string[],
      concVal: number | null | undefined,
      q5Val: number | null | undefined,
      q7Val: number | null | undefined,
      quotaIds?: string[],
    ) => {
      const updatedSet = new Set(ids)
      const quotaSet = quotaIds ? new Set(quotaIds) : updatedSet
      const nextProxy = proxyPatch ? allProxies.value.find(p => p.id === proxyPatch) : undefined
      for (const acct of accounts.value) {
        if (!updatedSet.has(acct.id)) continue
        if (concVal !== undefined) {
          acct.concurrencyLimit = concVal
          if (concVal !== null) acct.capacityTotal = concVal
        }
        if (rpmPatch !== undefined) acct.rpmLimit = rpmPatch
        if ((q5Val !== undefined || q7Val !== undefined) && quotaSet.has(acct.id)) {
          if (q5Val !== undefined && (q5Val === null || acct.quota5hKey || acct.quota5hUsed != null)) {
            acct.quota5hLimitPercent = q5Val
          }
          if (q7Val !== undefined && (q7Val === null || acct.quota7dKey || acct.quota7dUsed != null)) {
            acct.quota7dLimitPercent = q7Val
          }
        }
        if (proxyPatch !== undefined) {
          if (!proxyPatch) {
            acct.outboundProxyId = null
            acct.outboundProxyName = null
            acct.outboundProxyEndpoint = null
            acct.proxyCountry = null
            acct.proxyRegion = null
            acct.proxyCity = null
            acct.proxyExitIp = null
          } else {
            acct.outboundProxyId = proxyPatch
            if (nextProxy) {
              acct.outboundProxyName = nextProxy.name
              acct.outboundProxyEndpoint = nextProxy.endpoint
              acct.proxyCountry = nextProxy.country ?? null
              acct.proxyRegion = nextProxy.region ?? null
              acct.proxyCity = nextProxy.city ?? null
              acct.proxyExitIp = nextProxy.exitIp ?? null
            }
          }
        }
      }
    }

    let updatedCount = 0
    let skippedQuotaCount = 0
    const failedNotes: string[] = []
    const isByTier = limitsConcurrencyMode.value === 'by_tier' || limitsQuotaMode.value === 'by_tier'
    if (isByTier) {
      type BatchSpec = {
        label: string
        conc: number | null | undefined
        q5: number | null | undefined
        q7: number | null | undefined
        ids: string[]
      }
      const grouped = new Map<string, BatchSpec>()
      for (const a of rows) {
        const tier = normalizeTierKey(a.planType) || 'unknown'
        const conc = limitsConcurrencyMode.value === 'by_tier' ? tierValues.get(tier) : fixedConcurrency
        const tq = limitsQuotaMode.value === 'by_tier' ? tierQuotaValues.get(tier) : undefined
        const q5 = limitsQuotaMode.value === 'by_tier' ? tq?.q5 : quota5hPatch
        const q7 = limitsQuotaMode.value === 'by_tier' ? tq?.q7 : quota7dPatch
        if (conc === undefined && rpmPatch === undefined && proxyPatch === undefined && q5 === undefined && q7 === undefined) continue
        const key = `c:${conc === undefined ? '_' : String(conc)}|5:${q5 === undefined ? '_' : String(q5)}|7:${q7 === undefined ? '_' : String(q7)}`
        const segs: string[] = []
        if (conc !== undefined) segs.push(`并发=${conc ?? '默认'}`)
        if (q5 !== undefined) segs.push(`5h=${q5 == null ? '不限' : q5 + '%'}`)
        if (q7 !== undefined) segs.push(`7d=${q7 == null ? '不限' : q7 + '%'}`)
        const g = grouped.get(key) || { label: segs.join('/') || '其他限制', conc, q5, q7, ids: [] }
        g.ids.push(a.id)
        grouped.set(key, g)
      }
      const batches = Array.from(grouped.values())
      const settled = await Promise.allSettled(batches.map(async b => {
        const res = await api.updateAccountsLimits({
          accountIds: b.ids,
          ...(b.conc !== undefined ? { concurrencyLimit: b.conc } : {}),
          ...(rpmPatch !== undefined ? { rpmLimit: rpmPatch } : {}),
          ...(proxyPatch !== undefined ? { outboundProxyId: proxyPatch } : {}),
          ...(b.q5 !== undefined ? { quota5hLimitPercent: b.q5 } : {}),
          ...(b.q7 !== undefined ? { quota7dLimitPercent: b.q7 } : {}),
        })
        return { batch: b, res }
      }))
      for (let i = 0; i < settled.length; i++) {
        const r = settled[i]!
        if (r.status === 'fulfilled') {
          updatedCount += r.value.res.updatedIds.length
          skippedQuotaCount += r.value.res.skippedQuotaIds?.length ?? 0
          applyLocalCprPatch(r.value.res.updatedIds, r.value.batch.conc, r.value.batch.q5, r.value.batch.q7, r.value.res.quotaUpdatedIds)
        } else {
          failedNotes.push(`${batches[i]!.label}（${(r.reason as Error)?.message || '失败'}）`)
        }
      }
      if (failedNotes.length && updatedCount === 0) {
        throw new Error(`修改失败：${failedNotes.join('；')}`)
      }
    } else if (fixedConcurrency !== undefined || rpmPatch !== undefined || proxyPatch !== undefined || hasQuotaPatch) {
      const res = await api.updateAccountsLimits({
        accountIds: rows.map(a => a.id),
        ...(fixedConcurrency !== undefined ? { concurrencyLimit: fixedConcurrency } : {}),
        ...(rpmPatch !== undefined ? { rpmLimit: rpmPatch } : {}),
        ...(proxyPatch !== undefined ? { outboundProxyId: proxyPatch } : {}),
        ...(quota5hPatch !== undefined ? { quota5hLimitPercent: quota5hPatch } : {}),
        ...(quota7dPatch !== undefined ? { quota7dLimitPercent: quota7dPatch } : {}),
      })
      updatedCount = res.updatedIds.length
      skippedQuotaCount = res.skippedQuotaIds?.length ?? 0
      applyLocalCprPatch(res.updatedIds, fixedConcurrency, quota5hPatch, quota7dPatch, res.quotaUpdatedIds)
    } else {
      updatedCount = rows.length
    }
    if (nextRegion !== undefined) {
      const regRes = await api.setRegions(rows.map(a => a.id), nextRegion)
      healthRevision.value = regRes.revision
      for (const id of regRes.updatedIds) {
        const existing = healthAccounts.value[id]
        if (existing) {
          existing.regionOverride = nextRegion
        } else {
          healthAccounts.value[id] = { currentState: 'unknown', blips: 0, bars: [], recentSegments: [], regionOverride: nextRegion }
        }
      }
    }
    if (failedNotes.length) {
      limitsError.value = `部分分组修改失败：${failedNotes.join('；')}`
      notice.value = `已部分更新 ${updatedCount} 个账户的${parts.join('、')}。`
      return
    }
    limitsOpen.value = false
    if (fixedConcurrency === null || rpmPatch === null || hasQuotaPatch) {
      void loadAccounts('verify')
    }
    const label = limitsSingleAccount.value
      ? (limitsSingleAccount.value.email || limitsSingleAccount.value.name)
      : `${updatedCount} 个账户`
    const skipNote = skippedQuotaCount > 0 ? `（另有 ${skippedQuotaCount} 个账户不支持或无对应额度窗口，已跳过限额）` : ''
    notice.value = `已将 ${label} 的${parts.join('、')}${skipNote}。`
  }, 'update-limits')
  if (limitsOpen.value && error.value && !limitsError.value) {
    limitsError.value = error.value
    error.value = ''
  }
}

async function saveDefaultUsageMode(mode: TodayUsageMode) {
  if (!config.value) return
  const next: Config = JSON.parse(JSON.stringify(config.value))
  next.quotaEstimate = {
    enabled: true,
    expiryWarnDays: 7,
    estimateFromUsage: true,
    planQuota: { plus: 70, team: 70, team5x: 350, pro: 1100, pro100: 550, pro200: 1100, pro500: 2800, go: 30 },
    ...(next.quotaEstimate ?? {}),
    todayUsageMode: mode,
  }
  await action(async () => {
    const r = await api.save(next, revision.value)
    config.value = r.config
    revision.value = r.revision
    const label = mode === 'real' ? '真实用量' : mode === 'test' ? '测试用量' : '全部用量'
    notice.value = `已将顶部今日使用默认口径设为「${label}」。`
  }, 'save-usage-mode')
}
const daysOpen = ref(false)
const daysUpgradeInput = ref('7')
const daysExpiryInput = ref('7')
const daysError = ref('')
function openDaysDialog() {
  daysError.value = ''
  daysUpgradeInput.value = String(upgradeDays.value)
  daysExpiryInput.value = String(expiryWarnDays.value)
  daysOpen.value = true
}
async function saveDaysConfig() {
  daysError.value = ''
  const up = Number(trimInput(daysUpgradeInput.value))
  const exp = Number(trimInput(daysExpiryInput.value))
  if (!Number.isInteger(up) || up < 1 || up > 365) {
    daysError.value = '可升级连续正常天数须为 1–365 的整数。'
    return
  }
  if (!Number.isInteger(exp) || exp < 1 || exp > 90) {
    daysError.value = '快到期提醒天数须为 1–90 的整数。'
    return
  }
  if (!config.value) return
  const next: Config = JSON.parse(JSON.stringify(config.value))
  next.quotaEstimate = {
    enabled: true,
    estimateFromUsage: true,
    planQuota: { plus: 70, team: 70, team5x: 350, pro: 1100, pro100: 550, pro200: 1100, pro500: 2800, go: 30 },
    ...(next.quotaEstimate ?? {}),
    expiryWarnDays: exp,
  }
  if (next.wecom) {
    next.wecom.upgradeStreakDays = up
    next.wecom.expiringDays = exp
  } else {
    next.wecom = {
      enabled: false, webhookUrl: '', notifyOnDegraded: true, notifyOnRecovering: false, notifyOnRestored: true,
      digestEnabled: false, digestKind: 'daily', digestTime: '08:30', digestIntervalMinutes: 360,
      digestTimezone: 'Asia/Shanghai', reportMode: 'standard', customTemplate: '',
      expiringDays: exp, upgradeStreakDays: up,
    }
  }
  await action(async () => {
    const r = await api.save(next, revision.value)
    config.value = r.config
    revision.value = r.revision
    settingsKey.value++
    daysOpen.value = false
    notice.value = `已更新天数阈值：可升级 ≥ ${up} 天、快到期 ≤ ${exp} 天。`
  }, 'save-days')
  if (daysOpen.value && error.value && !daysError.value) {
    daysError.value = error.value
    error.value = ''
  }
}

const acctSettingsOpen = ref(false)
const acctSettingsTarget = ref<Account | null>(null)
const acctGroupOptions = computed(() => {
  const map = new Map<string, Group>()
  for (const g of allGroups.value) map.set(g.id, g)
  for (const g of acctSettingsTarget.value?.groups ?? []) {
    if (!map.has(g.id)) map.set(g.id, g)
  }
  return Array.from(map.values())
})
const acctQuotaSettingsSupported = computed(() => {
  const a = acctSettingsTarget.value
  if (!a) return false
  return a.quotaSettingsSupported !== false
})
const acctHas5hQuota = computed(() => {
  const a = acctSettingsTarget.value
  return Boolean(a && acctQuotaSettingsSupported.value && (a.quota5hKey || a.quota5hUsed != null || a.quota5hLimitPercent != null))
})
const acctHas7dQuota = computed(() => {
  const a = acctSettingsTarget.value
  return Boolean(a && acctQuotaSettingsSupported.value && (a.quota7dKey || a.quota7dUsed != null || a.quota7dLimitPercent != null))
})
const acctForm = ref({
  name: '',
  billingRegion: '',
  notes: '',
  enabled: true,
  outboundProxyId: '',
  concurrencyLimit: '',
  rpmLimit: '',
  quota5hLimit: '',
  quota7dLimit: '',
  weight: '1',
  fastMode: 'inherit' as 'inherit' | FastModeTier,
  groupIds: [] as string[],
})
const acctSettingsError = ref('')
const acctFastModeOptions = computed(() => {
  const target = acctSettingsTarget.value
  const fm = config.value?.fastMode
  const inherited = target && fm ? fastModeTierForPlan(fm, target.planType) : 'default'
  const inheritDesc = fm?.enabled ? `当前：${FAST_MODE_SHORT[inherited]}` : '总开关未开启'
  return [
    { value: 'inherit', label: `跟随套餐规则（${inheritDesc}）` },
    { value: 'default', label: '跟随客户端（不注入）' },
    { value: 'fast', label: '强制 Fast (priority)' },
    { value: 'ultrafast', label: '强制 Ultrafast' },
    { value: 'disabled', label: '强制关闭 Fast' },
  ]
})
function openAccountSettings(a: Account) {
  acctSettingsError.value = ''
  acctSettingsTarget.value = a
  const curFast = config.value?.fastMode?.accounts?.[a.id] ?? 'inherit'
  acctForm.value = {
    name: a.name || '',
    billingRegion: healthOf(a)?.regionOverride || '',
    notes: a.notes || '',
    enabled: a.enabled,
    outboundProxyId: a.outboundProxyId || '',
    concurrencyLimit: a.concurrencyLimit != null ? String(a.concurrencyLimit) : '',
    rpmLimit: a.rpmLimit != null ? String(a.rpmLimit) : '',
    quota5hLimit: a.quota5hLimitPercent != null ? String(a.quota5hLimitPercent) : '',
    quota7dLimit: a.quota7dLimitPercent != null ? String(a.quota7dLimitPercent) : '',
    weight: a.weight != null && a.weight >= 1 ? String(a.weight) : '1',
    fastMode: curFast,
    groupIds: a.groups.map(g => g.id),
  }
  acctSettingsOpen.value = true
}
function toggleAcctGroup(groupId: string) {
  const list = acctForm.value.groupIds
  acctForm.value.groupIds = list.includes(groupId)
    ? list.filter(id => id !== groupId)
    : [...list, groupId]
}
const acctDeleteOpen = ref(false)
const acctDeleteTargets = ref<Account[]>([])
const acctDeleteReason = ref('已到期删除')
const acctDeleteError = ref('')
const DELETE_REASON_PRESETS = ['已到期删除', '封号失效', '弃用清理', '手动从 CPR 删除'] as const

function openDeleteAccounts(rows: Account[]) {
  if (!rows.length) return
  acctDeleteError.value = ''
  acctDeleteTargets.value = rows
  const allExpired = rows.every(a => {
    const info = expiryInfo(a)
    return info != null && info.days <= 0
  })
  acctDeleteReason.value = allExpired ? '已到期删除' : '手动从 CPR 删除'
  acctDeleteOpen.value = true
}

async function confirmDeleteAccounts() {
  const targets = acctDeleteTargets.value
  if (!targets.length) return
  acctDeleteError.value = ''
  const ids = targets.map(a => a.id)
  busy.value = true
  pending.value = 'delete-accounts'
  error.value = ''
  try {
    const res = await api.deleteAccounts(ids, acctDeleteReason.value)
    const removed = new Set(res.deletedIds.length ? res.deletedIds : ids)
    accounts.value = accounts.value.filter(a => !removed.has(a.id))
    selected.value = selected.value.filter(id => !removed.has(id))
    if (acctSettingsTarget.value && removed.has(acctSettingsTarget.value.id)) {
      acctSettingsOpen.value = false
      acctSettingsTarget.value = null
    }
    acctDeleteOpen.value = false
    acctDeleteTargets.value = []
    notice.value = `已从 CPR 删除 ${res.deletedCount} 个账号（历史数据已自动归档至「生命周期 → 已删除归档」）。`
  } catch (e) {
    acctDeleteError.value = (e as Error).message
  } finally {
    busy.value = false
    pending.value = ''
  }
}

async function submitAccountSettings() {
  const target = acctSettingsTarget.value
  if (!target) return
  acctSettingsError.value = ''
  const name = trimInput(acctForm.value.name)
  if (new TextEncoder().encode(name).length > 128 || /[\x00-\x1f\x7f]/.test(name)) {
    acctSettingsError.value = '账户名称不能超过 128 字节或包含控制字符。'
    return
  }
  const regionText = trimInput(acctForm.value.billingRegion)
  if ([...regionText].length > 20) {
    acctSettingsError.value = '充值地区名称不能超过 20 个字符。'
    return
  }
  let conc: number | null = null
  const rawConc = trimInput(acctForm.value.concurrencyLimit)
  if (rawConc !== '') {
    const n = Number(rawConc)
    if (!Number.isInteger(n) || n < 1 || n > 100000) {
      acctSettingsError.value = '并发上限须为大于 0 的整数（留空表示跟随全局默认）。'
      return
    }
    conc = n
  }
  let rpm: number | null = null
  const rawRpm = trimInput(acctForm.value.rpmLimit)
  if (rawRpm !== '') {
    const n = Number(rawRpm)
    if (!Number.isInteger(n) || n < 0 || n > 1000000) {
      acctSettingsError.value = 'RPM 上限须为大于等于 0 的整数（0 不限，留空跟随全局默认）。'
      return
    }
    rpm = n
  }
  const rawWeight = trimInput(acctForm.value.weight)
  const weight = rawWeight === '' ? 1 : Number(rawWeight)
  if (!Number.isInteger(weight) || weight < 1 || weight > 100) {
    acctSettingsError.value = '调度权重须为 1–100 的整数。'
    return
  }
  let q5: number | null = null
  const rawQ5 = trimInput(acctForm.value.quota5hLimit)
  if (acctHas5hQuota.value && rawQ5 !== '') {
    const n = Number(rawQ5)
    if (!Number.isInteger(n) || n < 1 || n > 100) {
      acctSettingsError.value = '5h 额度上限须为 1–100 的整数（留空表示不限制）。'
      return
    }
    q5 = n
  }
  let q7: number | null = null
  const rawQ7 = trimInput(acctForm.value.quota7dLimit)
  if (acctHas7dQuota.value && rawQ7 !== '') {
    const n = Number(rawQ7)
    if (!Number.isInteger(n) || n < 1 || n > 100) {
      acctSettingsError.value = '7d 额度上限须为 1–100 的整数（留空表示不限制）。'
      return
    }
    q7 = n
  }
  const prevQ5 = target.quota5hLimitPercent ?? null
  const prevQ7 = target.quota7dLimitPercent ?? null
  const q5Changed = acctHas5hQuota.value && q5 !== prevQ5
  const q7Changed = acctHas7dQuota.value && q7 !== prevQ7
  const nextRegion = regionText || null
  const prevRegion = healthOf(target)?.regionOverride ?? null
  const prevFast: 'inherit' | FastModeTier = config.value?.fastMode?.accounts?.[target.id] ?? 'inherit'
  const nextFast = acctForm.value.fastMode
  const fastChanged = target.supported && nextFast !== prevFast
  const notesText = trimInput(acctForm.value.notes)
  await action(async () => {
    const tasks: Promise<unknown>[] = [
      api.updateAccountSettings({
        accountId: target.id,
        name,
        notes: notesText || null,
        enabled: acctForm.value.enabled,
        outboundProxyId: acctForm.value.outboundProxyId,
        concurrencyLimit: conc,
        rpmLimit: rpm,
        weight,
        groupIds: acctForm.value.groupIds,
        ...(q5Changed ? { quota5hLimitPercent: q5 } : {}),
        ...(q7Changed ? { quota7dLimitPercent: q7 } : {}),
      }),
    ]
    if (nextRegion !== prevRegion) {
      tasks.push(
        api.setRegions([target.id], nextRegion).then(res => {
          healthRevision.value = res.revision
          const existing = healthAccounts.value[target.id]
          if (existing) existing.regionOverride = nextRegion
          else healthAccounts.value[target.id] = { currentState: 'unknown', blips: 0, bars: [], recentSegments: [], regionOverride: nextRegion }
        }),
      )
    }
    if (fastChanged) {
      tasks.push(
        api.setAccountFastMode({ accountId: target.id, mode: nextFast === 'inherit' ? null : nextFast }).then(res => {
          if (config.value) config.value = { ...config.value, fastMode: res.fastMode }
          revision.value = res.revision
        }),
      )
    }
    await Promise.all(tasks)
    const row = accounts.value.find(item => item.id === target.id)
    if (row) {
      const groupNameOf = (id: string) => acctGroupOptions.value.find(g => g.id === id)?.name || groupName(id)
      row.name = name
      row.notes = notesText || null
      row.enabled = acctForm.value.enabled
      row.concurrencyLimit = conc
      if (conc !== null) row.capacityTotal = conc
      row.rpmLimit = rpm
      if (q5Changed) row.quota5hLimitPercent = q5
      if (q7Changed) row.quota7dLimitPercent = q7
      row.weight = weight
      row.groups = acctForm.value.groupIds.map(id => ({ id, name: groupNameOf(id) }))
      if (!acctForm.value.outboundProxyId) {
        row.outboundProxyId = null
        row.outboundProxyName = null
        row.outboundProxyEndpoint = null
        row.proxyCountry = null
        row.proxyRegion = null
        row.proxyCity = null
        row.proxyExitIp = null
      } else {
        row.outboundProxyId = acctForm.value.outboundProxyId
        const p = allProxies.value.find(item => item.id === acctForm.value.outboundProxyId)
        if (p) {
          row.outboundProxyName = p.name
          row.outboundProxyEndpoint = p.endpoint
          row.proxyCountry = p.country ?? null
          row.proxyRegion = p.region ?? null
          row.proxyCity = p.city ?? null
          row.proxyExitIp = p.exitIp ?? null
        }
      }
    }
    acctSettingsOpen.value = false
    if (conc === null || q5Changed || q7Changed) void loadAccounts('verify')
    notice.value = `已保存 ${target.email || name || target.id} 的账户设置。`
  }, 'save-acct-settings')
  if (acctSettingsOpen.value && error.value && !acctSettingsError.value) {
    acctSettingsError.value = error.value
    error.value = ''
  }
}
async function moveAccountGroup(a: Account, group: 'normal' | 'degraded', ids: string[]) {
  if (movingAccounts.value[a.id]) return
  error.value = ''
  movingAccounts.value = { ...movingAccounts.value, [a.id]: group }
  try {
    const { moved, name: nextName } = await api.moveAccountGroup(a.id, group)
    const nextGroups = ids.map(id => ({ id, name: groupName(id) }))
    const target = accounts.value.find(item => item.id === a.id)
    if (target) {
      target.groups = nextGroups
      if (nextName) target.name = nextName
    }
    const h = healthAccounts.value[a.id]
    if (h) {
      h.recovery = {
        phase: group === 'degraded' ? 'degraded' : 'normal',
        enteredAt: Date.now(),
        passRounds: 0,
        errorBlips: 0,
        lastRestoredAt: group === 'normal' ? Date.now() : h.recovery?.lastRestoredAt,
      }
    }
    void loadHealth()
    const label = a.email || nextName || a.name
    notice.value = moved ? `已将 ${label} 移入「${groupNames(ids)}」。` : `${label} 已在「${groupNames(ids)}」。`
  } catch (e) {
    error.value = (e as Error).message
  } finally {
    const next = { ...movingAccounts.value }
    delete next[a.id]
    movingAccounts.value = next
  }
}
async function retryGroup(id:string) { await action(async () => { await api.retryGroup(id); await refreshJobs(); await loadAccounts('verify'); if(report.value?.id===id) report.value=await api.report(id) }, 'retry-group') }
// The toolbar shows its separator only once content scrolls beneath it.
const sentinel = ref<HTMLElement>()
let toolbarObserver: IntersectionObserver | undefined
onMounted(() => {
  if (!sentinel.value || typeof IntersectionObserver === 'undefined') return
  toolbarObserver = new IntersectionObserver(([entry]) => { scrolled.value = !entry?.isIntersecting })
  toolbarObserver.observe(sentinel.value)
})
onMounted(() => {
  document.addEventListener('visibilitychange', visibilityChanged)
  clockTimer = setInterval(() => { clock.value = Date.now() }, 1000)
  void loadConfig()
  void loadAccounts()
})
onUnmounted(() => { disposed=true; toolbarObserver?.disconnect(); if(timer) clearTimeout(timer); if(clockTimer) clearInterval(clockTimer); document.removeEventListener('visibilitychange',visibilityChanged) })
</script>

<template>
  <main class="app">
    <div ref="sentinel" class="toolbar-sentinel" aria-hidden="true" />
    <header class="topbar" :class="{ scrolled }">
      <nav class="nav-tabs" aria-label="检测插件导航" :style="{ '--tab-index': tabIndex, '--tab-count': tabs.length }">
        <span class="nav-thumb" aria-hidden="true" />
        <button v-for="t in tabs" :key="t.key" type="button" class="nav-tab" :class="{ active: tab===t.key }" :aria-current="tab===t.key ? 'page' : undefined" @click="tab=t.key"><component :is="t.icon" :size="16" aria-hidden="true" /><span>{{ t.label }}</span></button>
      </nav>
      <span v-if="banks" class="bank-chip" :title="`指纹库提交 ${banks.active.commit}`">指纹库 <code class="mono">{{ banks.active.commit.slice(0,7) }}</code><span aria-hidden="true">·</span>{{ banks.active.models.length }} 个模型</span>
    </header>

    <ToastRegion :error="error" :notice="notice" @close-error="error=''" @close-notice="notice=''" />
    <p v-if="configLoading" class="loading-line" role="status"><LoaderCircle :size="14" class="spin" aria-hidden="true" />正在读取插件配置…</p>
    <div v-if="configError" class="notice review-actions tone-warning" role="alert">
      <span>读取插件配置失败。{{ configError }}</span>
      <ZButton size="small" @click="loadConfig">重试读取配置</ZButton>
    </div>
    <p v-if="firstLoad" class="loading-line" role="status"><LoaderCircle :size="14" class="spin" aria-hidden="true" />正在读取账户列表…</p>
    <div v-if="accountsError" class="notice review-actions tone-warning" role="alert">
      <span>读取账户列表失败。{{ accountsError }}</span>
      <ZButton size="small" @click="loadAccounts()">重试读取账户</ZButton>
    </div>
    <p v-if="progressError" class="notice tone-warning" role="status">任务进度刷新失败，将自动重试。{{ progressError }}</p>

    <div v-if="tab==='accounts'" key="accounts" class="view">
      <div v-if="config?.reviewTestGroup" class="notice review-actions tone-warning" role="status">
        <TriangleAlert :size="15" /><span>升级后检测前移组和未降智自动移回已关闭。请核对待测试分组和正常分组。</span>
        <ZButton size="small" @click="settingsSection='actions'; tab='settings'">核对待测试分组</ZButton>
      </div>
      <div v-if="config?.reviewScheduleActions" class="notice review-actions tone-warning" role="status">
        <TriangleAlert :size="15" /><span>定时计划已改用全局检测参数，确认降智后自动移组当前{{ config.autoMoveGroup ? '开启' : '关闭' }}。</span>
        <ZButton size="small" @click="settingsSection='actions'; tab='settings'">核对降智处理</ZButton>
      </div>
      <QuotaSummaryStrip
        v-if="config?.quotaEstimate?.enabled !== false"
        :accounts="accounts"
        :health-accounts="healthAccounts"
        :latest-jobs="latestCompleted"
        :config="config"
        :now="clock"
        :saving-default-usage-mode="pending === 'save-usage-mode'"
        @filter="applyStripFilter"
        @set-default-usage-mode="saveDefaultUsageMode"
      />
      <section class="overview" aria-label="账户概览" :aria-busy="firstLoad || undefined">
        <button type="button" class="ov-tile ov-filter tone-primary" :class="{ active: listMode==='all' }" :aria-pressed="listMode==='all'" :aria-label="`全部账户 ${accounts.length}`" aria-describedby="ov-all-foot" @click="resultFilter='';queueOnly=false">
          <span class="ov-head"><span class="ov-icon"><Users :size="15" /></span><span class="ov-label">全部账户</span></span>
          <span class="ov-value tabular"><span v-if="firstLoad" class="skeleton" aria-hidden="true" /><template v-else>{{ accounts.length }}</template></span>
          <span id="ov-all-foot" class="ov-foot">可检测 {{ detectable }}<template v-if="quotaPausedCount"> · 额度暂停 {{ quotaPausedCount }}</template> · 已停用 {{ disabledCount }}</span>
        </button>
        <button type="button" class="ov-tile ov-filter" :class="[{ active: listMode==='queue' }, activeJobs ? 'tone-primary' : '']" :aria-pressed="listMode==='queue'" :aria-label="`检测队列 ${activeJobs}`" aria-describedby="ov-queue-foot" @click="resultFilter='';queueOnly=true">
          <span class="ov-head"><span class="ov-icon"><Activity :size="15" /></span><span class="ov-label">检测队列</span><span v-if="config" class="pill sm tone-neutral">{{ config.maxConcurrency === 0 ? '不限并行' : `并行 ${config.maxConcurrency}` }}</span></span>
          <span class="ov-value tabular"><span v-if="firstLoad" class="skeleton" aria-hidden="true" /><template v-else>{{ activeJobs }}</template></span>
          <span id="ov-queue-foot" class="ov-foot">{{ activeJobs ? `进行中 ${runningJobs} · 排队 ${activeJobs - runningJobs}` : '当前空闲' }}</span>
        </button>
        <button type="button" class="ov-tile ov-filter" :class="[{ active: listMode==='degraded' }, degradedCount ? 'tone-danger' : '']" :aria-pressed="listMode==='degraded'" :aria-label="`确认降智 ${degradedCount}`" aria-describedby="ov-degraded-foot" @click="resultFilter='degraded';queueOnly=false">
          <span class="ov-head"><span class="ov-icon"><ShieldAlert :size="15" /></span><span class="ov-label">确认降智</span></span>
          <span class="ov-value tabular"><span v-if="firstLoad" class="skeleton" aria-hidden="true" /><template v-else>{{ degradedCount }}</template></span>
          <span id="ov-degraded-foot" class="ov-foot">未降智 {{ noMatchCount }} · 未检测 {{ untestedCount }}</span>
        </button>
        <div class="ov-tile ov-status schedule-tile" :class="autoEnabled ? 'tone-success' : ''">
          <span class="ov-head"><span class="ov-icon"><CalendarClock :size="15" /></span><span class="ov-label">定时检测</span><span v-if="autoEnabled" class="pill dot tone-success">已开启</span></span>
          <span class="ov-value ov-text" :class="{ off: !autoEnabled }" :title="autoTitle"><span v-if="firstLoad" class="skeleton wide" aria-hidden="true" /><template v-else>{{ autoPeriod }}</template></span>
          <span class="ov-foot next-run" :title="nextRun != null ? `下次自动检测：${date(nextRun)}` : '当前没有待执行的自动检测'"><span>下次检测 <b>{{ runWhen }}</b></span><span v-if="firstPlan" class="plan-next-name" :title="firstPlan.name">{{ firstPlan.name }}</span></span>
          <span v-if="scheduleError" class="ov-foot text-warning" :title="scheduleError">{{ scheduleError }}</span>
        </div>
        <div class="ov-tile ov-status trigger-tile" :class="`tone-${triggerTone}`">
          <span class="ov-head"><span class="ov-icon"><Zap :size="15" /></span><span class="ov-label">{{ errorTrigger?.passive ? '自动触发' : '日志触发' }}</span><span v-if="errorTrigger?.enabled" class="pill dot" :class="`tone-${triggerTone}`">{{ errorTrigger.error ? '异常' : '监听中' }}</span></span>
          <template v-if="errorTrigger?.enabled">
            <span class="ov-value ov-codes" title="命中任一条件时自动检测对应账户"><span v-if="errorTrigger.passive" class="code-chip">被动检测</span><span v-for="c in errorTrigger.codes" :key="c" class="code-chip mono">{{ c }}</span></span>
            <span v-if="errorTrigger.error" class="ov-foot text-warning" :title="errorTrigger.error"><TriangleAlert :size="12" aria-hidden="true" /> {{ errorTrigger.error }}</span>
            <span class="ov-foot trigger-stats tabular">
              <span :title="date(errorTrigger.matchedAt)">最近触发 <b>{{ errorTrigger.matchedAt ? timeOfDay.format(errorTrigger.matchedAt) : '—' }}</b></span>
              <span>累计触发 <b>{{ errorTrigger.matchedTotal }}</b> 次</span>
            </span>
            <button v-if="errorTrigger.matchedAt" type="button" class="ov-foot last-hit"
              aria-haspopup="dialog" :title="`${errorTrigger.matchedAccount || '—'} · ${errorTrigger.matchedCode} · ${date(errorTrigger.matchedAt)}`"
              @click="showLastHit">
              <span class="hit-account">{{ errorTrigger.matchedAccount || '—' }}</span>
              <span class="hit-field">{{ hitField }}</span>
              <ChevronRight :size="13" aria-hidden="true" />
            </button>
            <span v-else class="ov-foot">暂无命中记录</span>
          </template>
          <template v-else>
            <span class="ov-value ov-text off">未开启</span>
            <span class="ov-foot">在参数配置中填写触发错误码后启用</span>
          </template>
        </div>
      </section>

      <section class="panel list-panel">
        <div class="list-toolbar">
          <div class="list-filters">
            <ZInput v-model="search" class="list-search" placeholder="搜索名称、邮箱、地区或备注" clearable aria-label="搜索账户"><template #prefix><Search :size="15" /></template></ZInput>
            <ZSelect v-model="plan" class="list-filter" :options="plans" aria-label="订阅类型筛选" />
            <ZSelect v-model="state" class="list-filter" :options="statuses" aria-label="账户状态筛选" />
            <ZSelect v-model="group" class="list-filter" :options="groups" aria-label="账户分组筛选" />
            <ZSelect v-model="regionFilter" class="list-filter" :options="regionOptions" aria-label="充值地区筛选" />
            <ZSelect v-model="resultFilter" class="list-filter" :options="resultOptions" aria-label="检测结果筛选" @change="queueOnly=false" />
            <ZSelect v-model="renewFilter" class="list-filter" :options="renewOptions" aria-label="续订标记筛选" />
            <ZSelect v-if="siwcActive" v-model="siwcFilter" class="list-filter" :options="siwcFilterOptions" aria-label="推理通道筛选" />
          </div>
          <div class="list-actions">
            <Transition name="ui-reveal"><div v-if="selectedAccounts.length > 1" class="move-actions" role="group" aria-label="批量移组">
              <ZButton v-for="option in moveOptions" :key="option.group" size="small" :class="option.group"
                :title="option.hint" :disabled="busy || !option.rows.length"
                @click="openMove(option.group, option.target, option.rows)">{{ option.label }}</ZButton>
            </div></Transition>
            <ZButton :disabled="busy || !filtered.length" title="批量统一修改已选或当前筛选账户的并发上限、RPM 上限、使用额度上限、充值地区与出口代理" @click="openLimitsDialog()"><template #icon><SlidersHorizontal :size="15" /></template>改并发/限额</ZButton>
            <ZButton :disabled="busy || !accounts.length" :loading="pending==='apply-naming'" :title="selectedAccounts.length ? `按三态命名规则批量重命名已选的 ${selectedAccounts.length} 个账户` : '按三态命名规则一键批量重命名全部 OpenAI 账户'" @click="applyNamingAll(selectedAccounts.length ? selectedAccounts.map(a => a.id) : undefined)"><template #icon><Tag :size="15" /></template>{{ selectedAccounts.length ? `一键改名（${selectedAccounts.length}）` : '一键改名' }}</ZButton>
            <ZButton :disabled="busy || !accounts.length" :loading="pending==='apply-weights'" :title="selectedAccounts.length ? `按套餐优先级一键修改已选 ${selectedAccounts.length} 个账户的调度权重（1–100，默认 Team 100 最高，其他 1）` : '按套餐优先级一键修改全部 OpenAI 账户的调度权重（1–100，数值越大优先级越高，默认 Team 100、其他 1）'" @click="openWeightsDialog"><template #icon><Scale :size="15" /></template>{{ selectedAccounts.length ? `一键改权重（${selectedAccounts.length}）` : '一键改权重' }}</ZButton>
            <ZButton :disabled="busy || !config" :loading="pending==='save-fast-mode'" :class="{ 'is-fast-active': config?.fastMode?.enabled }" title="按套餐（如仅 Team）或单号自动注入 service_tier 开启 Fast / Ultrafast，所有用户照常走「正常」分组无需改 Key 授权" @click="openFastModeDialog"><template #icon><Zap :size="15" /></template>{{ fastModeToolbarSummary ? `Fast · ${fastModeToolbarSummary}` : 'Fast 加速' }}</ZButton>
            <ZButton :disabled="busy" :loading="pending==='sync-subs'" title="从 CPR 同步所有 OpenAI 账户的订阅到期时间（缺到期日的付费账户自动刷新一次 OAuth 令牌再重试）" @click="syncSubscriptions"><template #icon><CalendarClock :size="15" /></template>同步到期</ZButton>
            <ZButton :disabled="busy || accountsLoading" :loading="accountsLoading" @click="loadAccounts()"><template #icon><RefreshCw :size="15" /></template>刷新账户</ZButton>
            <ZButton type="primary" :disabled="busy || !chosen.length" @click="openSubmit(chosen.map(a=>a.id))"><template #icon><Play :size="15" /></template>检测所选（{{ chosen.length }}）</ZButton>
          </div>
        </div>
        <div class="selection-bar" :class="{ 'has-selection': selectedAccounts.length }">
          <ZCheckbox :model-value="allPage" :disabled="!pageCandidates.length || busy" label="选择当前页" @change="selectPage" />
          <span class="selection-count">已选 <b>{{ selectedAccounts.length }}</b> 个 · 匹配 <b>{{ filtered.length }}</b> 个</span>
          <ZButton v-if="selected.length" size="small" variant="text" :disabled="busy" @click="selected=[]">清空选择</ZButton>
          <ZButton v-if="chosen.length" size="small" variant="plain" :disabled="busy" title="向已选账户发送自定义提示词并当场返回结果（不走检测队列、不改动健康状态）" @click="openPromptTest(chosen.map(a=>a.id))"><template #icon><MessageSquareText :size="13" /></template>提示词直测（{{ Math.min(chosen.length, 10) }}）</ZButton>
          <ZButton v-if="selectedEnabledAccounts.length" size="small" :disabled="busy" title="立即停止已勾选账户的 CPR 调度，并自动停止其正在运行/排队的哨兵检测任务" @click="toggleAccountsEnabled(selectedEnabledAccounts, false)">停止调度（{{ selectedEnabledAccounts.length }}）</ZButton>
          <ZButton v-if="selectedDisabledAccounts.length" size="small" type="primary" variant="plain" :disabled="busy" title="恢复已勾选账户的 CPR 调度与哨兵检测" @click="toggleAccountsEnabled(selectedDisabledAccounts, true)">开启调度（{{ selectedDisabledAccounts.length }}）</ZButton>
          <ZButton v-if="selectedAccounts.length" type="danger" variant="plain" size="small" :disabled="busy" title="从 CPR 永久删除已勾选的账户（生命周期历史将自动归档保留）" @click="openDeleteAccounts(selectedAccounts)"><template #icon><Trash2 :size="13" /></template>删除所选（{{ selectedAccounts.length }}）</ZButton>
          <ZButton v-if="resultFilter || queueOnly || paidFilter" size="small" variant="text" @click="resultFilter='';paidFilter='';queueOnly=false">清除结果筛选</ZButton>
          <div class="paid-quick-bar" role="group" aria-label="付费账户快捷筛选">
            <span class="pq-tag">付费</span>
            <button type="button" class="pq-btn" :class="{ active: paidFilter==='upgradeable' }" @click="togglePaidFilter('upgradeable')">
              可升级 ≥ {{ upgradeDays }} 天<b v-if="paidFilterCounts.upgradeable" class="tabular">{{ paidFilterCounts.upgradeable }}</b>
            </button>
            <button type="button" class="pq-btn" :class="{ active: paidFilter==='observing' }" @click="togglePaidFilter('observing')">
              观察中 &lt; {{ upgradeDays }} 天<b v-if="paidFilterCounts.observing" class="tabular">{{ paidFilterCounts.observing }}</b>
            </button>
            <button type="button" class="pq-btn tone-warn" :class="{ active: paidFilter==='expiring' }" @click="togglePaidFilter('expiring')">
              快到期 ≤ {{ expiryWarnDays }} 天<b v-if="paidFilterCounts.expiring" class="tabular">{{ paidFilterCounts.expiring }}</b>
            </button>
            <button type="button" class="pq-btn pq-days-btn" :disabled="!config" @click="openDaysDialog">设置天数</button>
          </div>
        </div>
        <ZSelect v-model="mobileSort" class="mobile-sort" :options="mobileSortOptions" aria-label="账户排序" />
        <ZTable class="account-table" :sort="accountSort" @sort-change="accountSort=$event" :columns="columns" :data="visible" :row-key="a=>a.id" :loading="firstLoad" empty-text="没有匹配的账户">
          <template #empty>
            <ZEmpty v-if="accountsError" :icon="CircleAlert" title="无法读取账户" description="请重试读取账户列表。" surface="none" class="table-empty" />
            <ZEmpty v-else-if="accounts.length" :icon="SearchX" title="没有匹配的账户" description="调整搜索词或筛选条件后再试。" surface="none" class="table-empty"><template v-if="filtersActive" #action><ZButton size="small" @click="clearFilters">清除全部筛选</ZButton></template></ZEmpty>
            <ZEmpty v-else :icon="Users" title="暂无账户" description="在 CPR 中添加账户后，会在这里列出可检测的账户。" surface="none" class="table-empty" />
          </template>
          <template #select="{row}"><ZCheckbox :model-value="selected.includes(row.id)" :disabled="busy || (!selected.includes(row.id) && !canSelect(row))" :aria-label="`选择 ${row.email || row.name}`" @change="checked=>selectOne(row.id,checked)" /></template>
          <template #identity="{row}"><div class="identity"><span class="avatar" aria-hidden="true">{{ (row.email || row.name || '?').slice(0,1).toUpperCase() }}</span><div><b :title="row.email || row.name">{{ row.email || row.name }}</b><small :title="row.id">{{ row.email && row.name && row.name !== row.email ? `${row.name} · ${row.provider}` : row.provider }}</small></div></div></template>
          <template #plan="{row}">
            <div class="plan-cell">
              <div class="plan-head">
                <span class="pill plan-pill" :class="planTierClass(row.planType)" :style="planStyle(row.planType)" :title="row.planType ? `${planDisplayName(row.planType)} (${row.planType})` : undefined">{{ planDisplayName(row.planType) }}</span>
                <button
                  v-if="row.supported"
                  type="button"
                  role="switch"
                  class="plan-renew-toggle"
                  :class="effectiveRenew(row).value === true ? 'is-on' : effectiveRenew(row).value === false ? 'is-off' : 'is-unset'"
                  :aria-checked="effectiveRenew(row).value === true"
                  :disabled="!!renewSaving[row.id]"
                  :title="`${effectiveRenew(row).manual ? '手动标记' : '自动同步'}：${effectiveRenew(row).value === true ? '续订' : effectiveRenew(row).value === false ? '不续' : '未标记'}（点击切换，方便整理）`"
                  @click.stop="toggleRenew(row)"
                >
                  <i class="renew-dot" aria-hidden="true" />
                  <span>{{ effectiveRenew(row).value === true ? '续订' : effectiveRenew(row).value === false ? '不续' : '未标' }}</span>
                </button>
                <button
                  v-if="siwcActive && siwcSlotOf(row)"
                  type="button"
                  class="siwc-plan-badge"
                  :class="siwcBadgeInfo(siwcSlotOf(row)!).cls"
                  :title="siwcBadgeInfo(siwcSlotOf(row)!).title"
                  @click.stop="openSiwcModal(row)"
                >
                  {{ siwcBadgeInfo(siwcSlotOf(row)!).label }}
                </button>
              </div>
              <div v-if="row.quota5hUsed != null || row.quota7dUsed != null" class="quota-bars tabular">
                <div v-if="row.quota5hUsed != null" class="q-row" :title="`5h 已用 ${row.quota5hUsed.toFixed(0)}%${row.quota5hLimitPercent != null ? ' · 调度上限 ' + row.quota5hLimitPercent + '%' : ''}${row.quota5hResetAt ? ' · 重置 ' + date(row.quota5hResetAt) : ''}`">
                  <span>5h</span><span class="q-track"><i :class="`tone-${quotaTone(row.quota5hUsed)}`" :style="{ width: `${Math.min(100, Math.max(0, row.quota5hUsed))}%` }" /><em v-if="row.quota5hLimitPercent != null && row.quota5hLimitPercent < 100" class="q-cap-mark" :style="{ left: `${row.quota5hLimitPercent}%` }" /></span><b>{{ Math.round(row.quota5hUsed) }}%</b><small v-if="row.quota5hLimitPercent != null" class="q-lim" :class="{ hit: row.quota5hUsed >= row.quota5hLimitPercent }">限{{ row.quota5hLimitPercent }}%</small><small v-if="row.quota5hResetAt" class="q-reset">{{ formatResetShort(row.quota5hResetAt, clock) }}</small>
                </div>
                <div v-if="row.quota7dUsed != null" class="q-row" :title="`7d 已用 ${row.quota7dUsed.toFixed(0)}%${row.quota7dLimitPercent != null ? ' · 调度上限 ' + row.quota7dLimitPercent + '%' : ''}${row.quota7dResetAt ? ' · 重置 ' + date(row.quota7dResetAt) : ''}`">
                  <span>7d</span><span class="q-track"><i :class="`tone-${quotaTone(row.quota7dUsed)}`" :style="{ width: `${Math.min(100, Math.max(0, row.quota7dUsed))}%` }" /><em v-if="row.quota7dLimitPercent != null && row.quota7dLimitPercent < 100" class="q-cap-mark" :style="{ left: `${row.quota7dLimitPercent}%` }" /></span><b>{{ Math.round(row.quota7dUsed) }}%</b><small v-if="row.quota7dLimitPercent != null" class="q-lim" :class="{ hit: row.quota7dUsed >= row.quota7dLimitPercent }">限{{ row.quota7dLimitPercent }}%</small><small v-if="row.quota7dResetAt" class="q-reset">{{ formatResetShort(row.quota7dResetAt, clock) }}</small>
                </div>
              </div>
              <div v-if="accountQuotaInfo(row)" class="quota-usd-line tabular" :title="accountQuotaInfo(row)!.title">
                <span v-if="accountQuotaInfo(row)!.usedUsd != null">用 <b>{{ compactUsd(accountQuotaInfo(row)!.usedUsd!) }}</b></span>
                <span v-if="accountQuotaInfo(row)!.capUsd != null">预估 <b>{{ compactUsd(accountQuotaInfo(row)!.capUsd!) }}</b></span>
                <span v-if="accountQuotaInfo(row)!.remainingUsd != null" class="q-rem">剩 {{ compactUsd(accountQuotaInfo(row)!.remainingUsd!) }}</span>
              </div>
              <div v-if="expiryInfo(row)" class="expiry-line tabular" :class="`tone-${expiryInfo(row)!.tone}`" :title="`订阅到期：${expiryInfo(row)!.dateText}`">
                {{ expiryInfo(row)!.dateText }} · {{ expiryInfo(row)!.remain }}
              </div>
            </div>
          </template>
          <template #groups="{row}">
            <div class="group-region-cell">
              <div class="tag-list" :title="row.groups.length > 1 ? `全部所属分组（${row.groups.length}）：${row.groups.map(g => g.name).join('、')}` : undefined">
                <span v-for="g in row.groups.slice(0, 2)" :key="g.id" class="pill group-pill" :title="g.name"
                  :class="g.id === config?.targetGroupId ? 'tone-danger' : g.id === config?.pendingGroupId ? 'test-group' : ''"><span class="group-pill-text">{{ g.name }}</span></span>
                <button
                  v-if="row.groups.length > 2"
                  type="button"
                  class="pill group-pill group-more-pill"
                  :title="`点击查看全部 ${row.groups.length} 个分组：${row.groups.map(g => g.name).join('、')}`"
                  @click.stop="openAccountSettings(row)"
                >+{{ row.groups.length - 2 }}</button>
                <span v-if="!row.groups.length" class="cell-empty">未分组</span>
              </div>
              <div class="region-proxy-row">
                <button
                  type="button"
                  class="region-chip"
                  :class="`is-${billingRegionInfo(row).source}`"
                  :title="billingRegionInfo(row).title"
                  @click.stop="openAccountSettings(row)"
                >
                  <Globe :size="11" aria-hidden="true" />
                  <span>{{ billingRegionInfo(row).label }}</span>
                </button>
                <button
                  type="button"
                  class="proxy-ip-chip"
                  :class="`is-${proxyIpInfo(row).kind}`"
                  :title="proxyIpInfo(row).title"
                  @click.stop="openAccountSettings(row)"
                >
                  <span>{{ proxyIpInfo(row).label }}</span>
                </button>
              </div>
            </div>
          </template>
          <template #status="{row}">
            <div class="status-load-cell" :title="loadTooltip(row)">
              <div class="status-top-row">
                <span class="pill dot account-status" :class="`tone-${accountTone(row)}`">{{ status(row) }}</span>
                <span
                  class="status-switch-wrap"
                  :title="row.enabled ? '调度已开启：点击停止 CPR 调度，同时自动停止该账户的哨兵检测' : '调度已停止（测试已自动跳过）：点击重新开启 CPR 调度与哨兵检测'"
                  @click.stop
                >
                  <ZSwitch
                    class="status-switch"
                    :model-value="row.enabled"
                    :disabled="busy || !!togglingEnabled[row.id]"
                    :aria-label="row.enabled ? `停止 ${row.email || row.name} 的调度与检测` : `开启 ${row.email || row.name} 的调度与检测`"
                    @update:model-value="toggleAccountsEnabled([row], Boolean($event))"
                  />
                </span>
              </div>
              <div class="load-metrics tabular">
                <button type="button" class="load-metrics-btn" :aria-label="`修改 ${row.email || row.name} 的并发和 RPM 上限`" @click.stop="openLimitsDialog(row)">
                  <span class="lm-conc-row" :class="`tone-${concurrencyCells(row).tone}`">
                    <span v-if="concurrencyCells(row).segs > 0" class="lm-cells" aria-hidden="true">
                      <i v-for="idx in concurrencyCells(row).segs" :key="idx" :class="{ lit: idx <= concurrencyCells(row).lit }" />
                    </span>
                    <span v-else class="lm-k">并发</span>
                    <b>{{ concurrencyCells(row).label }}</b>
                  </span>
                  <span class="lm-row" :class="{ 'tone-active': (row.activeSessions ?? 0) > 0 }"><span class="lm-k">会话</span><b>{{ row.activeSessions ?? 0 }}</b></span>
                  <span class="lm-row" :class="rpmTone(row)"><span class="lm-k">RPM</span><b>{{ row.currentRpm ?? 0 }}/{{ row.rpmLimit && row.rpmLimit > 0 ? row.rpmLimit : '∞' }}</b></span>
                  <span class="lm-row" :class="tpsTone(row)"><span class="lm-k">TPS</span><b>{{ formatTps(row.avgTps) }}</b></span>
                  <span class="lm-row" :class="errorRateTone(row)"><span class="lm-k">错误率</span><b>{{ formatErrorRate(row.errorRate) }}</b></span>
                </button>
                <button
                  type="button"
                  class="lm-row lm-weight-btn"
                  :class="(row.weight ?? 1) > 1 ? 'tone-weight-high' : 'tone-weight-default'"
                  :title="`CPR 调度权重 ${row.weight ?? 1}（1–100，数值越大优先级越高，默认 1）· 点击修改该账户权重`"
                  :aria-label="`修改 ${row.email || row.name} 的调度权重（当前 ${row.weight ?? 1}）`"
                  @click.stop="openAccountSettings(row)"
                >
                  <span class="lm-k">权重</span>
                  <b class="lm-weight-val">{{ row.weight ?? 1 }}</b>
                </button>
                <button
                  v-if="row.supported && config?.fastMode?.enabled && (effectiveFastModeForAccount(row).mode !== 'default' || effectiveFastModeForAccount(row).source === 'account')"
                  type="button"
                  class="lm-row lm-weight-btn lm-fast-btn"
                  :class="`tone-fast-${effectiveFastModeForAccount(row).mode}`"
                  :title="`Fast 加速：${FAST_MODE_SHORT[effectiveFastModeForAccount(row).mode]}（${effectiveFastModeForAccount(row).source === 'account' ? '单号覆盖' : '套餐规则'}）· 点击修改该账户设置`"
                  :aria-label="`修改 ${row.email || row.name} 的 Fast 加速设置`"
                  @click.stop="openAccountSettings(row)"
                >
                  <span class="lm-k">加速</span>
                  <b class="lm-fast-val">{{ FAST_MODE_SHORT[effectiveFastModeForAccount(row).mode] }}</b>
                </button>
              </div>
            </div>
          </template>
          <template #result="{row}">
            <span v-if="!row.supported" class="cell-empty">暂不支持此提供方</span>
            <div v-else-if="jobOf(row) || hasHealthSignal(row)" class="cell-stack">
              <template v-if="jobOf(row) && (active(jobOf(row)) || !hasHealthSignal(row))">
                <div class="cell-line">
                  <span class="pill dot" :class="[`tone-${verdictTone(shownVerdict(jobOf(row)!))}`, { pulse: active(jobOf(row)) }]">{{ verdict(shownVerdict(jobOf(row)!)) }}</span>
                  <span v-if="(jobOf(row)!.detectionMethod ?? 'fingerprint') !== 'fingerprint' || (jobOf(row)!.detectionMethods?.length ?? 0) > 1" class="cell-method">{{ (jobOf(row)!.detectionMethods ?? [jobOf(row)!.detectionMethod ?? 'fingerprint']).map(m => detectionMethodLabels[m]).join(' → ') }}</span>
                  <span v-if="jobOf(row)!.prediction" class="cand-inline" :class="{ 'is-degraded': degradedModels.has(jobOf(row)!.prediction!) }" :title="`最高候选 ${jobOf(row)!.prediction} · ${jobOf(row)!.probability == null ? '仅排名' : percent(jobOf(row)!.probability)}`"><span class="mono">{{ jobOf(row)!.prediction }}</span><b class="tabular">{{ jobOf(row)!.probability == null ? '仅排名' : percent(jobOf(row)!.probability) }}</b></span>
                </div>
                <span v-if="detailText(jobOf(row)!)" class="cell-sub live-progress" :class="detailClass(jobOf(row)!)" role="status" :title="detailText(jobOf(row)!)">{{ detailText(jobOf(row)!) }}</span>
              </template>
              <HealthCell v-if="hasHealthSignal(row)" :health="healthOf(row)!" :provider="row.provider" :now="clock" :observe-hours="config?.recovery?.observeHours" :min-pass-rounds="config?.recovery?.minPassRounds" @open-timeline="openTimelineModal(row, $event)" />
              <span v-if="hasHealthSignal(row) && jobOf(row) && !active(jobOf(row)) && detailText(jobOf(row)!) && (jobOf(row)!.status === 'failed' || /失败/.test(jobOf(row)!.message || ''))" class="cell-sub" :class="detailClass(jobOf(row)!)" :title="detailText(jobOf(row)!)">{{ detailText(jobOf(row)!) }}</span>
            </div>
            <span v-else class="cell-empty">尚未检测</span>
          </template>
          <template #time="{row}">
            <div v-if="jobOf(row)" class="cell-stack">
              <time class="cell-time tabular" :title="date(jobOf(row)!.finishedAt || jobOf(row)!.createdAt)">{{ when(jobOf(row)!.finishedAt || jobOf(row)!.createdAt) }}</time>
              <span class="detection-source" :class="`src-${jobOf(row)!.source}`" :title="sourceLabel(jobOf(row)!.source, jobOf(row)!.triggerCode, jobOf(row)!.plan?.name)">{{ sourceLabel(jobOf(row)!.source, jobOf(row)!.triggerCode, jobOf(row)!.plan?.name) }}</span>
            </div>
            <span v-else class="cell-empty">—</span>
          </template>
          <template #actions="{row}">
            <div class="row-actions">
              <ZButton size="small" :disabled="!canDetect(row) || busy" :title="isQuotaBlocked(row) ? '账户已达额度上限（额度暂停），CPR 宿主会拒绝调度，已自动跳过检测，窗口重置后自动恢复' : undefined" @click="openSubmit([row.id])">检测</ZButton>
              <ZButton v-if="manualOriginal" size="small" :disabled="!canMoveGroup(row, row.originalGroupIds)" :title="row.originalGroupIds ? '移回原分组「' + originalName(row.originalGroupIds) + '」' : '无历史原分组信息'" @click="openMove('original', [], [row], true)">回原组</ZButton>
              <ZButton v-else-if="normalTargets.length" size="small" :disabled="!canMoveRow(row, normalTargets)" :loading="movingAccounts[row.id]==='normal'" :title="moveHint(row, normalTargets)" @click="moveAccountGroup(row, 'normal', normalTargets)">回正常</ZButton>
              <ZButton v-if="degradedTargets.length" size="small" :disabled="!canMoveRow(row, degradedTargets)" :loading="movingAccounts[row.id]==='degraded'" :title="moveHint(row, degradedTargets)" @click="moveAccountGroup(row, 'degraded', degradedTargets)">移隔离</ZButton>
              <ZButton v-else-if="row.supported" size="small" :disabled="busy" title="尚未配置降智隔离分组，点击前往「参数配置 → 降智处理」设置" @click="promptIsolateSetup">移隔离</ZButton>
              <ZButton v-if="row.canRefreshToken" size="small" :disabled="!!refreshingTokens[row.id]" :loading="!!refreshingTokens[row.id]" :title="tokenRefreshTitle(row)" @click="refreshAccountToken(row)">刷令牌</ZButton>
              <ZButton v-if="siwcActive && row.supported && row.canRefreshToken" size="small" :type="siwcSlotOf(row)?.enabled && siwcSlotOf(row)?.eligibility !== 'ineligible' ? 'primary' : undefined" :disabled="busy" :title="siwcSlotOf(row) ? '管理该账号的 SIWC 双授权（验证资格 / 切换通道 / 刷令牌 / 解绑）' : '为该 OpenAI OAuth 账号绑定 SIWC 双授权（底层透传调用 cpr-siwc 插件）'" @click="openSiwcModal(row)">SIWC</ZButton>
              <ZButton v-if="jobOf(row)" size="small" variant="text" :disabled="busy" :loading="pending===`report:${jobOf(row)!.id}`" @click="openReport(jobOf(row)!.id)">报告</ZButton>
              <ZButton v-if="row.supported" size="small" variant="text" :disabled="busy" @click="openLifecycleFor(row.id)">档案</ZButton>
              <button type="button" class="row-gear-btn" :disabled="busy" :title="`设置 ${row.email || row.name}（名称、备注、代理地区、并发/RPM、权重、分组）`" :aria-label="`设置 ${row.email || row.name}`" @click="openAccountSettings(row)"><Settings2 :size="14" /></button>
              <button type="button" class="row-gear-btn is-danger" :disabled="busy" :title="`从 CPR 删除 ${row.email || row.name}（生命周期历史会自动归档保留）`" :aria-label="`删除 ${row.email || row.name}`" @click="openDeleteAccounts([row])"><Trash2 :size="14" /></button>
            </div>
          </template>
        </ZTable>
        <div class="list-footer"><ZPagination v-model:current-page="page" v-model:page-size="pageSize" :total="filtered.length" :page-sizes="[10,20,50,100]" /></div>
        <Transition name="ui-reveal"><div v-if="activeJobs" class="queue-bar" role="region" aria-label="检测队列">
          <span class="queue-text"><Activity :size="15" aria-hidden="true" /><span>队列中 <b class="tabular">{{ activeJobs }}</b> 个检测任务</span><span class="queue-parts">{{ queueBreakdown }}</span></span>
          <span class="queue-actions">
            <ZButton size="small" :disabled="busy" title="调整并行检测数（可设 0 不限排队，最高 100 路全并发）" @click="settingsSection='request'; tab='settings'">调整并行数</ZButton>
            <ZButton v-if="manualJobs" size="small" :disabled="busy" :loading="pending==='cancel:manual'" @click="cancel(undefined,'manual')"><template #icon><Square :size="12" /></template>停止手动队列</ZButton>
            <ZButton v-if="scheduledJobs" size="small" :disabled="busy" :loading="pending==='cancel:schedule'" @click="cancel(undefined,'schedule')"><template #icon><Square :size="12" /></template>停止自动队列</ZButton>
            <ZButton v-if="passiveJobs" size="small" :disabled="busy" :loading="pending==='cancel:passive'" @click="cancel(undefined,'passive')"><template #icon><Square :size="12" /></template>停止被动触发队列</ZButton>
            <ZButton v-if="triggeredJobs" size="small" :disabled="busy" :loading="pending==='cancel:error_code'" @click="cancel(undefined,'error_code')"><template #icon><Square :size="12" /></template>停止日志触发队列</ZButton>
          </span>
        </div></Transition>
      </section>
    </div>

    <LogsView v-else-if="tab==='logs'" key="logs" @error="error=$event" />

    <LifecycleView v-else-if="tab==='lifecycle'" key="lifecycle" :focus-account-id="focusLifecycleId" :region-presets="regionPresets" @clear-focus="focusLifecycleId=null" @error="error=$event" @notice="notice=$event" @migrated="loadConfig(); loadAccounts(); loadHealth()" />

    <div v-else-if="tab==='settings' && config && banks" key="settings" class="view">
    <Settings :key="settingsKey" :pending="pending" v-model:section="settingsSection"
      v-model:fingerprint-open="fingerprintOpen" v-model:general-open="generalOpen" :config="config" :revision="revision" :banks="banks" :keys="keys" :accounts="accounts" :accounts-ready="accountsReady" :groups="allGroups" :selected="selected" :schedule-states="scheduleStates" :wecom-state="wecomState" :siwc-status="siwcStatus" @run="runPlan" @downgrade="downgrade" :next-due="nextDue" :schedule-error="scheduleError" :error-trigger="errorTrigger" :busy="busy" @save="save" @bank="bank" @apply-naming="applyNamingAll" @apply-weights="submitWeights(true)" @wecom-state="wecomState=$event" @refresh-siwc="loadSiwcStatus(true)" @notice="notice=$event" @error="error=$event" />
    </div>

    <div v-else-if="tab==='history'" key="history" class="view">
      <section class="overview overview-history" aria-label="检测记录概览">
        <button type="button" class="ov-tile ov-filter tone-primary" :class="{ active: !historyVerdict }" :aria-pressed="!historyVerdict" :aria-label="`全部记录 ${jobs.length}`" @click="historyVerdict=''">
          <span class="ov-head"><span class="ov-icon"><ListChecks :size="15" /></span><span class="ov-label">全部记录</span></span>
          <span class="ov-value tabular">{{ jobs.length }}</span>
        </button>
        <button type="button" class="ov-tile ov-filter" :class="[{ active: historyVerdict==='degraded' }, historyCounts.degraded ? 'tone-danger' : '']" :aria-pressed="historyVerdict==='degraded'" :aria-label="`降智记录 ${historyCounts.degraded}`" @click="historyVerdict='degraded'">
          <span class="ov-head"><span class="ov-icon"><ShieldAlert :size="15" /></span><span class="ov-label">降智</span></span>
          <span class="ov-value tabular">{{ historyCounts.degraded }}</span>
        </button>
        <button type="button" class="ov-tile ov-filter tone-success" :class="{ active: historyVerdict==='no_match' }" :aria-pressed="historyVerdict==='no_match'" :aria-label="`未降智记录 ${historyCounts.no_match}`" @click="historyVerdict='no_match'">
          <span class="ov-head"><span class="ov-icon"><CircleCheck :size="15" /></span><span class="ov-label">未降智</span></span>
          <span class="ov-value tabular">{{ historyCounts.no_match }}</span>
        </button>
        <button type="button" class="ov-tile ov-filter" :class="{ active: historyVerdict==='other' }" :aria-pressed="historyVerdict==='other'" :aria-label="`其他记录 ${historyCounts.other}`" @click="historyVerdict='other'">
          <span class="ov-head"><span class="ov-icon"><CircleAlert :size="15" /></span><span class="ov-label" title="进行中、疑似、证据不足、失败或已取消">其他</span></span>
          <span class="ov-value tabular">{{ historyCounts.other }}</span>
        </button>
      </section>
      <section class="panel list-panel">
        <div class="list-toolbar">
          <div class="list-filters">
            <ZInput v-model="historySearch" class="list-search" placeholder="搜索账户名称或ID" clearable aria-label="搜索历史账户"><template #prefix><Search :size="15" /></template></ZInput>
            <ZSelect v-if="historyPlans.length>1 || historyPlan" v-model="historyPlan" class="list-filter" :options="historyPlans" aria-label="历史定时计划筛选" />
            <ZSelect v-model="historyVerdict" class="list-filter" :options="resultOptions" aria-label="历史结论筛选" />
          </div>
          <div class="list-actions">
            <span class="list-hint">保留各轮概率、参数及指纹库版本</span>
            <ZButton :disabled="busy" :loading="pending==='refresh-history'" @click="action(refreshJobs,'refresh-history')"><template #icon><RefreshCw :size="15" /></template>刷新</ZButton>
          </div>
        </div>
        <div class="selection-bar" :class="{ 'has-selection': selectedHistory.length }">
          <ZCheckbox :model-value="allHistory" :disabled="!historyCandidates.length || busy" :label="allHistory ? '取消全选' : `全选筛选结果（${historyCandidates.length}）`" @change="selectHistoryAll" />
          <span class="selection-count">已选 <b>{{ selectedHistory.length }}</b> 条 · 匹配 <b>{{ history.length }}</b> 条</span>
          <ZButton v-if="historySelected.length" size="small" variant="text" @click="historySelected=[]">清空选择</ZButton>
          <ZButton v-if="historyVerdict" size="small" variant="text" @click="historyVerdict=''">清除结论筛选</ZButton>
          <span class="selection-tail"><ZButton type="danger" variant="plain" size="small" :disabled="busy || !selectedHistory.length" @click="openDelete(selectedHistory.map(j=>j.id))">删除所选（{{ selectedHistory.length }}）</ZButton></span>
        </div>
        <ZTable class="history-table" :columns="historyColumns" :data="visibleHistory" :row-key="j=>j.id" empty-text="还没有检测记录">
          <template #empty>
            <ZEmpty v-if="jobs.length && historyFiltersActive" :icon="SearchX" title="没有匹配的检测记录" description="调整搜索词或筛选条件后再试。" surface="none" class="table-empty"><template #action><ZButton size="small" @click="clearHistoryFilters">清除全部筛选</ZButton></template></ZEmpty>
            <ZEmpty v-else :icon="History" title="还没有检测记录" description="在账户检测中选择账户并开始检测后，结果会保存在这里。" surface="none" class="table-empty" />
          </template>
          <template #select="{row}"><ZCheckbox :model-value="historySelected.includes(row.id)" :disabled="!historyDeletable(row) || busy" :aria-label="`选择 ${row.accountName} 的检测记录 ${date(row.createdAt)}`" @change="checked=>selectHistoryOne(row.id,checked)" /></template>
          <template #account="{row}"><div class="identity"><span class="avatar" aria-hidden="true">{{ (row.accountName || '?').slice(0,1).toUpperCase() }}</span><div><b :title="row.accountName">{{ row.accountName }}</b><small class="mono" :title="row.id">{{ row.accountId }}</small></div></div></template>
          <template #result="{row}">
            <div class="cell-stack">
              <span class="pill dot" :class="[`tone-${verdictTone(shownVerdict(row))}`, { pulse: active(row) }]">{{ verdict(shownVerdict(row)) }}</span>
              <span v-if="detailText(row)" class="cell-sub" :class="detailClass(row)" :title="detailText(row)">{{ detailText(row) }}</span>
            </div>
          </template>
          <template #model="{row}">
            <span v-if="(row.detectionMethod ?? 'fingerprint') !== 'fingerprint' || (row.detectionMethods?.length ?? 0) > 1" class="src-pill">{{ (row.detectionMethods ?? [row.detectionMethod ?? 'fingerprint']).map(m => detectionMethodLabels[m]).join(' → ') }}</span>
            <div v-else-if="row.prediction" class="cand" :class="{ 'is-degraded': degradedModels.has(row.prediction) }">
              <span class="cand-name mono" :title="row.prediction">{{ row.prediction }}</span>
              <span class="cand-meter"><span class="meter" aria-hidden="true"><i :style="{ width: `${(row.probability ?? 0) * 100}%` }" /></span><b class="tabular">{{ row.probability == null ? '仅排名' : percent(row.probability) }}</b></span>
            </div>
            <span v-else class="cell-empty">—</span>
          </template>
          <template #createdAt="{row}">
            <div class="cell-stack">
              <time class="cell-time tabular" :title="date(row.createdAt)">{{ when(row.createdAt) }}</time>
              <span class="detection-source" :class="`src-${row.source}`" :title="sourceLabel(row.source, row.triggerCode, row.plan?.name)">{{ sourceLabel(row.source, row.triggerCode, row.plan?.name) }}</span>
            </div>
          </template>
          <template #actions="{row}"><div class="row-actions"><ZButton size="small" variant="text" :disabled="busy" :loading="pending===`report:${row.id}`" @click="openReport(row.id)">报告</ZButton><ZButton v-if="active(row)" size="small" variant="text" :disabled="busy" :loading="pending===`cancel:${row.id}`" @click="cancel(row.id)">取消</ZButton><ZButton v-else size="small" variant="text" class="row-delete" :disabled="busy || !historyDeletable(row)" :loading="pending===`delete:${row.id}`" @click="remove(row.id)">删除</ZButton></div></template>
        </ZTable>
        <div class="list-footer"><ZPagination v-model:current-page="historyPage" v-model:page-size="historySize" :total="history.length" :page-sizes="[10,20,50,100]" /></div>
      </section>
    </div>

    <Observations v-else-if="tab==='observations'" :accounts="accounts" :error-trigger="errorTrigger" @error="error=$event" />

    <TimelineModal
      v-model="timelineOpen"
      :account="timelineAccount"
      :detail="timelineDetail"
      :loading="timelineLoading"
      :now="clock"
      :observe-hours="config?.recovery?.observeHours"
      :min-pass-rounds="config?.recovery?.minPassRounds"
      :initial-bar="timelineInitialBar"
      :available-job-ids="availableJobIds"
      @open-lifecycle="openLifecycleFor"
      @open-report="timelineOpen = false; openReport($event)"
    />
    <ProbeBarTooltip />

    <ViewportDialog v-model="hitOpen" title="最近命中" width="25rem">
      <dl v-if="lastHit" class="rpt-kv">
        <div><dt>账户</dt><dd class="selectable">{{ lastHit.matchedAccount || '—' }}</dd></div>
        <div><dt>命中条件</dt><dd class="selectable">{{ lastHit.matchedCode ?? '—' }}</dd></div>
        <div><dt>命中时间</dt><dd>{{ date(lastHit.matchedAt) }}</dd></div>
      </dl>
      <template #footer><ZButton @click="hitOpen=false">关闭</ZButton></template>
    </ViewportDialog>

    <ViewportDialog v-model="limitsOpen" :title="limitsSingleAccount ? `修改并发 / 限额 · ${limitsSingleAccount.email || limitsSingleAccount.name}` : '批量修改并发 / 限额'" width="34rem" :close-on-click-modal="!busy">
      <div class="dlg limits-dlg">
        <div v-if="!limitsSingleAccount && selectedAccounts.length" class="limits-scope">
          <button type="button" class="limits-seg-btn" :class="{ active: limitsScope==='selected' }" @click="limitsScope='selected'">已选账户（{{ selectedAccounts.length }}）</button>
          <button type="button" class="limits-seg-btn" :class="{ active: limitsScope==='filtered' }" @click="limitsScope='filtered'">当前筛选全部（{{ filtered.length }}）</button>
        </div>
        <p class="dlg-lead">将修改 <b>{{ limitsTargetRows.length }}</b> 个账户的并发、限额与归属配置。</p>
        <div v-if="!limitsSingleAccount && limitsTargetRows.length" class="dlg-accounts">
          <span v-for="a in limitsTargetRows.slice(0, 6)" :key="a.id" class="pill group-pill">{{ a.email || a.name }}</span>
          <span v-if="limitsTargetRows.length > 6" class="pill tone-neutral">另 {{ limitsTargetRows.length - 6 }} 个</span>
        </div>

        <div class="limits-field">
          <label class="limits-label">并发上限（同时处理请求槽位数）</label>
          <div class="limits-seg" role="radiogroup" aria-label="并发上限操作">
            <button type="button" class="limits-seg-btn" :class="{ active: limitsConcurrencyMode==='keep' }" @click="limitsConcurrencyMode='keep'">不修改</button>
            <button type="button" class="limits-seg-btn" :class="{ active: limitsConcurrencyMode==='set' }" @click="limitsConcurrencyMode='set'">设为固定值</button>
            <button v-if="!limitsSingleAccount" type="button" class="limits-seg-btn" :class="{ active: limitsConcurrencyMode==='by_tier' }" @click="limitsConcurrencyMode='by_tier'; seedTierConcurrency(limitsTargetRows)">按付费等级</button>
            <button type="button" class="limits-seg-btn" :class="{ active: limitsConcurrencyMode==='clear' }" @click="limitsConcurrencyMode='clear'">恢复全局默认</button>
          </div>
          <ZInput v-if="limitsConcurrencyMode==='set'" v-model="limitsConcurrencyValue" type="number" min="1" placeholder="输入正整数，例如 3、5、10" aria-label="并发上限数值" />
          <div v-else-if="limitsConcurrencyMode==='by_tier'" class="tier-limits-grid">
            <div v-for="tb in limitsTierBreakdown" :key="tb.tier" class="tier-limit-row">
              <div class="tier-limit-meta">
                <span class="pill sm plan-pill" :class="planTierClass(tb.tier)" :style="planStyle(tb.tier)">{{ tb.label }}</span>
                <small class="tabular">{{ tb.accounts.length }} 个</small>
              </div>
              <ZInput v-model="limitsTierConcurrency[tb.tier]" type="number" min="1" placeholder="留空不改" :aria-label="`${tb.label} 并发上限`" />
            </div>
            <p class="help tier-limit-hint">为各付费等级分别填写并发上限（如 Plus 填 1、Pro 200 填 4、Pro 500 填 8），留空的等级保持原值不改。</p>
          </div>
          <p v-if="limitsConcurrencyMode==='clear'" class="help">清除单账户覆盖，改回跟随 CPR 系统设置中的默认并发上限。</p>
        </div>

        <div class="limits-field">
          <label class="limits-label">RPM 上限（每分钟最大请求数）</label>
          <div class="limits-seg" role="radiogroup" aria-label="RPM 上限操作">
            <button type="button" class="limits-seg-btn" :class="{ active: limitsRpmMode==='keep' }" @click="limitsRpmMode='keep'">不修改</button>
            <button type="button" class="limits-seg-btn" :class="{ active: limitsRpmMode==='set' }" @click="limitsRpmMode='set'">设为固定值</button>
            <button type="button" class="limits-seg-btn" :class="{ active: limitsRpmMode==='clear' }" @click="limitsRpmMode='clear'">恢复全局默认</button>
          </div>
          <ZInput v-if="limitsRpmMode==='set'" v-model="limitsRpmValue" type="number" min="0" placeholder="输入整数，0 表示不限，例如 20、60" aria-label="RPM 上限数值" />
          <p v-if="limitsRpmMode==='clear'" class="help">清除单账户覆盖，改回跟随 CPR 系统设置中的默认 RPM 上限。</p>
        </div>

        <div class="limits-field">
          <label class="limits-label">使用额度上限（5h / 7d 调度上限 %）</label>
          <div class="limits-seg" role="radiogroup" aria-label="使用额度上限操作">
            <button type="button" class="limits-seg-btn" :class="{ active: limitsQuotaMode==='keep' }" @click="limitsQuotaMode='keep'">不修改</button>
            <button type="button" class="limits-seg-btn" :class="{ active: limitsQuotaMode==='set' }" @click="limitsQuotaMode='set'">统一上限 %</button>
            <button v-if="!limitsSingleAccount" type="button" class="limits-seg-btn" :class="{ active: limitsQuotaMode==='by_tier' }" @click="limitsQuotaMode='by_tier'; seedTierQuota(limitsTargetRows)">按付费等级</button>
            <button type="button" class="limits-seg-btn" :class="{ active: limitsQuotaMode==='clear' }" @click="limitsQuotaMode='clear'">不限制（清除）</button>
          </div>
          <div v-if="limitsQuotaMode==='set'" class="quota-limit-box">
            <div class="acct-set-grid2">
              <div class="limits-field">
                <label class="limits-sub-label">5h 额度上限 (%)</label>
                <ZInput v-model="limitsQuota5hValue" type="number" min="1" max="100" placeholder="留空不改，如 85" aria-label="5h 额度上限百分比" />
              </div>
              <div class="limits-field">
                <label class="limits-sub-label">7d 额度上限 (%)</label>
                <ZInput v-model="limitsQuota7dValue" type="number" min="1" max="100" placeholder="留空不改，如 85" aria-label="7d 额度上限百分比" />
              </div>
            </div>
            <div class="quota-quick-row">
              <span>常用 7d 上限：</span>
              <button v-for="p in ['80', '85', '90', '95']" :key="p" type="button" class="acct-group-chip sm" :class="{ active: limitsQuota7dValue.trim() === p }" @click="limitsQuota7dValue = p">{{ p }}%</button>
            </div>
            <p class="help">留空的窗口保持不变；Pro 等无 5h 窗口的账号会自动跳过 5h，已配置的预热模型完整保留。达到上限后 CPR 会暂停该号调度（含探针检测）直至窗口重置。</p>
          </div>
          <div v-else-if="limitsQuotaMode==='by_tier'" class="quota-limit-box">
            <div class="tier-quota-head">
              <span>付费等级</span>
              <span>5h 上限 (%)</span>
              <span>7d 上限 (%)</span>
            </div>
            <div v-for="tb in limitsTierBreakdown" :key="tb.tier" class="tier-quota-row">
              <div class="tier-limit-meta">
                <span class="pill sm plan-pill" :class="planTierClass(tb.tier)" :style="planStyle(tb.tier)">{{ tb.label }}</span>
                <small class="tabular">{{ tb.accounts.length }} 个</small>
              </div>
              <ZInput
                v-model="ensureTierQuota(tb.tier).q5"
                type="number"
                min="1"
                max="100"
                :disabled="!tb.has5h"
                :placeholder="tb.has5h ? '留空不改' : '无 5h'"
                :aria-label="`${tb.label} 5h 额度上限`"
              />
              <ZInput
                v-model="ensureTierQuota(tb.tier).q7"
                type="number"
                min="1"
                max="100"
                placeholder="留空不改"
                :aria-label="`${tb.label} 7d 额度上限`"
              />
            </div>
            <p class="help">为不同套餐单独设置 5h / 7d 调度上限（留空项保持原值不变），已配置的预热模型完整保留。</p>
          </div>
          <p v-if="limitsQuotaMode==='clear'" class="help">清除 5h 与 7d 窗口的使用额度百分比上限（恢复不限制，已配置的预热模型保留）。</p>
        </div>

        <div class="limits-field">
          <label class="limits-label">充值账单地区</label>
          <div class="limits-seg" role="radiogroup" aria-label="充值地区操作">
            <button type="button" class="limits-seg-btn" :class="{ active: limitsRegionMode==='keep' }" @click="limitsRegionMode='keep'">不修改</button>
            <button type="button" class="limits-seg-btn" :class="{ active: limitsRegionMode==='set' }" @click="limitsRegionMode='set'">设为指定地区</button>
            <button type="button" class="limits-seg-btn" :class="{ active: limitsRegionMode==='clear' }" @click="limitsRegionMode='clear'">清空手动地区</button>
          </div>
          <template v-if="limitsRegionMode==='set'">
            <div class="limits-label-row">
              <span class="help" style="margin:0">点选常用标签或自定义输入</span>
              <button type="button" class="link-mini" @click="editingRegionPresets = !editingRegionPresets">{{ editingRegionPresets ? '完成编辑' : '编辑标签' }}</button>
            </div>
            <div class="acct-group-chips">
              <template v-for="r in regionPresets" :key="r">
                <span v-if="editingRegionPresets" class="acct-group-chip is-editing">
                  <span>{{ r }}</span>
                  <button type="button" class="chip-del" :disabled="savingRegionPresets" :aria-label="`删除 ${r}`" @click="removeRegionPreset(r)">×</button>
                </span>
                <button
                  v-else
                  type="button"
                  class="acct-group-chip"
                  :class="{ active: limitsRegionValue.trim() === r }"
                  @click="limitsRegionValue = limitsRegionValue.trim() === r ? '' : r"
                >{{ r }}</button>
              </template>
            </div>
            <div v-if="editingRegionPresets" class="preset-edit-row">
              <ZInput v-model="newRegionPreset" placeholder="输入新标签，如：日区 / 家庭车" maxlength="20" @keydown.enter.prevent="addRegionPreset()" />
              <ZButton size="small" :disabled="savingRegionPresets || !newRegionPreset.trim()" @click="addRegionPreset()">添加</ZButton>
              <ZButton size="small" variant="text" :disabled="savingRegionPresets" @click="resetRegionPresets">恢复默认</ZButton>
            </div>
            <div class="region-input-row">
              <ZInput v-model="limitsRegionValue" placeholder="点选上方常用地区或直接输入，如：黑充 / 哈萨克斯坦" aria-label="批量充值地区" />
              <ZButton
                v-if="limitsRegionValue.trim() && !regionPresets.includes(limitsRegionValue.trim())"
                size="small"
                :disabled="savingRegionPresets"
                @click="addRegionPreset(limitsRegionValue)"
              >+ 存为标签</ZButton>
            </div>
          </template>
          <p v-if="limitsRegionMode==='clear'" class="help">清除手动标记的充值地区，改回按订阅账单币种自动识别。</p>
        </div>

        <div class="limits-field">
          <label class="limits-label">出口代理</label>
          <div class="limits-seg" role="radiogroup" aria-label="出口代理操作">
            <button type="button" class="limits-seg-btn" :class="{ active: limitsProxyMode==='keep' }" @click="limitsProxyMode='keep'">不修改</button>
            <button type="button" class="limits-seg-btn" :class="{ active: limitsProxyMode==='set' }" :disabled="!allProxies.length" @click="limitsProxyMode='set'">绑定代理</button>
            <button type="button" class="limits-seg-btn" :class="{ active: limitsProxyMode==='direct' }" @click="limitsProxyMode='direct'">恢复直连</button>
          </div>
          <ZSelect v-if="limitsProxyMode==='set'" v-model="limitsProxyId" :options="allProxies.map(p => ({ value: p.id, label: proxyOptionLabel(p) }))" aria-label="选择出口代理" />
          <p v-if="limitsProxyMode==='direct'" class="help">解除代理绑定，改回服务器直连。</p>
        </div>

      </div>
      <template #footer>
        <div class="dlg-footer-stack">
          <div v-if="limitsError" class="notice tone-danger" role="alert"><CircleAlert :size="15" aria-hidden="true" /><span>{{ limitsError }}</span></div>
          <div class="dlg-footer-btns">
            <ZButton :disabled="busy" @click="limitsOpen=false">取消</ZButton>
            <ZButton type="primary" :loading="pending==='update-limits'" :disabled="busy || !limitsTargetRows.length" @click="submitLimits">确认修改（{{ limitsTargetRows.length }}）</ZButton>
          </div>
        </div>
      </template>
    </ViewportDialog>

    <ViewportDialog v-model="daysOpen" title="设置筛选天数" width="26rem" :close-on-click-modal="!busy">
      <div class="dlg limits-dlg">
        <div class="limits-field">
          <label class="limits-label">可升级连续正常天数（N）</label>
          <ZInput v-model="daysUpgradeInput" type="number" min="1" max="365" placeholder="默认 7" aria-label="可升级连续正常天数" />
          <p class="help">Plus 等非 Pro 付费账户连续正常达到该天数进入「可升级」，未达到进入「观察中」。同时同步企微日报口径。</p>
        </div>
        <div class="limits-field">
          <label class="limits-label">快到期提醒天数（M）</label>
          <ZInput v-model="daysExpiryInput" type="number" min="1" max="90" placeholder="默认 7" aria-label="快到期提醒天数" />
          <p class="help">订阅剩余天数 ≤ 该值时标黄提醒，并纳入「快到期」筛选与企微日报。</p>
        </div>
      </div>
      <template #footer>
        <div class="dlg-footer-stack">
          <div v-if="daysError" class="notice tone-danger" role="alert"><CircleAlert :size="15" aria-hidden="true" /><span>{{ daysError }}</span></div>
          <div class="dlg-footer-btns">
            <ZButton :disabled="busy" @click="daysOpen=false">取消</ZButton>
            <ZButton type="primary" :loading="pending==='save-days'" :disabled="busy" @click="saveDaysConfig">保存设置</ZButton>
          </div>
        </div>
      </template>
    </ViewportDialog>

    <ViewportDialog v-model="acctSettingsOpen" :title="acctSettingsTarget ? `账户设置 · ${acctSettingsTarget.email || acctSettingsTarget.name || acctSettingsTarget.id}` : '账户设置'" width="36rem" :close-on-click-modal="!busy">
      <div v-if="acctSettingsTarget" class="dlg limits-dlg">
        <div class="acct-set-row">
          <div class="limits-field" style="flex:1">
            <label class="limits-label">账户名称</label>
            <ZInput v-model="acctForm.name" placeholder="可选，留空则显示邮箱" aria-label="账户名称" />
          </div>
          <div class="limits-field acct-enable-box">
            <label class="limits-label">调度状态</label>
            <button type="button" class="acct-enable-btn" :class="acctForm.enabled ? 'is-on' : 'is-off'" @click="acctForm.enabled = !acctForm.enabled">
              <i aria-hidden="true" />{{ acctForm.enabled ? '已启用' : '已停用' }}
            </button>
          </div>
        </div>
        <div class="limits-field">
          <div class="limits-label-row">
            <label class="limits-label">充值账单地区</label>
            <button type="button" class="link-mini" @click="editingRegionPresets = !editingRegionPresets">{{ editingRegionPresets ? '完成编辑' : '编辑标签' }}</button>
          </div>
          <div class="acct-group-chips">
            <template v-for="r in regionPresets" :key="r">
              <span v-if="editingRegionPresets" class="acct-group-chip is-editing">
                <span>{{ r }}</span>
                <button type="button" class="chip-del" :disabled="savingRegionPresets" :aria-label="`删除 ${r}`" @click="removeRegionPreset(r)">×</button>
              </span>
              <button
                v-else
                type="button"
                class="acct-group-chip"
                :class="{ active: acctForm.billingRegion.trim() === r }"
                @click="acctForm.billingRegion = acctForm.billingRegion.trim() === r ? '' : r"
              >{{ r }}</button>
            </template>
          </div>
          <div v-if="editingRegionPresets" class="preset-edit-row">
            <ZInput v-model="newRegionPreset" placeholder="输入新标签，如：日区 / 家庭车" maxlength="20" @keydown.enter.prevent="addRegionPreset()" />
            <ZButton size="small" :disabled="savingRegionPresets || !newRegionPreset.trim()" @click="addRegionPreset()">添加</ZButton>
            <ZButton size="small" variant="text" :disabled="savingRegionPresets" @click="resetRegionPresets">恢复默认</ZButton>
          </div>
          <div class="region-input-row">
            <ZInput v-model="acctForm.billingRegion" placeholder="如：美区 / 菲区 / 土区 / 黑充（留空则按账单币种自动识别）" aria-label="充值账单地区" />
            <ZButton
              v-if="acctForm.billingRegion.trim() && !regionPresets.includes(acctForm.billingRegion.trim())"
              size="small"
              :disabled="savingRegionPresets"
              @click="addRegionPreset(acctForm.billingRegion)"
            >+ 存为标签</ZButton>
          </div>
          <p v-if="healthOf(acctSettingsTarget)?.subscription?.billingCurrency" class="help">
            已从订阅同步账单币种：<b>{{ healthOf(acctSettingsTarget)!.subscription!.billingCurrency }}</b>（自动识别为 {{ regionFromCurrency(healthOf(acctSettingsTarget)!.subscription!.billingCurrency) }}）
          </p>
        </div>
        <div class="limits-field">
          <label class="limits-label">出口代理</label>
          <ZSelect v-model="acctForm.outboundProxyId" :options="proxyOptions" aria-label="账户出口代理" />
        </div>
        <div class="acct-set-grid3">
          <div class="limits-field">
            <label class="limits-label">并发上限</label>
            <ZInput v-model="acctForm.concurrencyLimit" type="number" min="1" placeholder="留空跟随默认" aria-label="并发上限" />
          </div>
          <div class="limits-field">
            <label class="limits-label">RPM 上限</label>
            <ZInput v-model="acctForm.rpmLimit" type="number" min="0" placeholder="0不限 / 留空默认" aria-label="RPM 上限" />
          </div>
          <div class="limits-field">
            <label class="limits-label">调度权重</label>
            <ZInput v-model="acctForm.weight" type="number" min="1" max="100" placeholder="默认 1（1-100）" aria-label="调度权重" />
          </div>
        </div>
        <div v-if="acctSettingsTarget?.supported" class="limits-field">
          <label class="limits-label">Fast / Ultrafast 加速覆盖</label>
          <ZSelect v-model="acctForm.fastMode" :options="acctFastModeOptions" aria-label="账户 Fast 加速覆盖" />
          <span v-if="!config?.fastMode?.enabled" class="help">提示：当前未开启全局「Fast 加速」总开关，需在主工具栏「Fast 加速」或「参数配置」中开启后生效。</span>
        </div>
        <div class="acct-set-grid2">
          <div class="limits-field">
            <label class="limits-label">5h 额度上限 (%)</label>
            <ZInput
              v-model="acctForm.quota5hLimit"
              type="number"
              min="1"
              max="100"
              :disabled="!acctHas5hQuota"
              :placeholder="!acctQuotaSettingsSupported ? '该平台暂不支持限额设置' : acctHas5hQuota ? '不限制 (1-100)' : '该账户无 5h 窗口'"
              aria-label="5h 额度上限"
            />
          </div>
          <div class="limits-field">
            <label class="limits-label">7d 额度上限 (%)</label>
            <ZInput
              v-model="acctForm.quota7dLimit"
              type="number"
              min="1"
              max="100"
              :disabled="!acctHas7dQuota"
              :placeholder="!acctQuotaSettingsSupported ? '该平台暂不支持限额设置' : acctHas7dQuota ? '不限制 (1-100)' : '未观测到 7d 窗口'"
              aria-label="7d 额度上限"
            />
          </div>
        </div>
        <div class="limits-field">
          <label class="limits-label">所属分组</label>
          <div class="acct-group-chips">
            <button
              v-for="g in acctGroupOptions"
              :key="g.id"
              type="button"
              class="acct-group-chip"
              :class="{ active: acctForm.groupIds.includes(g.id) }"
              @click="toggleAcctGroup(g.id)"
            >{{ g.name }}</button>
            <span v-if="!acctGroupOptions.length" class="cell-empty">暂无可选分组</span>
          </div>
        </div>
        <div class="limits-field">
          <label class="limits-label">备注</label>
          <ZInput v-model="acctForm.notes" placeholder="可选：记录来源批次、地区卡种或注意事项" aria-label="账户备注" />
        </div>
      </div>
      <template #footer>
        <div class="dlg-footer-stack">
          <div v-if="acctSettingsError" class="notice tone-danger" role="alert"><CircleAlert :size="15" aria-hidden="true" /><span>{{ acctSettingsError }}</span></div>
          <div class="dlg-footer-btns is-between">
            <ZButton v-if="acctSettingsTarget" type="danger" variant="plain" :disabled="busy" @click="openDeleteAccounts([acctSettingsTarget])"><template #icon><Trash2 :size="14" /></template>删除账号</ZButton>
            <div class="dlg-footer-right">
              <ZButton :disabled="busy" @click="acctSettingsOpen=false">取消</ZButton>
              <ZButton type="primary" :loading="pending==='save-acct-settings'" :disabled="busy" @click="submitAccountSettings">保存设置</ZButton>
            </div>
          </div>
        </div>
      </template>
    </ViewportDialog>

    <ViewportDialog v-model="acctDeleteOpen" title="确认从 CPR 删除账号" width="33rem" :close-on-click-modal="!busy">
      <div class="limits-dlg">
        <p class="dlg-lead">将从 CPR 中永久删除以下 <b>{{ acctDeleteTargets.length }}</b> 个账号：</p>
        <div class="acct-del-list">
          <div v-for="a in acctDeleteTargets.slice(0, 8)" :key="a.id" class="acct-del-item">
            <span class="acct-del-name">{{ a.email || a.name }}</span>
            <span class="acct-del-tags">
              <span v-if="a.planType" class="pill sm plan-pill" :class="planTierClass(a.planType)" :style="planStyle(a.planType)">{{ planDisplayName(a.planType) }}</span>
              <span v-if="expiryInfo(a)" class="pill sm" :class="expiryInfo(a)!.days <= 0 ? 'tone-danger' : 'tone-warning'">{{ expiryInfo(a)!.remain }}</span>
            </span>
          </div>
          <div v-if="acctDeleteTargets.length > 8" class="acct-del-more">另 {{ acctDeleteTargets.length - 8 }} 个账号…</div>
        </div>
        <div class="limits-field">
          <label class="limits-label">生命周期归档原因</label>
          <div class="region-presets">
            <button v-for="r in DELETE_REASON_PRESETS" :key="r" type="button" class="region-preset-btn" :class="{ active: acctDeleteReason === r }" @click="acctDeleteReason = r">{{ r }}</button>
          </div>
          <ZInput v-model="acctDeleteReason" placeholder="如：已到期删除 / 封号失效" maxlength="128" aria-label="归档原因" />
        </div>
        <div class="notice tone-warning">
          <TriangleAlert :size="15" aria-hidden="true" />
          <span>此操作会直接从 <b>CPR</b> 删除所选账号（不可恢复）；账号历史产出与智商轨迹会自动沉淀至「生命周期 → 已删除归档」保留。</span>
        </div>
      </div>
      <template #footer>
        <div class="dlg-footer-stack">
          <div v-if="acctDeleteError" class="notice tone-danger" role="alert"><CircleAlert :size="15" aria-hidden="true" /><span>{{ acctDeleteError }}</span></div>
          <div class="dlg-footer-btns">
            <ZButton :disabled="busy" @click="acctDeleteOpen=false">取消</ZButton>
            <ZButton type="danger" :loading="pending==='delete-accounts'" :disabled="busy || !acctDeleteTargets.length" @click="confirmDeleteAccounts">确认删除（{{ acctDeleteTargets.length }}）</ZButton>
          </div>
        </div>
      </template>
    </ViewportDialog>

    <SiwcAccountModal
      v-model="siwcModalOpen"
      :account="siwcModalAccount"
      :siwc-status="siwcStatus"
      @updated="handleSiwcUpdated"
      @notice="notice = $event"
    />

    <ViewportDialog v-model="weightsOpen" title="一键改权重（CPR 调度优先级）" width="36rem" :close-on-click-modal="!busy">
      <div class="limits-dlg">
        <p class="dlg-lead">
          CPR 按权重<b>严格分层优先</b>调度（范围 1–100，数值越大优先级越高，默认 1）。本次作用于
          <b>{{ selectedAccounts.length ? `已选 ${weightsTargetRows.length} 个` : `全部 ${weightsTargetRows.length} 个` }}</b> OpenAI 账户。
        </p>
        <div class="region-presets">
          <button type="button" class="region-preset-btn" @click="applyWeightPreset('team_top')">Team 最高（Team 100 / 其他 1）</button>
          <button type="button" class="region-preset-btn" @click="applyWeightPreset('all_default')">全部恢复默认（1）</button>
          <button type="button" class="region-preset-btn" @click="applyWeightPreset('tiered')">按档位递进（Team 100 / Pro500 50）</button>
        </div>
        <div class="weight-tier-grid">
          <div v-for="item in WEIGHT_TIERS" :key="item.key" class="weight-tier-row">
            <div class="wt-left">
              <span class="pill sm plan-pill" :class="planTierClass(item.key)" :style="planStyle(item.key)">{{ item.label }}</span>
              <span class="wt-cnt tabular">{{ weightsTierCounts[item.key] ?? 0 }} 号</span>
            </div>
            <input v-model.number="weightsDraft.tiers[item.key]" type="number" min="1" max="100" step="1" class="mono wt-input" :aria-label="`${item.label} 权重`">
          </div>
          <div class="weight-tier-row">
            <div class="wt-left">
              <span class="pill sm">其他默认</span>
              <span class="wt-cnt tabular">{{ weightsTierCounts.unknown ?? 0 }} 号</span>
            </div>
            <input v-model.number="weightsDraft.defaultWeight" type="number" min="1" max="100" step="1" class="mono wt-input" aria-label="其他套餐默认权重">
          </div>
        </div>
        <p class="help tabular">
          预计修改 <b>{{ weightsPreviewDiff.change }}</b> 个账户（<b>{{ weightsPreviewDiff.same }}</b> 个已符合目标权重自动跳过）。保存后此规则会记住供下次一键应用。
        </p>
      </div>
      <template #footer>
        <div class="dlg-footer-stack">
          <div v-if="weightsError" class="notice tone-danger" role="alert"><CircleAlert :size="15" aria-hidden="true" /><span>{{ weightsError }}</span></div>
          <div class="dlg-footer-btns">
            <ZButton :disabled="busy" @click="weightsOpen=false">取消</ZButton>
            <ZButton type="primary" :loading="pending==='apply-weights'" :disabled="busy || !weightsTargetRows.length" @click="submitWeights(false)">
              保存规则并应用{{ weightsPreviewDiff.change ? `（更新 ${weightsPreviewDiff.change} 个）` : '' }}
            </ZButton>
          </div>
        </div>
      </template>
    </ViewportDialog>

    <ViewportDialog v-model="fastModeOpen" title="Fast / Ultrafast 加速策略（按套餐 / 单号）" width="38rem" :close-on-click-modal="!busy">
      <div class="limits-dlg">
        <div class="action-row">
          <ZSwitch v-model="fastModeDraft.enabled" label="开启自动 Fast / Ultrafast 加速" />
          <span class="pill sm" :class="fastModeDraft.enabled ? 'tone-success' : 'tone-neutral'">{{ fastModeDraft.enabled ? '开启后立即生效' : '未开启' }}</span>
        </div>
        <p class="dlg-lead">
          在 CPR 选定上游账号后自动改写 OpenAI 请求体 <code>service_tier</code>，<b>所有下游用户照常走「正常」分组，无需修改任何 Key 分组权限</b>。未命中的套餐（如 Plus / Pro）原样透传不加加速。
        </p>
        <div class="region-presets">
          <button type="button" class="region-preset-btn" @click="applyFastModeModalPreset('team_fast_strict')">仅 Team 开 Fast + 其他禁 Fast（推荐）</button>
          <button type="button" class="region-preset-btn" @click="applyFastModeModalPreset('team_fast')">仅 Team 开 Fast</button>
          <button type="button" class="region-preset-btn" @click="applyFastModeModalPreset('team_ultrafast')">仅 Team 开 Ultrafast</button>
          <button type="button" class="region-preset-btn" @click="applyFastModeModalPreset('all_default')">全部关闭</button>
        </div>
        <div class="weight-tier-grid">
          <div v-for="item in WEIGHT_TIERS" :key="item.key" class="weight-tier-row">
            <div class="wt-left">
              <span class="pill sm plan-pill" :class="planTierClass(item.key)" :style="planStyle(item.key)">{{ item.label }}</span>
              <span class="wt-cnt tabular">{{ fastModeAllTierCounts[item.key] ?? 0 }} 号</span>
            </div>
            <ZSelect v-model="fastModeDraft.tiers[item.key]" class="fm-select" :disabled="!fastModeDraft.enabled" :options="FAST_MODE_OPTIONS" :aria-label="`${item.label} Fast 模式`" />
          </div>
          <div class="weight-tier-row">
            <div class="wt-left">
              <span class="pill sm">其他默认</span>
              <span class="wt-cnt tabular">{{ fastModeAllTierCounts.unknown ?? 0 }} 号</span>
            </div>
            <ZSelect v-model="fastModeDraft.defaultMode" class="fm-select" :disabled="!fastModeDraft.enabled" :options="FAST_MODE_OPTIONS" aria-label="其他套餐默认 Fast 模式" />
          </div>
        </div>
        <p class="help tabular">
          <template v-if="fastModeDraft.enabled">
            生效预览：<b>{{ fastModeDraftPreview.fast }}</b> 个 Fast、<b>{{ fastModeDraftPreview.ultrafast }}</b> 个 Ultrafast<template v-if="fastModeDraftPreview.disabled">、<b>{{ fastModeDraftPreview.disabled }}</b> 个禁用</template><template v-if="Object.keys(fastModeDraft.accounts ?? {}).length">（含 {{ Object.keys(fastModeDraft.accounts ?? {}).length }} 个单号覆盖）</template>。
            也可点击任意账号行的「设置」单独覆盖某一个号。
          </template>
          <template v-else>开启上方开关并保存后生效。</template>
        </p>

        <div class="fp-box">
          <div class="fp-head">
            <b>免费 Fast 1x 计费（CPR 模型定价）</b>
            <span
              v-if="fastPricingStatus"
              class="pill sm tabular"
              :class="fastPricingStatus.totalFastModels > 0 && fastPricingStatus.fast1xModels >= fastPricingStatus.totalFastModels ? 'tone-success' : 'tone-warning'"
            >
              <template v-if="fastPricingStatus.totalFastModels > 0 && fastPricingStatus.fast1xModels >= fastPricingStatus.totalFastModels">
                已全部 1x（{{ fastPricingStatus.fast1xModels }}/{{ fastPricingStatus.totalFastModels }} 模型）
              </template>
              <template v-else>
                当前 1x：{{ fastPricingStatus.fast1xModels }}/{{ fastPricingStatus.totalFastModels }} 模型（其余按双倍计费）
              </template>
            </span>
            <span v-else class="pill sm tone-neutral">{{ fastPricingBusy === 'status' ? '读取定价中…' : '未读取' }}</span>
          </div>
          <div class="fp-actions">
            <ZButton size="small" type="primary" variant="plain" :loading="fastPricingBusy === 'apply_1x'" :disabled="!!fastPricingBusy || busy" @click="runFastPricingAction('apply_1x')">
              一键将 Fast 设为 1x 标准价
            </ZButton>
            <ZButton size="small" :loading="fastPricingBusy === 'restore'" :disabled="!!fastPricingBusy || busy || !fastPricingStatus?.fastOverriddenModels" @click="runFastPricingAction('restore')">
              恢复官方 Fast 价格
            </ZButton>
            <ZCheckbox v-model="fastPricingIncludeUltra" :disabled="!!fastPricingBusy" label="同时含 Ultrafast" />
          </div>
          <p v-if="fastPricingNote" class="fp-note">{{ fastPricingNote }}</p>
          <p class="help">
            将 CPR 中所有 OpenAI 模型的 <code>fast / long_fast</code> 档位单价同步为 <code>standard / long_standard</code>：发往上游仍是 <code>priority</code> 真实加速，但 CPR 计费账本、下游扣费及哨兵已用金额均按 <b>1 倍标准价</b> 算（保留其他自定义单价与倍率）。CPR 定价覆盖按模型全局生效，建议配合上方「仅 Team 开 Fast + 其他禁 Fast」使用。
          </p>
        </div>
      </div>
      <template #footer>
        <div class="dlg-footer-stack">
          <div v-if="fastModeError" class="notice tone-danger" role="alert"><CircleAlert :size="15" aria-hidden="true" /><span>{{ fastModeError }}</span></div>
          <div class="dlg-footer-btns">
            <ZButton :disabled="busy" @click="fastModeOpen=false">取消</ZButton>
            <ZButton type="primary" :loading="pending==='save-fast-mode'" :disabled="busy || !config" @click="submitFastModeDialog">
              保存并立即生效
            </ZButton>
          </div>
        </div>
      </template>
    </ViewportDialog>

    <ViewportDialog v-model="moveOpen" :title="pendingMove?.single ? '确认移回原分组' : '确认批量移组'" width="32rem" :close-on-click-modal="!busy">
      <div v-if="pendingMove" class="dlg">
        <template v-if="pendingMove.group === 'original'">
          <p class="dlg-lead">将 <b>{{ pendingMove.rows.length }}</b> 个账户移回以下原分组。</p>
          <dl class="original-targets">
            <div v-for="a in pendingMove.rows" :key="a.id">
              <dt>{{ a.email || a.name }}</dt><dd>{{ originalName(a.originalGroupIds!) }}</dd>
            </div>
          </dl>
        </template>
        <template v-else>
          <p class="dlg-lead">将已选的 <b>{{ pendingMove.rows.length }}</b> 个账户移入「<b>{{ groupNames(pendingMove.target) }}</b>」。</p>
          <div class="dlg-accounts">
            <span v-for="a in pendingMove.rows.slice(0, 6)" :key="a.id" class="pill group-pill">{{ a.email || a.name }}</span>
            <span v-if="pendingMove.rows.length > 6" class="pill tone-neutral">另 {{ pendingMove.rows.length - 6 }} 个</span>
          </div>
        </template>
        <p v-if="pendingMove.missing" class="help text-danger">另有 {{ pendingMove.missing }} 个账户无历史原分组信息，将跳过。</p>
        <p v-if="pendingMove.skipped > pendingMove.missing" class="help">另有 {{ pendingMove.skipped - pendingMove.missing }} 个账户已在目标分组或暂不可移组，将跳过。</p>
        <div class="notice tone-warning"><TriangleAlert :size="15" /><span>目标分组将替换账户的全部当前分组，调度状态保持不变。</span></div>
      </div>
      <template #footer><ZButton :disabled="busy" @click="moveOpen=false">取消</ZButton><ZButton type="primary" :loading="pending==='move-selected'" :disabled="busy" @click="moveSelected">确认移组</ZButton></template>
    </ViewportDialog>

    <ViewportDialog v-model="confirmOpen" :title="confirmMode === 'prompt' ? '自定义提示词直测' : '开始账户检测'" :width="confirmMode === 'prompt' ? '44rem' : '34rem'" :close-on-click-modal="!busy && !promptRunning">
      <div class="dlg">
        <div class="nav-tabs pt-mode-tabs" role="tablist" aria-label="检测模式" :style="{ '--tab-count': 2, '--tab-index': confirmMode === 'standard' ? 0 : 1 }">
          <span class="nav-thumb" aria-hidden="true" />
          <button type="button" role="tab" class="nav-tab" :class="{ active: confirmMode === 'standard' }" :aria-selected="confirmMode === 'standard'" :disabled="promptRunning" @click="confirmMode = 'standard'">常规检测</button>
          <button type="button" role="tab" class="nav-tab" :class="{ active: confirmMode === 'prompt' }" :aria-selected="confirmMode === 'prompt'" :disabled="busy" @click="confirmMode = 'prompt'">自定义提示词直测</button>
        </div>

        <template v-if="confirmMode === 'standard'">
          <div class="dlg-summary">
            <div class="dlg-count"><b class="tabular">{{ confirmIds.length }}</b><span>个账户</span></div>
            <dl class="dlg-facts">
              <div><dt>请求模型</dt><dd class="mono">{{ config ? checkModels(config) : '—' }}</dd></div>
              <div><dt>计量 Key</dt><dd>{{ keyName }}</dd></div>
            </dl>
          </div>
          <div v-if="confirmAccounts.length" class="dlg-accounts"><span v-for="(name,i) in confirmAccounts.slice(0,6)" :key="i" class="pill group-pill">{{ name }}</span><span v-if="confirmAccounts.length > 6" class="pill tone-neutral">另 {{ confirmAccounts.length - 6 }} 个</span></div>
          <ul class="dlg-notes"><li>检测顺序 · {{ methodNames(config) }}</li><li v-if="config?.confirmationMethod">疑似降智时追加复检 · {{ detectionMethodLabels[config.confirmationMethod] }}</li><li>提交后立即请求执行，离开页面后后台会继续处理排队任务。</li></ul>
          <div v-if="config?.moveBeforeDetection" class="notice tone-warning"><TriangleAlert :size="15" /><span>检测前将移入 {{ groupName(config.pendingGroupId) }}，替换原有分组。{{ config.autoRestore ? '明确未降智后移回 ' + restoreLabel(config) + '。' : '未启用自动移回。' }}</span></div>
          <div v-if="config?.autoDisable" class="notice tone-warning"><TriangleAlert :size="15" aria-hidden="true" /><span>已开启：确认降智后自动关闭该账户调度。</span></div>
          <div v-if="config?.autoMoveGroup" class="notice tone-warning"><TriangleAlert :size="15" aria-hidden="true" /><span>已开启：确认降智后移入 {{ allGroups.find(g=>g.id===config?.targetGroupId)?.name || config?.targetGroupId }}，替换原有分组。</span></div>
          <div v-if="muteTouched" class="notice tone-info" role="status"><CircleCheck :size="15" aria-hidden="true" /><span v-if="config?.skipDetectConfirm">已设为不再弹出，以后点击检测会直接加入队列。如需再次开启，请前往「参数配置 → 触发方式 → 手动触发」，打开「手动检测前弹出确认窗口」并保存。</span><span v-else>已恢复，检测前会继续弹出此窗口。</span></div>
          <div v-if="error" class="notice tone-danger"><CircleAlert :size="15" aria-hidden="true" /><span>{{ error }}</span></div>
        </template>

        <template v-else>
          <div class="pt-targets">
            <span class="pt-targets-label">测试账户（{{ Math.min(confirmIds.length, 10) }}）</span>
            <div class="dlg-accounts">
              <span v-for="(name,i) in confirmAccounts.slice(0,6)" :key="i" class="pill group-pill">{{ name }}</span>
              <span v-if="confirmAccounts.length > 6" class="pill tone-neutral">另 {{ Math.min(confirmAccounts.length, 10) - 6 }} 个</span>
            </div>
            <span v-if="confirmIds.length > 10" class="pt-limit-tip">即时直测单次最多同时测前 10 个账户</span>
          </div>

          <div class="pt-params">
            <label class="pt-field">
              <span>请求模型</span>
              <ZInput v-model="promptModel" list="pt-model-datalist" :disabled="promptRunning" placeholder="默认跟随检测模型（如 gpt-6.3-astra）" />
              <datalist id="pt-model-datalist">
                <option v-for="m in promptModels" :key="m" :value="m" />
              </datalist>
            </label>
            <label class="pt-field">
              <span>推理深度</span>
              <ZSelect v-model="promptReasoning" :options="promptReasoningOptions" :disabled="promptRunning" />
            </label>
            <label class="pt-field pt-field-sm">
              <span>最大输出 Token</span>
              <ZInput v-model="promptMaxTokens" type="number" :disabled="promptRunning" placeholder="1024" />
            </label>
          </div>

          <div class="pt-field">
            <div class="pt-label-row">
              <span>提示词（User Prompt）</span>
              <button type="button" class="link-mini" @click="promptShowSystem = !promptShowSystem">{{ promptShowSystem ? '收起 System 提示词' : '+ 附加 System 提示词' }}</button>
            </div>
            <textarea
              v-model="promptText"
              class="pt-textarea"
              rows="3"
              :disabled="promptRunning"
              placeholder="输入要直接发给所选账户的提示词…（Ctrl / Cmd + Enter 立即发送）"
              @keydown.ctrl.enter.prevent="runPromptTest"
              @keydown.meta.enter.prevent="runPromptTest"
            />
          </div>

          <div v-if="promptShowSystem" class="pt-field">
            <span>System 提示词（instructions，可选）</span>
            <textarea
              v-model="promptSystem"
              class="pt-textarea sm"
              rows="2"
              :disabled="promptRunning"
              placeholder="可选，例如：Answer concisely."
            />
          </div>

          <p class="pt-hint">直测将使用计量 Key（{{ keyName }}）直接向所选账户发请求并当场返回正文与报错；不加入检测队列、不修改健康状态、不触发降智移组或改名。</p>

          <div v-if="promptError" class="notice tone-danger" role="alert"><CircleAlert :size="15" aria-hidden="true" /><span>{{ promptError }}</span></div>

          <div v-if="promptRunning" class="pt-loading" role="status">
            <LoaderCircle :size="16" class="spin" aria-hidden="true" />
            <span>正在向 {{ Math.min(confirmIds.length, 10) }} 个账户发送请求并等待返回…</span>
          </div>

          <div v-if="promptResults.length" class="pt-results">
            <article v-for="(r, idx) in promptResults" :key="r.accountId + ':' + idx" class="pt-card" :class="r.ok ? 'is-ok' : 'is-fail'">
              <header class="pt-card-head">
                <b class="pt-acct" :title="promptAccountLabel(r.accountId)">{{ promptAccountLabel(r.accountId) }}</b>
                <span class="pill sm" :class="r.ok ? (r.partial ? 'tone-warning' : 'tone-success') : 'tone-danger'">
                  {{ r.ok ? (r.partial ? '已截断' : `HTTP ${r.status ?? 200}`) : (r.status ? `失败 HTTP ${r.status}` : '请求失败') }}
                </span>
                <span class="pt-meta tabular">{{ r.elapsedMs < 1000 ? `${r.elapsedMs}ms` : `${(r.elapsedMs / 1000).toFixed(2)}s` }}</span>
                <span v-if="r.upstreamModel" class="mini-tag mono">{{ r.upstreamModel }}</span>
                <span v-if="r.usage" class="pt-meta tabular">入 {{ r.usage.inputTokens }} · 出 {{ r.usage.outputTokens }}<template v-if="r.usage.reasoningTokens">（思 {{ r.usage.reasoningTokens }}）</template></span>
                <button
                  v-if="r.text || r.rawError || r.error"
                  type="button"
                  class="pt-copy-btn"
                  @click="copyPromptVal(`res-${idx}`, r.text || r.rawError || r.error || '')"
                >
                  <Check v-if="promptCopied === `res-${idx}`" :size="11" />
                  <Copy v-else :size="11" />
                  <span>{{ promptCopied === `res-${idx}` ? '已复制' : '复制' }}</span>
                </button>
              </header>

              <details v-if="r.reasoning" class="pt-reasoning">
                <summary>查看思考过程（{{ r.reasoning.length }} 字）</summary>
                <pre class="pt-pre sm">{{ r.reasoning }}</pre>
              </details>

              <pre v-if="r.text" class="pt-pre">{{ r.text }}</pre>
              <div v-if="r.error" class="pt-err-msg">{{ r.error }}</div>
              <details v-if="r.rawError" class="pt-raw-err" :open="!r.text">
                <summary>查看上游原始报错</summary>
                <pre class="pt-pre sm mono">{{ formatPromptRawError(r.rawError) }}</pre>
              </details>
            </article>
          </div>
        </template>
      </div>
      <template #footer>
        <template v-if="confirmMode === 'standard'">
          <ZButton class="dlg-mute" :loading="pending==='mute-confirm'" :disabled="busy" @click="toggleConfirm">{{ config?.skipDetectConfirm ? '恢复弹出' : '不再弹出' }}</ZButton>
          <ZButton :disabled="busy" @click="confirmOpen=false">取消</ZButton>
          <ZButton type="primary" :loading="pending==='submit'" :disabled="busy" @click="submit">加入检测队列</ZButton>
        </template>
        <template v-else>
          <ZButton v-if="promptResults.length" class="dlg-mute" :disabled="promptRunning" @click="promptResults=[]">清空结果</ZButton>
          <ZButton :disabled="promptRunning" @click="confirmOpen=false">关闭</ZButton>
          <ZButton type="primary" :loading="promptRunning" :disabled="promptRunning || !promptText.trim()" @click="runPromptTest">
            <template #icon><Send :size="14" /></template>{{ promptResults.length ? '再次测试' : '立即测试' }}
          </ZButton>
        </template>
      </template>
    </ViewportDialog>

    <ViewportDialog v-model="deleteOpen" title="删除检测历史" width="32rem" :close-on-click-modal="!busy">
      <div class="dlg">
        <div class="dlg-lead">确定删除已选的 <b class="tabular">{{ deleteIds.length }}</b> 条检测记录？</div>
        <ul class="dlg-notes"><li>只删除历史与报告，不会恢复已停用账户，也不会改变账户分组或调度状态。</li><li>正在执行或等待关闭调度、移组的记录不会被删除。</li></ul>
      </div>
      <template #footer><ZButton :disabled="busy" @click="deleteOpen=false">取消</ZButton><ZButton type="danger" :loading="pending==='delete-selected'" :disabled="busy" @click="removeSelected">删除 {{ deleteIds.length }} 条</ZButton></template>
    </ViewportDialog>

    <ViewportDialog v-model="reportOpen" title="检测报告" width="60rem">
      <div v-if="report" class="rpt">
        <section class="rpt-summary">
          <div class="rpt-who">
            <span class="avatar" aria-hidden="true">{{ (report.accountName || '?').slice(0,1).toUpperCase() }}</span>
            <div class="rpt-who-text">
              <b>{{ report.accountName }}</b>
              <span class="rpt-who-meta"><span class="src-pill" :class="`src-${report.source || 'manual'}`">{{ sourceLabel(report.source, report.trigger?.code, report.plan?.name) }}</span><span class="mono" :title="report.id">{{ report.accountId }}</span></span>
            </div>
            <ZButton size="small" :disabled="busy" :loading="pending===`report:${report.id}`" @click="openReport(report.id)"><template #icon><RefreshCw :size="14" /></template>刷新报告</ZButton>
          </div>
          <div class="rpt-verdict" :class="`tone-${verdictTone(shownVerdict(report))}`">
            <div class="rpt-verdict-main">
              <span class="rpt-caption">检测结论</span>
              <span class="pill dot lg" :class="[`tone-${verdictTone(shownVerdict(report))}`, { pulse: isActive(report.status) }]">{{ verdict(shownVerdict(report)) }}</span>
            </div>
            <div v-if="reportTop" class="rpt-metric">
              <span class="rpt-caption">最高候选</span>
              <strong class="mono" :class="{ 'text-danger': reportDegraded.has(reportTop.model) }">{{ reportTop.label }}</strong>
            </div>
            <div v-if="reportTop" class="rpt-metric">
              <span class="rpt-caption">置信度</span>
              <strong class="tabular" :title="reportTop.probability == null ? '每轮少于 3 个有效回答，lm-detector 只给排名' : '参考库内封闭集合校准概率'">{{ reportTop.probability == null ? '仅排名' : percent(reportTop.probability) }}</strong>
            </div>
            <div v-if="detailText(report)" class="rpt-status" :class="detailClass(report)" role="status" aria-live="polite">{{ detailText(report) }}</div>
          </div>
          <dl class="rpt-facts">
            <div><dt>请求模型</dt><dd class="mono request-models">{{ checkModels(report.config) }}</dd></div>
            <div><dt>检测顺序</dt><dd>{{ methodNames(report.config) }}</dd></div>
            <div v-if="report.config.confirmationMethod"><dt>确认复检</dt><dd>{{ detectionMethodLabels[report.config.confirmationMethod] }}</dd></div>
            <div v-if="report.triggerGroupVerified"><dt>检测前已移入</dt><dd>{{ groupName(report.config.pendingGroupId) }}</dd></div>
            <div v-if="report.verdict==='no_match' && report.groupState==='moved'"><dt>已移回</dt><dd>{{ restoreLabel(report.config, report.originalGroupIds) }}</dd></div>
            <div><dt>检测轮次</dt><dd class="tabular">{{ report.rounds.length }} 轮</dd></div>
            <div><dt>采样尝试</dt><dd class="tabular">{{ report.attempts.length }} 次</dd></div>
            <div v-if="usesDetectionMethod(report.config, 'fingerprint')"><dt>指纹库</dt><dd class="mono" :title="report.bankHash ?? undefined">{{ report.bankCommit?.slice(0,12) || '—' }}</dd></div>
            <div><dt>{{ report.finishedAt ? '完成时间' : '创建时间' }}</dt><dd class="tabular" :title="date(report.finishedAt || report.createdAt)">{{ when(report.finishedAt || report.createdAt) }}</dd></div>
          </dl>
        </section>

        <TriggerDetails v-if="report.trigger" :trigger="report.trigger" :source="report.source" :when="when(report.trigger.observedAt)" />

        <div v-if="report.disableState==='failed'" class="notice tone-danger rpt-action"><CircleAlert :size="16" aria-hidden="true" /><span>关闭调度操作失败：{{ report.disableError || '请检查宿主状态' }}</span><ZButton size="small" :disabled="busy" :loading="pending==='retry-disable'" @click="retryDisable(report.id)"><template #icon><RotateCcw :size="13" /></template>重试关闭调度</ZButton></div>
        <div v-if="report.groupState==='failed'" class="notice tone-danger rpt-action"><CircleAlert :size="16" aria-hidden="true" /><span>移组操作失败：{{ report.groupError || '请检查宿主状态' }}</span><ZButton size="small" :disabled="busy" :loading="pending==='retry-group'" @click="retryGroup(report.id)"><template #icon><RotateCcw :size="13" /></template>重试移入分组</ZButton></div>

        <section class="rpt-section">
          <dl v-if="report.methodResults?.length" class="rpt-kv">
            <div v-for="(result, i) in report.methodResults" :key="i">
              <dt>{{ result.confirmation ? '复检 · ' : '' }}{{ detectionMethodLabels[result.method] }}</dt>
              <dd>{{ result.message }}</dd>
            </div>
          </dl>
          <div class="rpt-section-head">
            <h3>{{ roundMethod === 'probe' ? '题库逐题判定' : roundMethod === 'audio' ? '音频检测依据' : roundMethod === 'top_p' ? '上游 top_p' : currentRound && !currentRound.score ? '旧版检测记录' : rankingOnly ? '模型排名' : '模型概率' }}</h3>
            <span v-if="currentRound?.score" class="rpt-families"><span v-for="f in currentRound.score.families" :key="f.family" class="pill tone-neutral">{{ f.display_name }} <b class="tabular">{{ percent(f.probability) }}</b></span></span>
            <ZSelect v-if="report.rounds.length" v-model="roundIndex" class="rpt-round" :options="report.rounds.map((r,i)=>({value:i,label:`第${r.number}轮 · ${r.confirmation ? '复检 ' : ''}${r.method ? detectionMethodLabels[r.method] + ' · ' : ''}${r.verdict === 'degraded' ? '命中降智信号' : verdict(r.verdict)} · ${date(r.finishedAt)}`}))" aria-label="报告轮次" />
          </div>
          <template v-if="currentRound?.score">
            <div class="prob-list">
              <div v-for="(r,i) in shownResults" :key="r.model" class="prob-row" :class="{ top: i===0, degraded: reportDegraded.has(r.model) }">
                <span class="prob-name"><span class="mono" :title="r.model">{{ r.label }}</span><span v-if="reportDegraded.has(r.model)" class="pill sm tone-danger">降智模型</span></span>
                <span class="prob-bar" aria-hidden="true"><i :style="{ width: `${barWidth(r)}%` }" /><s v-if="reportDegraded.has(r.model) && thresholdShown && !rankingOnly" :style="{ left: `${report.config.degradedPercent}%` }" /></span>
                <b class="prob-value tabular">{{ r.probability != null ? percent(r.probability) : (r.score ?? 0).toFixed(2) }}</b>
              </div>
            </div>
            <div class="prob-foot">
              <span class="help">标红为配置的降智模型<template v-if="rankingOnly">；本轮少于 3 个有效回答，显示 lm-detector 排名分（{{ currentRound.score.reason || '无校准置信度' }}）</template><template v-else-if="thresholdShown">，竖线为降智判定阈值 {{ report.config.degradedPercent }}%</template>。</span>
              <button v-if="hiddenModels > 0" type="button" class="link-button" :aria-expanded="showAllModels" @click="showAllModels=!showAllModels">{{ showAllModels ? '收起' : `显示全部 ${sortedResults.length} 个模型` }}</button>
            </div>
          </template>
          <div v-else-if="currentRound?.probeResults?.length" class="probe-report-list">
            <div v-for="(item, idx) in currentRound.probeResults" :key="`${item.caseId}-${idx}`" class="probe-report-row">
              <div class="probe-report-head">
                <strong>{{ item.caseName }}</strong>
                <span class="pill sm" :class="item.role === 'verdict' ? 'tone-primary' : 'tone-neutral'">{{ item.role === 'verdict' ? '判定题' : '观察题' }}</span>
                <span class="pill sm dot" :class="item.error ? 'tone-warning' : item.passed ? 'tone-success' : 'tone-danger'">{{ item.error ? '请求失败' : item.passed ? '通过' : '答错' }}</span>
                <span class="probe-report-meta mono">{{ item.model }} · {{ (item.elapsedMs / 1000).toFixed(1) }}s</span>
              </div>
              <p class="probe-report-preview">{{ item.error || item.answerPreview || '（无正文输出）' }}</p>
            </div>
          </div>
          <div v-else-if="currentRound?.audio" class="rpt-empty">{{ audioLabels[currentRound.audio] }}</div>
          <div v-else-if="roundMethod === 'top_p' && currentRound" class="rpt-empty">{{ currentRound.topP == null ? '上游未返回有效的 top_p 数值' : `top_p = ${currentRound.topP === 1 ? '1.0' : currentRound.topP}` }}</div>
          <div v-else-if="currentRound" class="rpt-empty">此轮没有模型指纹评分，请重新检测以获取当前结果。</div>
          <div v-else class="rpt-empty">尚无完整轮次结果。</div>
        </section>

        <div class="rpt-folds">
          <details class="rpt-fold">
            <summary><ChevronRight :size="15" class="fold-caret" aria-hidden="true" /><ScrollText :size="15" aria-hidden="true" /><span>配置快照与版本</span><span class="fold-meta mono">{{ report.bankCommit?.slice(0,7) }}</span></summary>
            <div class="fold-body">
              <dl class="rpt-kv grid">
                <div v-for="[k,v] in snapshot" :key="k"><dt>{{ k }}</dt><dd :class="{ mono: /模型|提交/.test(k) }">{{ v }}</dd></div>
              </dl>
              <details class="rpt-json disclosure"><summary>原始 JSON</summary><pre>{{ JSON.stringify({plan:report.plan,config:report.config,bankHash:report.bankHash,bankCommit:report.bankCommit,engineCommit:report.engineCommit},null,2) }}</pre></details>
            </div>
          </details>
          <details class="rpt-fold" :open="report.status === 'failed'">
            <summary><ChevronRight :size="15" class="fold-caret" aria-hidden="true" /><ListChecks :size="15" aria-hidden="true" /><span>请求记录（{{ report.attempts.length }}）</span><span v-if="report.attempts.some(a=>a.error)" class="fold-meta text-danger">失败 {{ report.attempts.filter(a=>a.error).length }} 次</span></summary>
            <ol class="attempt-list fold-body">
              <li v-for="(a,i) in report.attempts" :key="i" class="attempt" :class="{ failed: !!a.error }">
                <span class="attempt-icon"><CircleAlert v-if="a.error" :size="15" /><CircleCheck v-else :size="15" /></span>
                <div class="attempt-main">
                  <div class="attempt-line"><span class="attempt-result">{{ a.error || (a.diagnostics?.method === 'top_p' ? '已读取上游响应' : a.diagnostics?.audio ? audioLabels[a.diagnostics.audio] : report.config.reasoningEffort === 'disabled' ? '旧版请求记录' : a.diagnostics?.partial ? '已接纳部分结果（样本校验通过）' : '有效样本') }}</span><time class="tabular">{{ date(a.at) }}</time></div>
                  <div v-if="a.diagnostics?.method" class="attempt-meta"><span>{{ detectionMethodLabels[a.diagnostics.method] }}</span><span v-if="a.diagnostics.topP != null">top_p = {{ a.diagnostics.topP === 1 ? '1.0' : a.diagnostics.topP }}</span></div>
                  <div v-if="a.diagnostics?.failure" class="attempt-meta">
                    <span v-if="a.diagnostics.failure.classification">失败分类 · <code>{{ a.diagnostics.failure.classification }}</code></span>
                    <span v-if="a.diagnostics.failure.code">错误码 · <code>{{ a.diagnostics.failure.code }}</code></span>
                    <span v-if="a.diagnostics.failure.httpStatus != null">HTTP · {{ a.diagnostics.failure.httpStatus }}</span>
                    <span v-if="a.diagnostics.failure.retryAfterMs != null">上游重试等待 · {{ retryWait(a.diagnostics.failure.retryAfterMs) }}</span>
                  </div>
                  <div class="attempt-meta"><code class="mono selectable">{{ a.requestId || '未取得请求ID' }}</code><span v-if="a.diagnostics">{{ diagText(a.diagnostics) }}</span></div>
                </div>
              </li>
            </ol>
          </details>
        </div>
      </div>
    </ViewportDialog>
  </main>
</template>
