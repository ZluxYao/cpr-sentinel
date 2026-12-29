<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { ChevronDown, RefreshCw } from '@lucide/vue'
import { api } from '../api'
import type { Account, AccountHealthView, Config, Job, NormalConcurrencyResponse, TodayUsageBucket, TodayUsageMode, TodayUsageSummary } from '../types'

const props = defineProps<{
  accounts: Account[]
  healthAccounts: Record<string, AccountHealthView>
  latestJobs: Map<string, Job>
  config?: Config
  now: number
  savingDefaultUsageMode?: boolean
}>()

const emit = defineEmits<{
  filter: [payload: { plan?: string; result?: string }]
  setDefaultUsageMode: [mode: TodayUsageMode]
}>()

type PopKey = 'paid' | 'normal.plus' | 'normal.pro' | 'degraded.plus' | 'degraded.pro' | 'concurrency' | 'todayUsage'
const openKey = ref<PopKey | null>(null)
const stripEl = ref<HTMLElement>()
const popEl = ref<HTMLElement>()
let activeAnchorEl: HTMLElement | null = null
const popPos = ref<{ left: number; top: number }>({ left: 0, top: 38 })
const hoverTip = ref<{ title: string; detail: string; left: number; top: number } | null>(null)
const modelConcLoading = ref(false)
const modelConcError = ref('')
const modelConcData = ref<NormalConcurrencyResponse | null>(null)
const modelSearch = ref('')
const usageModelSearch = ref('')
const todayUsage = ref<TodayUsageSummary | null>(null)
const todayUsageLoading = ref(false)
const todayUsageError = ref('')
let todayTimer: ReturnType<typeof setInterval> | null = null

const savedDefaultUsageMode = computed<TodayUsageMode>(() => {
  const m = props.config?.quotaEstimate?.todayUsageMode
  return m === 'all' || m === 'test' || m === 'real' ? m : 'real'
})
const usageMode = ref<TodayUsageMode>(savedDefaultUsageMode.value)
const usageModeTouched = ref(false)
watch(savedDefaultUsageMode, (next) => {
  if (!usageModeTouched.value) usageMode.value = next
})

const USAGE_MODE_LABELS: Record<TodayUsageMode, { pill: string; short: string; full: string }> = {
  real: { pill: '今日真实', short: '真实', full: '真实用量（已排除测试）' },
  all: { pill: '今日全部', short: '全部', full: '全部用量（含测试）' },
  test: { pill: '今日测试', short: '测试', full: '测试用量（检测计量 Key）' },
}

function selectUsageMode(mode: TodayUsageMode) {
  usageMode.value = mode
  usageModeTouched.value = true
}

function bucketFor(mode: TodayUsageMode): TodayUsageBucket | null {
  const u = todayUsage.value
  if (!u) return null
  if (mode === 'real') return u.real ?? u
  if (mode === 'test') return u.test ?? null
  return u.all ?? u
}

const activeUsage = computed<TodayUsageBucket | null>(() => bucketFor(usageMode.value))
const testUsageBucket = computed<TodayUsageBucket | null>(() => bucketFor('test'))

const usagePillTone = computed(() => (usageMode.value === 'test' ? 'tone-amber' : 'tone-info'))

function fmtCompactTok(n: number): string {
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2)}B`
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`
  return String(n)
}

function fmtCompactCount(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`
  if (n >= 10_000) return `${(n / 1_000).toFixed(1)}K`
  return n.toLocaleString('en-US')
}

function fmtUsdExact(v: number): string {
  if (!Number.isFinite(v) || v <= 0) return '$0.00'
  if (v >= 1000) return `$${v.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`
  if (v >= 1) return `$${v.toFixed(2)}`
  if (v >= 0.01) return `$${v.toFixed(2)}`
  return `$${v.toFixed(4)}`
}

async function loadTodayUsage(refresh = false) {
  if (todayUsageLoading.value) return
  todayUsageLoading.value = true
  todayUsageError.value = ''
  try {
    todayUsage.value = await api.todayUsage(refresh)
  } catch (e) {
    todayUsageError.value = (e as Error).message || '加载今日使用量失败'
  } finally {
    todayUsageLoading.value = false
  }
}

const filteredUsageModels = computed(() => {
  const list = activeUsage.value?.models ?? []
  const kw = usageModelSearch.value.trim().toLowerCase()
  if (!kw) return list
  return list.filter(m => m.model.toLowerCase().includes(kw))
})

const todaySuccessRate = computed(() => {
  const u = activeUsage.value
  if (!u || !u.requests) return null
  return Math.round((u.succeeded / u.requests) * 1000) / 10
})

const todayUpdatedText = computed(() => {
  const ts = todayUsage.value?.updatedAt
  if (!ts) return ''
  return new Date(ts).toLocaleTimeString('zh-CN', { hour12: false, hour: '2-digit', minute: '2-digit', second: '2-digit' })
})

const cacheRateTone = computed(() => {
  const r = activeUsage.value?.cacheHitRate
  if (r == null) return ''
  if (r >= 60) return 'tone-green'
  if (r >= 30) return 'tone-info'
  return ''
})

function updatePopoverPos(anchor: HTMLElement | null, key: PopKey | null) {
  if (!anchor || !stripEl.value || !key) return
  const stripRect = stripEl.value.getBoundingClientRect()
  const anchorRect = anchor.getBoundingClientRect()
  const estWidth = popEl.value?.offsetWidth || (key === 'concurrency' || key === 'todayUsage' ? 468 : 380)
  const maxWidth = Math.min(estWidth, Math.max(240, stripRect.width))
  const desiredLeft = anchorRect.left - stripRect.left
  const clampedLeft = Math.max(0, Math.min(desiredLeft, Math.max(0, stripRect.width - maxWidth)))
  const top = Math.max(0, Math.round(anchorRect.bottom - stripRect.top + 6))
  popPos.value = { left: Math.round(clampedLeft), top }
}

function showHoverTip(e: MouseEvent | FocusEvent, title: string, detail: string) {
  if (openKey.value || !stripEl.value) return
  const target = e.currentTarget as HTMLElement | null
  if (!target) return
  const stripRect = stripEl.value.getBoundingClientRect()
  const rect = target.getBoundingClientRect()
  const tipWidth = Math.min(340, Math.max(220, stripRect.width))
  const desiredLeft = rect.left - stripRect.left
  const left = Math.max(0, Math.min(desiredLeft, Math.max(0, stripRect.width - tipWidth)))
  const top = Math.max(0, Math.round(rect.bottom - stripRect.top + 6))
  hoverTip.value = { title, detail, left: Math.round(left), top }
}

function hideHoverTip() {
  hoverTip.value = null
}

const TIER_ORDER = ['pro500', 'pro200', 'pro100', 'pro', 'plus', 'team', 'go'] as const
const TIER_LABELS: Record<string, string> = {
  pro500: 'Pro 500',
  pro200: 'Pro 200',
  pro100: 'Pro 100',
  pro: 'Pro',
  plus: 'Plus',
  team: 'Team',
  go: 'Go',
  free: 'Free',
}

function normalizeTier(planType: string | null | undefined): string {
  const raw = (planType || '').trim().toLowerCase().replace(/[\s_-]+/g, '')
  if (!raw) return ''
  if (raw.includes('500') || raw.includes('promax')) return 'pro500'
  if (raw.includes('100') || raw.includes('prolite')) return 'pro100'
  if (raw.includes('200') || raw === 'chatgptpro' || raw === 'pro' || raw.includes('pro')) return 'pro200'
  if (raw.includes('plus')) return 'plus'
  if (raw.includes('team') || raw.includes('business') || raw.includes('enterprise')) return 'team'
  if (raw === 'go' || raw.includes('chatgptgo')) return 'go'
  if (raw.includes('free') || raw === 'basic') return 'free'
  return ''
}

function money(v: number): string {
  if (!Number.isFinite(v) || v <= 0) return '$0.00'
  if (v >= 10000) return `$${(v / 1000).toFixed(1)}K`
  if (v >= 100) return `$${Math.round(v).toLocaleString('en-US')}`
  return `$${v.toFixed(2)}`
}

function pct(n: number, total: number): number {
  return total > 0 ? Math.round((n / total) * 1000) / 10 : 0
}

function accountState(a: Account, countBy: 'verdict' | 'group'): { state: 'normal' | 'degraded' | 'unknown'; recovering: boolean } {
  const h = props.healthAccounts[a.id]
  const recovering = h?.recovery?.phase === 'recovering'
  const recoveringNormal = recovering && h?.currentState === 'normal' && (h?.recovery?.passRounds ?? 0) >= 3
  const fallbackVerdict = (): 'normal' | 'degraded' | 'unknown' => {
    if (recoveringNormal) return 'normal'
    if (h?.recovery?.phase === 'degraded' || recovering || h?.currentState === 'degraded') return 'degraded'
    if (h?.currentState === 'normal') return 'normal'
    const job = props.latestJobs.get(a.id)
    if (job?.status === 'completed' && job.verdict === 'degraded') return 'degraded'
    if (job?.status === 'completed' && job.verdict === 'no_match') return 'normal'
    return 'unknown'
  }
  if (recoveringNormal) return { state: 'normal', recovering }
  if (countBy === 'group') {
    const targetId = props.config?.targetGroupId
    const pendingId = props.config?.pendingGroupId
    const normalIds = props.config?.normalGroupIds?.length
      ? props.config.normalGroupIds
      : props.config?.normalGroupId
        ? [props.config.normalGroupId]
        : []
    if (targetId && a.groups.some(g => g.id === targetId)) return { state: 'degraded', recovering }
    if (normalIds.length && a.groups.some(g => normalIds.includes(g.id))) return { state: 'normal', recovering }
    // Account temporarily sitting in pendingGroupId during a queued/running check:
    // keep its previous group/verdict bucket until the check actually changes state.
    if (pendingId && a.groups.some(g => g.id === pendingId)) {
      const orig = a.originalGroupIds ?? []
      if (targetId && orig.includes(targetId)) return { state: 'degraded', recovering }
      if (normalIds.length && orig.some(g => normalIds.includes(g))) return { state: 'normal', recovering }
      return { state: fallbackVerdict(), recovering }
    }
    return { state: 'unknown', recovering }
  }
  return { state: fallbackVerdict(), recovering }
}

const stats = computed(() => {
  const qe = props.config?.quotaEstimate
  const useLimit = qe?.useLimit ?? true
  const countBy: 'verdict' | 'group' = qe?.countBy === 'group' ? 'group' : 'verdict'
  const estimate = qe?.estimateFromUsage ?? true
  const warnDays = qe?.expiryWarnDays ?? 7
  const planQuota: Record<string, number> = qe?.planQuota ?? {
    plus: 70, team: 70, pro: 1100, pro100: 550, pro200: 1100, pro500: 2800, go: 30,
  }

  const paid = { total: 0, normal: 0, degraded: 0, recovering: 0, unknown: 0 }
  const tierCounts: Record<string, number> = {}
  const counts = {
    normal: { plus: 0, pro: 0 },
    degraded: { plus: 0, pro: 0 },
  }
  const groupTotals: Record<string, number> = {}
  const groupNormal: Record<string, number> = {}
  const planGroupTotals: Record<'plus' | 'pro', Record<string, number>> = { plus: {}, pro: {} }
  const planGroupMatched: Record<'normal' | 'degraded', Record<'plus' | 'pro', Record<string, number>>> = {
    normal: { plus: {}, pro: {} },
    degraded: { plus: {}, pro: {} },
  }

  let maxUnlimited = 0
  let maxLimited = 0
  let remainingUnlimited = 0
  let remainingLimited = 0
  let priced = 0
  let unpriced = 0
  let estimated = 0
  let schedulable = 0
  let cappedCount = 0
  let expiringSoon = 0

  const normalGroupIds = props.config?.normalGroupIds?.length
    ? props.config.normalGroupIds
    : props.config?.normalGroupId
      ? [props.config.normalGroupId]
      : []
  const targetGroupId = props.config?.targetGroupId || ''
  const normalCap = {
    hasNormalGroups: normalGroupIds.length > 0,
    groupNames: new Set<string>(),
    totalAccounts: 0,
    schedulableAccounts: 0,
    usedSlots: 0,
    totalSlots: 0,
    availableSlots: 0,
    tierMap: {} as Record<string, { accounts: number; schedulable: number; used: number; total: number; avail: number }>,
  }

  for (const a of props.accounts) {
    if (!a.supported) continue
    const tier = normalizeTier(a.planType)
    const kind: 'plus' | 'pro' | '' = tier === 'plus' ? 'plus' : tier.startsWith('pro') ? 'pro' : ''
    const { state: st, recovering } = accountState(a, countBy)
    const groupLabel = a.groups.length ? a.groups.map(g => g.name).join(' / ') : '未分组'

    // Normal group live concurrency (0ms instant calculation from loaded accounts).
    const inNormalScope = normalCap.hasNormalGroups
      ? a.groups.some(g => {
          if (normalGroupIds.includes(g.id)) {
            normalCap.groupNames.add(g.name)
            return true
          }
          return false
        })
      : (!targetGroupId || !a.groups.some(g => g.id === targetGroupId))
    if (inNormalScope) {
      normalCap.totalAccounts++
      const canSched = a.enabled && a.status === 'normal' && !a.quotaLimitReached
      const capTot = a.capacityTotal ?? a.concurrencyLimit ?? 0
      const capUse = a.capacityUsed ?? 0
      const capAv = canSched ? Math.max(0, capTot - capUse) : 0
      const tk = tier || 'unknown'
      const tb = normalCap.tierMap[tk] || (normalCap.tierMap[tk] = { accounts: 0, schedulable: 0, used: 0, total: 0, avail: 0 })
      tb.accounts++
      if (canSched) {
        normalCap.schedulableAccounts++
        normalCap.totalSlots += capTot
        normalCap.usedSlots += capUse
        normalCap.availableSlots += capAv
        tb.schedulable++
        tb.used += capUse
        tb.total += capTot
        tb.avail += capAv
      }
    }

    const sub = props.healthAccounts[a.id]?.subscription
    if (sub?.expiresAt) {
      const ts = Date.parse(sub.expiresAt)
      if (Number.isFinite(ts) && Math.ceil((ts - props.now) / 86_400_000) <= warnDays) {
        expiringSoon++
      }
    }

    if (tier && tier !== 'free') {
      paid.total++
      tierCounts[tier] = (tierCounts[tier] || 0) + 1
      groupTotals[groupLabel] = (groupTotals[groupLabel] || 0) + 1
      if (recovering) paid.recovering++
      if (st === 'normal') {
        paid.normal++
        groupNormal[groupLabel] = (groupNormal[groupLabel] || 0) + 1
      } else if (st === 'degraded') paid.degraded++
      else paid.unknown++
    }

    if (kind) {
      planGroupTotals[kind][groupLabel] = (planGroupTotals[kind][groupLabel] || 0) + 1
      if (st === 'normal' || st === 'degraded') {
        counts[st][kind]++
        planGroupMatched[st][kind][groupLabel] = (planGroupMatched[st][kind][groupLabel] || 0) + 1
      }
    }

    // Quota estimate follows non-degraded accounts (normal, including recovering accounts with >=3 passes).
    const isDegraded = st === 'degraded'
    if (isDegraded) continue
    let cap = planQuota[tier] ?? (tier.startsWith('pro') ? planQuota.pro ?? 0 : 0)
    const share = a.quota7dUsed != null ? Math.min(1, Math.max(0, a.quota7dUsed / 100)) : 0
    if (estimate && share >= 0.03 && a.usageCostUsd != null && a.usageCostUsd > 0) {
      cap = a.usageCostUsd / share
      estimated++
    }
    if (cap <= 0) {
      unpriced++
      continue
    }
    priced++
    maxUnlimited += cap
    const remShare = Math.max(0, 1 - share)
    remainingUnlimited += cap * remShare
    const hasLimitPct = a.quota7dLimitPercent != null && a.quota7dLimitPercent >= 0 && a.quota7dLimitPercent < 100
    const limitShare = hasLimitPct ? a.quota7dLimitPercent! / 100 : 1
    if (hasLimitPct) cappedCount++
    const canSchedule = a.enabled && a.status === 'normal' && !a.quotaLimitReached
    if (canSchedule) {
      schedulable++
      maxLimited += cap * limitShare
      remainingLimited += cap * Math.max(0, limitShare - share)
    }
  }

  const quotaNote = [
    `统计 ${priced} 个非降智账户（可调度 ${schedulable} 个${cappedCount ? `，含 ${cappedCount} 个设 7d 上限` : ''}）`,
    unpriced ? `${unpriced} 个未配置套餐额度` : '',
    estimated ? `${estimated} 个按真实消费反推（7天已用 ≥ 3%）` : '',
    useLimit
      ? '按限制：按各号 7d 调度上限 % 折算（上限×预估额 - 已用），停用/限流/超额计 $0'
      : '剩余 = 最大额度 × (1 - 7天已用)',
  ].filter(Boolean).join('；')

  const normalCapTiers = [...TIER_ORDER, 'free', 'unknown']
    .filter(t => normalCap.tierMap[t])
    .map(t => ({
      tier: t,
      label: TIER_LABELS[t] || '其他',
      accounts: normalCap.tierMap[t]!.accounts,
      schedulable: normalCap.tierMap[t]!.schedulable,
      usedSlots: normalCap.tierMap[t]!.used,
      totalSlots: normalCap.tierMap[t]!.total,
      availableSlots: normalCap.tierMap[t]!.avail,
    }))

  return {
    useLimit,
    countBy,
    paid,
    tierCounts,
    counts,
    groupTotals,
    groupNormal,
    planGroupTotals,
    planGroupMatched,
    maxUnlimited,
    maxLimited,
    remainingUnlimited,
    remainingLimited,
    priced,
    expiringSoon,
    quotaNote,
    normalCap: {
      scopeLabel: normalCap.hasNormalGroups
        ? (normalCap.groupNames.size ? `正常分组（${Array.from(normalCap.groupNames).join(' / ')}）` : '正常分组')
        : '未配置正常分组（按全部非降智号）',
      totalAccounts: normalCap.totalAccounts,
      schedulableAccounts: normalCap.schedulableAccounts,
      usedSlots: normalCap.usedSlots,
      totalSlots: normalCap.totalSlots,
      availableSlots: normalCap.availableSlots,
      byTier: normalCapTiers,
    },
  }
})

const concurrencyTone = computed(() => {
  const { totalSlots, availableSlots } = stats.value.normalCap
  if (totalSlots <= 0) return ''
  if (availableSlots <= 0) return 'tone-red'
  if (availableSlots / totalSlots <= 0.2) return 'tone-amber'
  return 'tone-teal'
})

const filteredModels = computed(() => {
  const list = modelConcData.value?.models ?? []
  const kw = modelSearch.value.trim().toLowerCase()
  if (!kw) return list
  return list.filter(m => m.model.toLowerCase().includes(kw))
})

async function loadModelConcurrency(refresh = false) {
  modelConcLoading.value = true
  modelConcError.value = ''
  try {
    modelConcData.value = await api.normalConcurrency(refresh)
  } catch (e) {
    modelConcError.value = (e as Error).message || '加载各模型可用并发失败'
  } finally {
    modelConcLoading.value = false
  }
}

const popData = computed(() => {
  const key = openKey.value
  if (!key || key === 'concurrency' || key === 'todayUsage') return null
  const s = stats.value
  if (key === 'paid') {
    const tiers = TIER_ORDER
      .filter(t => (s.tierCounts[t] || 0) > 0)
      .map(t => ({ name: TIER_LABELS[t], count: s.tierCounts[t], pct: pct(s.tierCounts[t], s.paid.total) }))
    const groups = Object.entries(s.groupTotals)
      .sort((a, b) => b[1] - a[1])
      .map(([name, total]) => {
        const normal = s.groupNormal[name] || 0
        return { name, matched: normal, total, pct: pct(normal, total) }
      })
    return {
      title: '付费账号',
      tone: '' as const,
      subtitle: `${s.paid.total} 个账号`,
      overview: s.paid,
      tiers,
      groups,
      statusWord: '正常',
      note: `总体正常率 = 正常数 ÷ 全部付费账号数（${s.countBy === 'group' ? '按分组划分' : '按检测状态 / 时间线划分'}）。`,
      filterPayload: null,
    }
  }
  const [st, kind] = key.split('.') as ['normal' | 'degraded', 'plus' | 'pro']
  const label = `${st === 'normal' ? '正常' : '降智'} ${kind === 'plus' ? 'Plus' : 'Pro'}`
  const matchedMap = s.planGroupMatched[st][kind]
  const totalMap = s.planGroupTotals[kind]
  const baseTotal = Object.values(totalMap).reduce((a, b) => a + b, 0)
  const matchedTotal = s.counts[st][kind]
  const groups = Object.entries(totalMap)
    .sort((a, b) => (matchedMap[b[0]] || 0) - (matchedMap[a[0]] || 0) || b[1] - a[1])
    .map(([name, total]) => {
      const m = matchedMap[name] || 0
      return { name, matched: m, total, pct: pct(m, total) }
    })
  return {
    title: label,
    tone: st === 'normal' ? ('green' as const) : ('red' as const),
    subtitle: `${matchedTotal} / ${baseTotal} 个账号`,
    overview: null,
    tiers: [],
    groups,
    statusWord: st === 'normal' ? '正常' : '降智',
    note: `分母为各分组全部 ${kind === 'plus' ? 'Plus' : 'Pro'} 账号。`,
    filterPayload: { plan: kind === 'plus' ? 'plus' : undefined, result: st === 'normal' ? 'no_match' : 'degraded' },
  }
})

function toggle(key: PopKey, event?: MouseEvent) {
  hoverTip.value = null
  const next = openKey.value === key ? null : key
  openKey.value = next
  activeAnchorEl = next ? ((event?.currentTarget as HTMLElement | null) ?? null) : null
  if (next) {
    updatePopoverPos(activeAnchorEl, next)
    void nextTick(() => updatePopoverPos(activeAnchorEl, next))
  }
  if (next === 'concurrency') {
    void loadModelConcurrency(false)
  } else if (next === 'todayUsage') {
    const stale = !todayUsage.value || Date.now() - (todayUsage.value.updatedAt || 0) > 15_000
    if (stale) void loadTodayUsage(false)
  }
}
function applyQuickFilter() {
  if (popData.value?.filterPayload) {
    emit('filter', popData.value.filterPayload)
    openKey.value = null
    activeAnchorEl = null
  }
}
function onPointerDown(e: PointerEvent) {
  if (openKey.value && stripEl.value && !stripEl.value.contains(e.target as Node)) {
    openKey.value = null
    activeAnchorEl = null
  }
}
function onKeyDown(e: KeyboardEvent) {
  if (e.key === 'Escape' && openKey.value) {
    openKey.value = null
    activeAnchorEl = null
  }
}
function onResize() {
  if (openKey.value && activeAnchorEl) {
    updatePopoverPos(activeAnchorEl, openKey.value)
  }
}
watch(() => props.accounts, () => {
  void loadTodayUsage(false)
})

onMounted(() => {
  document.addEventListener('pointerdown', onPointerDown)
  document.addEventListener('keydown', onKeyDown)
  window.addEventListener('resize', onResize)
  void loadTodayUsage(false)
  todayTimer = setInterval(() => void loadTodayUsage(false), 60_000)
})
onUnmounted(() => {
  document.removeEventListener('pointerdown', onPointerDown)
  document.removeEventListener('keydown', onKeyDown)
  window.removeEventListener('resize', onResize)
  if (todayTimer) clearInterval(todayTimer)
})
</script>

<template>
  <div ref="stripEl" class="qs-wrap">
    <div class="qs-strip" role="region" aria-label="付费账号与7天额度统计">
      <button type="button" class="qs-pill qs-toggle qs-paid" :class="{ open: openKey === 'paid' }" :aria-expanded="openKey === 'paid'" @click="toggle('paid', $event)">
        <span class="qs-label">付费账号</span>
        <strong class="qs-val tabular">{{ stats.paid.total }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>
      <button type="button" class="qs-pill qs-toggle tone-green" :class="{ open: openKey === 'normal.plus' }" :aria-expanded="openKey === 'normal.plus'" @click="toggle('normal.plus', $event)">
        <span class="qs-label">正常 Plus</span>
        <strong class="qs-val tabular">{{ stats.counts.normal.plus }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>
      <button type="button" class="qs-pill qs-toggle tone-green" :class="{ open: openKey === 'normal.pro' }" :aria-expanded="openKey === 'normal.pro'" @click="toggle('normal.pro', $event)">
        <span class="qs-label">正常 Pro</span>
        <strong class="qs-val tabular">{{ stats.counts.normal.pro }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>
      <button type="button" class="qs-pill qs-toggle tone-red" :class="{ open: openKey === 'degraded.plus' }" :aria-expanded="openKey === 'degraded.plus'" @click="toggle('degraded.plus', $event)">
        <span class="qs-label">降智 Plus</span>
        <strong class="qs-val tabular">{{ stats.counts.degraded.plus }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>
      <button type="button" class="qs-pill qs-toggle tone-red" :class="{ open: openKey === 'degraded.pro' }" :aria-expanded="openKey === 'degraded.pro'" @click="toggle('degraded.pro', $event)">
        <span class="qs-label">降智 Pro</span>
        <strong class="qs-val tabular">{{ stats.counts.degraded.pro }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>

      <span class="qs-divider" aria-hidden="true" />

      <span
        class="qs-pill"
        @mouseenter="showHoverTip($event, stats.useLimit ? '不限最大额度' : '7天最大额度', `不计停调与 7d 上限 % 的 7 天总额度。${stats.quotaNote}`)"
        @mouseleave="hideHoverTip"
      >
        <span class="qs-label">{{ stats.useLimit ? '不限最大额度' : '7天最大额度' }}</span>
        <strong class="qs-val tabular">{{ stats.priced ? money(stats.maxUnlimited) : '未设置' }}</strong>
      </span>
      <span
        v-if="stats.useLimit && stats.priced"
        class="qs-pill"
        @mouseenter="showHoverTip($event, '按限制最大额度', `仅统计当前可调度账户，并按各号 7d 调度上限 % 折算最大可用额度。${stats.quotaNote}`)"
        @mouseleave="hideHoverTip"
      >
        <span class="qs-label">按限制最大额度</span>
        <strong class="qs-val tabular">{{ money(stats.maxLimited) }}</strong>
      </span>
      <span
        v-if="stats.useLimit && stats.priced"
        class="qs-pill"
        @mouseenter="showHoverTip($event, '剩余可用（不限）', `不计停调与 7d 上限 % 的剩余可用额度。${stats.quotaNote}`)"
        @mouseleave="hideHoverTip"
      >
        <span class="qs-label">剩余可用（不限）</span>
        <strong class="qs-val tabular">{{ money(stats.remainingUnlimited) }}</strong>
      </span>
      <span
        class="qs-pill tone-teal"
        @mouseenter="showHoverTip($event, stats.useLimit ? '剩余可用（按限制）' : '剩余可用', stats.quotaNote)"
        @mouseleave="hideHoverTip"
      >
        <span class="qs-label">{{ stats.useLimit ? '剩余可用（按限制）' : '剩余可用' }}</span>
        <strong class="qs-val tabular">{{ stats.priced ? money(stats.useLimit ? stats.remainingLimited : stats.remainingUnlimited) : '—' }}</strong>
      </span>

      <button
        type="button"
        class="qs-pill qs-toggle"
        :class="[concurrencyTone, { open: openKey === 'concurrency' }]"
        :aria-expanded="openKey === 'concurrency'"
        @click="toggle('concurrency', $event)"
      >
        <span class="qs-label">正常并发</span>
        <strong class="qs-val tabular">{{ stats.normalCap.availableSlots }}/{{ stats.normalCap.totalSlots }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>

      <button
        type="button"
        class="qs-pill qs-toggle"
        :class="[usagePillTone, { open: openKey === 'todayUsage' }]"
        :aria-expanded="openKey === 'todayUsage'"
        @click="toggle('todayUsage', $event)"
      >
        <span class="qs-label">{{ USAGE_MODE_LABELS[usageMode].pill }}</span>
        <strong class="qs-val tabular">{{ activeUsage?.available ? money(activeUsage.usd) : '—' }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>

      <button
        type="button"
        class="qs-pill qs-toggle"
        :class="[cacheRateTone, { open: openKey === 'todayUsage' }]"
        :aria-expanded="openKey === 'todayUsage'"
        @click="toggle('todayUsage', $event)"
      >
        <span class="qs-label">缓存率</span>
        <strong class="qs-val tabular">{{ activeUsage?.cacheHitRate != null ? `${activeUsage.cacheHitRate.toFixed(1)}%` : '—' }}</strong>
      </button>

      <span
        v-if="stats.paid.recovering > 0"
        class="qs-pill tone-info"
        @mouseenter="showHoverTip($event, '复活观察中', '降智复测正常后正在持续观察期的付费账户数，满设定时长将自动回归正常分组。')"
        @mouseleave="hideHoverTip"
      >
        <span class="qs-label">观察中</span>
        <strong class="qs-val tabular">{{ stats.paid.recovering }}</strong>
      </span>
      <span
        v-if="stats.expiringSoon > 0"
        class="qs-pill tone-amber"
        @mouseenter="showHoverTip($event, '快到期账户', `距离订阅到期不足 ${props.config?.quotaEstimate?.expiryWarnDays ?? 7} 天的账户数，可在下方快捷筛选条一键筛选。`)"
        @mouseleave="hideHoverTip"
      >
        <span class="qs-label">快到期</span>
        <strong class="qs-val tabular">{{ stats.expiringSoon }}</strong>
      </span>
    </div>

    <!-- 0ms Instant Hover Tip for static summary pills -->
    <div
      v-if="hoverTip && !openKey"
      class="qs-hover-tip"
      role="tooltip"
      :style="{ left: `${hoverTip.left}px`, top: `${hoverTip.top}px` }"
    >
      <strong>{{ hoverTip.title }}</strong>
      <p>{{ hoverTip.detail }}</p>
    </div>

    <div
      v-if="popData"
      ref="popEl"
      class="qs-popover"
      role="dialog"
      :aria-label="`${popData.title} 分布`"
      :style="{ left: `${popPos.left}px`, top: `${popPos.top}px` }"
    >
      <div class="qs-pop-head">
        <strong>{{ popData.title }}</strong>
        <span class="qs-pop-total tabular" :class="popData.tone ? `tone-${popData.tone}` : ''">{{ popData.subtitle }}</span>
      </div>

      <div v-if="popData.overview" class="qs-overview-row">
        <span>正常 <b class="tone-green tabular">{{ popData.overview.normal }}</b></span>
        <span>降智 <b class="tone-red tabular">{{ popData.overview.degraded }}</b></span>
        <span v-if="popData.overview.recovering">观察 <b class="tone-info tabular">{{ popData.overview.recovering }}</b></span>
        <span v-if="popData.overview.unknown">未测 <b class="tabular">{{ popData.overview.unknown }}</b></span>
        <span class="qs-rate">正常率 <b class="tabular">{{ popData.overview.total ? `${pct(popData.overview.normal, popData.overview.total)}%` : '—' }}</b></span>
      </div>

      <div v-if="popData.tiers.length" class="qs-pop-section">
        <div class="qs-pop-sec-title">按套餐</div>
        <div v-for="t in popData.tiers" :key="t.name" class="qs-pop-row">
          <span class="qs-pop-name">{{ t.name }}</span>
          <span class="qs-pop-bar"><i :style="{ width: `${t.pct}%` }" /></span>
          <strong class="tabular">{{ t.count }}</strong>
          <small class="tabular">{{ Math.round(t.pct) }}%</small>
        </div>
      </div>

      <div v-if="popData.groups.length" class="qs-pop-section">
        <div class="qs-pop-sec-title">按分组（{{ popData.statusWord }} / 全部）</div>
        <div v-for="g in popData.groups" :key="g.name" class="qs-pop-row">
          <span class="qs-pop-name" :title="g.name">{{ g.name }}</span>
          <span class="qs-pop-bar" :class="popData.tone ? `tone-${popData.tone}` : ''"><i :style="{ width: `${g.pct}%` }" /></span>
          <strong class="tabular">{{ g.matched }}/{{ g.total }}</strong>
          <small class="tabular">{{ g.pct }}%</small>
        </div>
      </div>

      <p class="qs-pop-note">{{ popData.note }}</p>
      <div v-if="popData.filterPayload" class="qs-pop-foot">
        <button type="button" class="link-button" @click="applyQuickFilter">在下方列表筛选这类账户</button>
      </div>
    </div>

    <!-- Normal-group Concurrency & Per-Model Capacity Popover -->
    <div
      v-if="openKey === 'concurrency'"
      ref="popEl"
      class="qs-popover qs-popover-conc"
      role="dialog"
      aria-label="正常分组可用并发与模型分布"
      :style="{ left: `${popPos.left}px`, top: `${popPos.top}px` }"
    >
      <div class="qs-pop-head">
        <div>
          <strong>正常分组可用并发</strong>
          <small class="qs-scope-sub">{{ modelConcData?.scopeLabel || stats.normalCap.scopeLabel }}</small>
        </div>
        <button type="button" class="qs-refresh-btn" :disabled="modelConcLoading" @click="loadModelConcurrency(true)">
          <RefreshCw :size="12" :class="{ spin: modelConcLoading }" />
          <span>{{ modelConcLoading ? '统计中' : '刷新' }}</span>
        </button>
      </div>

      <div class="qs-conc-kpis tabular">
        <div class="qs-conc-kpi is-avail">
          <span>当前可用并发</span>
          <b>{{ modelConcData ? modelConcData.availableSlots : stats.normalCap.availableSlots }}</b>
        </div>
        <div class="qs-conc-kpi">
          <span>已用 / 总并发</span>
          <b>{{ modelConcData ? modelConcData.usedSlots : stats.normalCap.usedSlots }} / {{ modelConcData ? modelConcData.totalSlots : stats.normalCap.totalSlots }}</b>
        </div>
        <div class="qs-conc-kpi">
          <span>可调度正常号</span>
          <b>{{ modelConcData ? modelConcData.schedulableAccounts : stats.normalCap.schedulableAccounts }} / {{ modelConcData ? modelConcData.totalAccounts : stats.normalCap.totalAccounts }}</b>
        </div>
      </div>

      <div v-if="(modelConcData?.byTier?.length || stats.normalCap.byTier.length)" class="qs-pop-section">
        <div class="qs-pop-sec-title">按套餐档位（可用 / 总并发）</div>
        <div v-for="t in (modelConcData?.byTier || stats.normalCap.byTier)" :key="t.tier" class="qs-conc-tier-row tabular">
          <span class="qs-pop-name">{{ t.label }}</span>
          <span class="qs-pop-bar"><i :style="{ width: `${t.totalSlots > 0 ? Math.round((t.availableSlots / t.totalSlots) * 100) : 0}%` }" /></span>
          <strong>剩 {{ t.availableSlots }}/{{ t.totalSlots }}</strong>
          <small>{{ t.schedulable }} 号</small>
        </div>
      </div>

      <div class="qs-pop-section">
        <div class="qs-model-head">
          <span class="qs-pop-sec-title">按模型可用并发（{{ filteredModels.length }}）</span>
          <input
            v-if="(modelConcData?.models?.length || 0) > 5"
            v-model="modelSearch"
            type="search"
            class="qs-model-search"
            placeholder="筛模型，如 5.6 / pro"
            aria-label="筛选模型并发"
          >
        </div>
        <div v-if="modelConcLoading && !modelConcData" class="qs-model-state">正在读取正常分组各账号模型目录…</div>
        <div v-else-if="modelConcError" class="qs-model-state tone-red">{{ modelConcError }}</div>
        <div v-else-if="filteredModels.length" class="qs-model-list tabular">
          <div v-for="m in filteredModels" :key="m.model" class="qs-model-row">
            <span class="qs-model-name mono" :title="m.model">{{ m.model }}</span>
            <span class="qs-pop-bar" :class="m.availableSlots <= 0 ? 'tone-red' : (m.totalSlots > 0 && m.availableSlots / m.totalSlots <= 0.2 ? 'tone-amber-bar' : '')">
              <i :style="{ width: `${m.totalSlots > 0 ? Math.round((m.availableSlots / m.totalSlots) * 100) : 0}%` }" />
            </span>
            <strong :class="m.availableSlots <= 0 ? 'tone-red' : 'tone-green'">{{ m.availableSlots }}/{{ m.totalSlots }}</strong>
            <small>
              {{ m.schedulableAccounts }}号<span v-if="m.cooledAccounts > 0" class="tone-amber">·{{ m.cooledAccounts }}冷</span>
            </small>
          </div>
        </div>
        <div v-else class="qs-model-state">暂无模型目录数据，请点击右上角「刷新」或确认正常分组已配置。</div>
      </div>

      <p class="qs-pop-note">仅统计正常分组内当前可调度账号，已结合各账号模型目录、模型黑白名单与单模型限流冷却。</p>
    </div>

    <!-- Today's Usage & Per-Model Breakdown Popover -->
    <div
      v-if="openKey === 'todayUsage'"
      ref="popEl"
      class="qs-popover qs-popover-conc"
      role="dialog"
      aria-label="今日使用明细与各模型消耗"
      :style="{ left: `${popPos.left}px`, top: `${popPos.top}px` }"
    >
      <div class="qs-pop-head">
        <div>
          <strong>今日使用明细 · {{ USAGE_MODE_LABELS[usageMode].short }}</strong>
          <small class="qs-scope-sub">
            {{ todayUsage?.timezone || 'Asia/Shanghai' }} · 今日 00:00 至今<template v-if="todayUpdatedText"> · 更新于 {{ todayUpdatedText }}</template>
          </small>
        </div>
        <div class="qs-head-actions">
          <button
            v-if="usageMode !== savedDefaultUsageMode"
            type="button"
            class="qs-default-btn"
            :disabled="savingDefaultUsageMode"
            @click="emit('setDefaultUsageMode', usageMode); usageModeTouched = false"
          >{{ savingDefaultUsageMode ? '保存中' : '设为默认' }}</button>
          <span v-else class="qs-default-tag">当前默认</span>
          <button type="button" class="qs-refresh-btn" :disabled="todayUsageLoading" @click="loadTodayUsage(true)">
            <RefreshCw :size="12" :class="{ spin: todayUsageLoading }" />
            <span>{{ todayUsageLoading ? '刷新中' : '刷新' }}</span>
          </button>
        </div>
      </div>

      <div class="qs-mode-seg tabular" role="tablist" aria-label="今日使用统计口径">
        <button
          v-for="m in (['real', 'all', 'test'] as const)"
          :key="m"
          type="button"
          role="tab"
          class="qs-mode-btn"
          :class="{ active: usageMode === m, 'is-test': m === 'test' }"
          :aria-selected="usageMode === m"
          @click="selectUsageMode(m)"
        >
          <span>{{ USAGE_MODE_LABELS[m].short }}</span>
          <b v-if="bucketFor(m)?.available">{{ money(bucketFor(m)!.usd) }}</b>
        </button>
      </div>

      <div class="qs-conc-kpis tabular">
        <div class="qs-conc-kpi" :class="usageMode === 'test' ? 'is-test-kpi' : 'is-usage'">
          <span>{{ usageMode === 'real' ? '真实消费额度' : usageMode === 'test' ? '测试消费额度' : '全部消费额度' }}</span>
          <b>{{ activeUsage?.available ? fmtUsdExact(activeUsage.usd) : '—' }}</b>
        </div>
        <div class="qs-conc-kpi">
          <span>请求数 / 成功率</span>
          <b>
            {{ activeUsage?.available ? fmtCompactCount(activeUsage.requests) : '—' }}
            <small v-if="todaySuccessRate != null" class="qs-kpi-sub">{{ todaySuccessRate }}%</small>
          </b>
        </div>
        <div class="qs-conc-kpi">
          <span>缓存命中率</span>
          <b :class="cacheRateTone">
            {{ activeUsage?.cacheHitRate != null ? `${activeUsage.cacheHitRate.toFixed(1)}%` : '—' }}
            <small v-if="activeUsage?.available" class="qs-kpi-sub">{{ fmtCompactTok(activeUsage.totalTokens) }}</small>
          </b>
        </div>
      </div>

      <div v-if="activeUsage?.available" class="qs-tok-strip tabular">
        <span>输入 <b>{{ fmtCompactTok(activeUsage.inputTokens) }}</b></span>
        <span>输出 <b>{{ fmtCompactTok(activeUsage.outputTokens) }}</b></span>
        <span>缓存读取 <b>{{ fmtCompactTok(activeUsage.cachedTokens) }}</b></span>
        <span v-if="activeUsage.cacheWriteTokens > 0">缓写 <b>{{ fmtCompactTok(activeUsage.cacheWriteTokens) }}</b></span>
      </div>

      <div class="qs-pop-section">
        <div class="qs-model-head">
          <span class="qs-pop-sec-title">按模型使用额度（{{ filteredUsageModels.length }}）</span>
          <input
            v-if="(activeUsage?.models?.length || 0) > 5"
            v-model="usageModelSearch"
            type="search"
            class="qs-model-search"
            placeholder="筛模型，如 6.3 / sol"
            aria-label="筛选模型今日使用量"
          >
        </div>
        <div v-if="todayUsageLoading && !todayUsage" class="qs-model-state">正在读取今日用量统计…</div>
        <div v-else-if="todayUsageError && !todayUsage" class="qs-model-state tone-red">{{ todayUsageError }}</div>
        <div v-else-if="filteredUsageModels.length" class="qs-model-list tabular">
          <div v-for="m in filteredUsageModels" :key="m.model" class="qs-usage-model-row">
            <span class="qs-model-name mono" :title="m.model">{{ m.model }}</span>
            <span class="qs-pop-bar" :class="usageMode === 'test' ? 'tone-amber-bar' : 'tone-blue-bar'">
              <i :style="{ width: `${Math.max(m.usd > 0 ? 2 : 0, Math.round(m.sharePct))}%` }" />
            </span>
            <strong :class="usageMode === 'test' ? 'tone-amber' : 'tone-info'" :title="`占比 ${m.sharePct.toFixed(1)}% · 输入 ${fmtCompactTok(m.inputTokens)} / 输出 ${fmtCompactTok(m.outputTokens)} / 缓存 ${fmtCompactTok(m.cachedTokens)}`">
              {{ fmtUsdExact(m.usd) }}
            </strong>
            <small :title="`请求 ${m.requests.toLocaleString()} 次（成功 ${m.succeeded.toLocaleString()}） · Token ${fmtCompactTok(m.totalTokens)}`">
              {{ fmtCompactCount(m.requests) }}次<template v-if="m.cacheHitRate != null">·缓{{ Math.round(m.cacheHitRate) }}%</template>
            </small>
          </div>
        </div>
        <div v-else class="qs-model-state">{{ usageMode === 'test' && !todayUsage?.hasTestKey ? '尚未在参数配置中选择检测计量 Key，无法统计测试消耗。' : '当前口径下今日暂无模型消耗记录。' }}</div>
      </div>

      <p v-if="todayUsage?.hasTestKey && testUsageBucket?.available" class="qs-pop-note">
        <template v-if="usageMode === 'real'">已扣除检测计量 Key 今日测试消耗（{{ fmtUsdExact(testUsageBucket.usd) }} · {{ fmtCompactCount(testUsageBucket.requests) }} 次 · {{ fmtCompactTok(testUsageBucket.totalTokens) }} Token）。</template>
        <template v-else-if="usageMode === 'test'">仅统计当前检测计量 Key 产生的探针测试消耗（含题库/指纹/音频/top_p）。</template>
        <template v-else>全部用量含检测测试消耗 {{ fmtUsdExact(testUsageBucket.usd) }}（{{ fmtCompactCount(testUsageBucket.requests) }} 次）；可切换「真实」剔除测试流量。</template>
      </p>
      <p v-else class="qs-pop-note">数据来自 CPR 宿主今日用量统计（15 秒缓存，每 60 秒自动更新）；未配置检测计量 Key 时「真实」与「全部」一致。</p>
    </div>
  </div>
</template>

<style scoped>
.qs-wrap {
  position: relative;
  margin-bottom: 12px;
}
.qs-strip {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
}
.qs-pill {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 32px;
  padding: 0 10px;
  border-radius: 9px;
  border: 1px solid var(--separator-strong);
  background: var(--surface);
  color: var(--label);
  font-size: 12.5px;
  line-height: 1;
  white-space: nowrap;
  box-shadow: 0 1px 2px rgb(0 0 0 / 3%);
}
.qs-paid {
  border-color: color-mix(in srgb, #10b981 36%, var(--separator-strong));
  background: color-mix(in srgb, #10b981 5%, var(--surface));
}
.qs-toggle {
  cursor: pointer;
  font-family: inherit;
  transition: background-color 0.15s ease, border-color 0.15s ease;
}
.qs-toggle:hover,
.qs-toggle.open {
  background: color-mix(in srgb, var(--accent) 6%, var(--surface));
  border-color: color-mix(in srgb, var(--accent) 40%, var(--separator-strong));
}
.qs-label {
  color: var(--label-2);
  font-weight: 500;
}
.qs-val {
  font-size: 14px;
  font-weight: 700;
  color: var(--label);
}
.qs-caret {
  color: var(--label-3);
  margin-left: -2px;
  transition: transform 0.15s ease;
}
.qs-toggle.open .qs-caret {
  transform: rotate(180deg);
}
.qs-divider {
  width: 1px;
  height: 18px;
  background: var(--separator-strong);
  margin: 0 2px;
}
.tone-green .qs-val, .tone-green { color: var(--green-text); }
.tone-red .qs-val, .tone-red { color: var(--red-text); }
.tone-teal .qs-val { color: var(--teal-text); }
.tone-info .qs-val, .tone-info { color: var(--info-text); }
.tone-amber .qs-val { color: var(--orange-text); }
.qs-pill.tone-teal {
  border-color: color-mix(in srgb, var(--teal-text) 32%, var(--separator-strong));
}

.qs-popover {
  position: absolute;
  z-index: 40;
  width: min(380px, calc(100vw - 24px));
  padding: 14px 16px;
  border-radius: var(--radius-card);
  background: var(--surface);
  border: 1px solid var(--separator-strong);
  box-shadow: var(--shadow-raised);
  display: flex;
  flex-direction: column;
  gap: 10px;
  font-size: 12.5px;
}
.qs-hover-tip {
  position: absolute;
  z-index: 42;
  max-width: min(340px, calc(100vw - 24px));
  padding: 8px 11px;
  border-radius: 9px;
  background: var(--surface);
  border: 1px solid var(--separator-strong);
  box-shadow: var(--shadow-raised);
  pointer-events: none;
  font-size: 12px;
  line-height: 1.45;
}
.qs-hover-tip strong {
  display: block;
  margin-bottom: 2px;
  font-size: 12.5px;
  color: var(--label);
}
.qs-hover-tip p {
  margin: 0;
  color: var(--label-2);
}
.qs-pop-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}
.qs-pop-head strong {
  font-size: 14px;
  color: var(--label);
}
.qs-pop-total {
  font-weight: 600;
  color: var(--label-2);
}
.qs-overview-row {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 12px;
  padding: 8px 10px;
  border-radius: 8px;
  background: var(--surface-fill);
  color: var(--label-2);
}
.qs-overview-row b {
  margin-left: 3px;
}
.qs-rate {
  margin-left: auto;
}
.qs-pop-section {
  display: flex;
  flex-direction: column;
  gap: 5px;
}
.qs-pop-sec-title {
  font-size: 11.5px;
  font-weight: 600;
  color: var(--label-3);
}
.qs-pop-row {
  display: grid;
  grid-template-columns: minmax(64px, 96px) minmax(60px, 1fr) 44px 42px;
  align-items: center;
  gap: 8px;
}
.qs-pop-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--label);
}
.qs-pop-bar {
  height: 6px;
  border-radius: 999px;
  background: var(--fill-2);
  overflow: hidden;
}
.qs-pop-bar i {
  display: block;
  height: 100%;
  border-radius: 999px;
  background: #10b981;
}
.qs-pop-bar.tone-red i {
  background: #ef4444;
}
.qs-pop-row strong {
  text-align: right;
  font-size: 12px;
  color: var(--label);
}
.qs-pop-row small {
  text-align: right;
  font-size: 11.5px;
  color: var(--label-3);
}
.qs-pop-note {
  margin: 0;
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--label-3);
}
.qs-pop-foot {
  border-top: 1px solid var(--separator);
  padding-top: 8px;
}
.qs-popover-conc {
  width: min(468px, calc(100vw - 24px));
}
.qs-conc-kpi.is-usage {
  background: color-mix(in srgb, var(--info-text) 10%, var(--surface-fill));
  border-color: color-mix(in srgb, var(--info-text) 30%, var(--separator));
}
.qs-conc-kpi.is-usage b {
  color: var(--info-text);
}
.qs-conc-kpi.is-test-kpi {
  background: color-mix(in srgb, var(--orange-text) 10%, var(--surface-fill));
  border-color: color-mix(in srgb, var(--orange-text) 30%, var(--separator));
}
.qs-conc-kpi.is-test-kpi b {
  color: var(--orange-text);
}
.qs-head-actions {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}
.qs-default-btn {
  padding: 4px 8px;
  border-radius: 6px;
  border: 1px solid color-mix(in srgb, var(--info-text) 35%, var(--separator));
  background: color-mix(in srgb, var(--info-text) 10%, var(--surface));
  color: var(--info-text);
  font-size: 11.5px;
  font-weight: 500;
  cursor: pointer;
}
.qs-default-btn:hover:not(:disabled) {
  background: color-mix(in srgb, var(--info-text) 18%, var(--surface));
}
.qs-default-btn:disabled {
  opacity: 0.6;
  cursor: wait;
}
.qs-default-tag {
  font-size: 11px;
  color: var(--label-3);
  padding: 2px 6px;
  border-radius: 5px;
  background: var(--surface-fill);
}
.qs-mode-seg {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 4px;
  padding: 3px;
  border-radius: 9px;
  background: var(--surface-fill);
  border: 1px solid var(--separator);
}
.qs-mode-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  height: 28px;
  padding: 0 6px;
  border: 1px solid transparent;
  border-radius: 6px;
  background: transparent;
  color: var(--label-2);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
  transition: all 0.14s ease;
}
.qs-mode-btn b {
  font-size: 11.5px;
  font-weight: 600;
  color: var(--label-3);
}
.qs-mode-btn:hover {
  color: var(--label);
}
.qs-mode-btn.active {
  background: var(--surface);
  border-color: var(--separator-strong);
  color: var(--label);
  font-weight: 600;
  box-shadow: 0 1px 2px rgb(0 0 0 / 6%);
}
.qs-mode-btn.active b {
  color: var(--info-text);
}
.qs-mode-btn.active.is-test b {
  color: var(--orange-text);
}
.qs-kpi-sub {
  margin-left: 4px;
  font-size: 11px;
  font-weight: 500;
  color: var(--label-3);
}
.qs-tok-strip {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 12px;
  padding: 6px 10px;
  border-radius: 8px;
  background: var(--surface-fill);
  font-size: 11.5px;
  color: var(--label-3);
}
.qs-tok-strip b {
  color: var(--label);
  font-weight: 600;
}
.qs-usage-model-row {
  display: grid;
  grid-template-columns: minmax(112px, 162px) minmax(44px, 1fr) 68px 86px;
  align-items: center;
  gap: 8px;
  padding: 3px 0;
}
.qs-usage-model-row strong {
  text-align: right;
  font-size: 12px;
  white-space: nowrap;
}
.qs-usage-model-row small {
  text-align: right;
  font-size: 11px;
  color: var(--label-3);
  white-space: nowrap;
}
.qs-pop-bar.tone-blue-bar i {
  background: #0284c7;
}
.qs-scope-sub {
  display: block;
  margin-top: 2px;
  font-size: 11px;
  color: var(--label-3);
}
.qs-refresh-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 4px 8px;
  border-radius: 6px;
  border: 1px solid var(--separator-strong);
  background: var(--surface-fill);
  color: var(--label-2);
  font-size: 11.5px;
  cursor: pointer;
}
.qs-refresh-btn:hover:not(:disabled) {
  border-color: var(--accent);
  color: var(--accent);
}
.qs-refresh-btn:disabled {
  opacity: 0.6;
  cursor: wait;
}
.spin {
  animation: qs-spin 0.9s linear infinite;
}
@keyframes qs-spin {
  to { transform: rotate(360deg); }
}
.qs-conc-kpis {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 8px;
}
.qs-conc-kpi {
  padding: 7px 10px;
  border-radius: 8px;
  background: var(--surface-fill);
  border: 1px solid var(--separator);
}
.qs-conc-kpi.is-avail {
  background: color-mix(in srgb, var(--teal-text) 10%, var(--surface-fill));
  border-color: color-mix(in srgb, var(--teal-text) 30%, var(--separator));
}
.qs-conc-kpi span {
  display: block;
  font-size: 11px;
  color: var(--label-3);
}
.qs-conc-kpi b {
  display: block;
  margin-top: 2px;
  font-size: 15px;
  color: var(--label);
}
.qs-conc-kpi.is-avail b {
  color: var(--teal-text);
}
.qs-conc-tier-row {
  display: grid;
  grid-template-columns: 62px minmax(60px, 1fr) 74px 42px;
  align-items: center;
  gap: 8px;
}
.qs-conc-tier-row strong {
  text-align: right;
  font-size: 12px;
  color: var(--label);
}
.qs-conc-tier-row small {
  text-align: right;
  font-size: 11px;
  color: var(--label-3);
}
.qs-model-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.qs-model-search {
  width: 150px;
  height: 24px;
  padding: 2px 8px;
  border-radius: 6px;
  border: 1px solid var(--separator-strong);
  background: var(--surface-fill);
  color: var(--label);
  font-size: 11.5px;
}
.qs-model-search:focus {
  outline: none;
  border-color: var(--accent);
}
.qs-model-list {
  display: flex;
  flex-direction: column;
  gap: 5px;
  max-height: 260px;
  overflow-y: auto;
  padding-right: 2px;
}
.qs-model-row {
  display: grid;
  grid-template-columns: minmax(110px, 165px) minmax(44px, 1fr) 56px 64px;
  align-items: center;
  gap: 8px;
  padding: 3px 0;
}
.qs-model-name {
  font-size: 11.5px;
  color: var(--label);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.qs-model-row strong {
  text-align: right;
  font-size: 12px;
}
.qs-model-row small {
  text-align: right;
  font-size: 11px;
  color: var(--label-3);
  white-space: nowrap;
}
.qs-pop-bar.tone-amber-bar i {
  background: #f59e0b;
}
.qs-model-state {
  padding: 10px 8px;
  text-align: center;
  font-size: 12px;
  color: var(--label-3);
  background: var(--surface-fill);
  border-radius: 8px;
}
@media (max-width: 760px) {
  .qs-pill {
    height: 30px;
    padding: 0 9px;
    font-size: 12px;
  }
  .qs-val {
    font-size: 13px;
  }
  .qs-divider {
    display: none;
  }
}
</style>
