<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { ChevronDown, RefreshCw } from '@lucide/vue'
import { api } from '../api'
import type { Account, AccountHealthView, Config, Job, NormalConcurrencyResponse, TodayUsageSummary } from '../types'

const props = defineProps<{
  accounts: Account[]
  healthAccounts: Record<string, AccountHealthView>
  latestJobs: Map<string, Job>
  config?: Config
  now: number
}>()

const emit = defineEmits<{
  filter: [payload: { plan?: string; result?: string }]
}>()

type PopKey = 'paid' | 'normal.plus' | 'normal.pro' | 'degraded.plus' | 'degraded.pro' | 'concurrency'
const openKey = ref<PopKey | null>(null)
const stripEl = ref<HTMLElement>()
const modelConcLoading = ref(false)
const modelConcError = ref('')
const modelConcData = ref<NormalConcurrencyResponse | null>(null)
const modelSearch = ref('')
const todayUsage = ref<TodayUsageSummary | null>(null)
const todayUsageLoading = ref(false)
let todayTimer: ReturnType<typeof setInterval> | null = null

function fmtCompactTok(n: number): string {
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2)}B`
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`
  return String(n)
}

async function loadTodayUsage(refresh = false) {
  if (todayUsageLoading.value) return
  todayUsageLoading.value = true
  try {
    todayUsage.value = await api.todayUsage(refresh)
  } catch {
    // Keep last known reading on transient error
  } finally {
    todayUsageLoading.value = false
  }
}

const todayUsageTitle = computed(() => {
  const u = todayUsage.value
  if (!u || !u.available) return '今日使用额度（来自 CPR 用量统计，点击刷新）'
  const rate = u.cacheHitRate != null ? `${u.cacheHitRate.toFixed(1)}%` : '—'
  return [
    `今日使用（${u.timezone || 'Asia/Shanghai'}）：$${u.usd.toFixed(2)}`,
    `请求：${u.requests.toLocaleString()} 次（成功 ${u.succeeded.toLocaleString()}）`,
    `Token：${fmtCompactTok(u.totalTokens)}（输入 ${fmtCompactTok(u.inputTokens)} / 输出 ${fmtCompactTok(u.outputTokens)} / 缓存读取 ${fmtCompactTok(u.cachedTokens)}）`,
    `缓存命中率：${rate}`,
    '点击立即刷新今日数据',
  ].join('\n')
})

const cacheRateTone = computed(() => {
  const r = todayUsage.value?.cacheHitRate
  if (r == null) return ''
  if (r >= 60) return 'tone-green'
  if (r >= 30) return 'tone-info'
  return ''
})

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
    const canSchedule = a.enabled && a.status === 'normal' && !a.quotaLimitReached
    if (canSchedule) {
      schedulable++
      maxLimited += cap
      remainingLimited += cap * remShare
    }
  }

  const quotaNote = [
    `统计 ${priced} 个非降智账户（其中可调度 ${schedulable} 个）`,
    unpriced ? `${unpriced} 个未配置套餐额度` : '',
    estimated ? `${estimated} 个按真实消费反推（7天已用 > 3%）` : '',
    useLimit ? '按限制：已停用、限流、超额或停调账户计为 $0' : '剩余 = 最大额度 × (1 - 7天已用)',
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
  if (!key || key === 'concurrency') return null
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

function toggle(key: PopKey) {
  const next = openKey.value === key ? null : key
  openKey.value = next
  if (next === 'concurrency') {
    void loadModelConcurrency(false)
  }
}
function applyQuickFilter() {
  if (popData.value?.filterPayload) {
    emit('filter', popData.value.filterPayload)
    openKey.value = null
  }
}
function onPointerDown(e: PointerEvent) {
  if (openKey.value && stripEl.value && !stripEl.value.contains(e.target as Node)) {
    openKey.value = null
  }
}
function onKeyDown(e: KeyboardEvent) {
  if (e.key === 'Escape' && openKey.value) openKey.value = null
}
watch(() => props.accounts, () => {
  void loadTodayUsage(false)
})

onMounted(() => {
  document.addEventListener('pointerdown', onPointerDown)
  document.addEventListener('keydown', onKeyDown)
  void loadTodayUsage(false)
  todayTimer = setInterval(() => void loadTodayUsage(false), 60_000)
})
onUnmounted(() => {
  document.removeEventListener('pointerdown', onPointerDown)
  document.removeEventListener('keydown', onKeyDown)
  if (todayTimer) clearInterval(todayTimer)
})
</script>

<template>
  <div ref="stripEl" class="qs-wrap">
    <div class="qs-strip" role="region" aria-label="付费账号与7天额度统计">
      <button type="button" class="qs-pill qs-toggle qs-paid" :class="{ open: openKey === 'paid' }" :aria-expanded="openKey === 'paid'" @click="toggle('paid')">
        <span class="qs-label">付费账号</span>
        <strong class="qs-val tabular">{{ stats.paid.total }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>
      <button type="button" class="qs-pill qs-toggle tone-green" :class="{ open: openKey === 'normal.plus' }" :aria-expanded="openKey === 'normal.plus'" @click="toggle('normal.plus')">
        <span class="qs-label">正常 Plus</span>
        <strong class="qs-val tabular">{{ stats.counts.normal.plus }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>
      <button type="button" class="qs-pill qs-toggle tone-green" :class="{ open: openKey === 'normal.pro' }" :aria-expanded="openKey === 'normal.pro'" @click="toggle('normal.pro')">
        <span class="qs-label">正常 Pro</span>
        <strong class="qs-val tabular">{{ stats.counts.normal.pro }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>
      <button type="button" class="qs-pill qs-toggle tone-red" :class="{ open: openKey === 'degraded.plus' }" :aria-expanded="openKey === 'degraded.plus'" @click="toggle('degraded.plus')">
        <span class="qs-label">降智 Plus</span>
        <strong class="qs-val tabular">{{ stats.counts.degraded.plus }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>
      <button type="button" class="qs-pill qs-toggle tone-red" :class="{ open: openKey === 'degraded.pro' }" :aria-expanded="openKey === 'degraded.pro'" @click="toggle('degraded.pro')">
        <span class="qs-label">降智 Pro</span>
        <strong class="qs-val tabular">{{ stats.counts.degraded.pro }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>

      <span class="qs-divider" aria-hidden="true" />

      <span class="qs-pill" :title="`不计停调/限流限制的 7 天总额度\n${stats.quotaNote}`">
        <span class="qs-label">{{ stats.useLimit ? '不限最大额度' : '7天最大额度' }}</span>
        <strong class="qs-val tabular">{{ stats.priced ? money(stats.maxUnlimited) : '未设置' }}</strong>
      </span>
      <span v-if="stats.useLimit && stats.priced" class="qs-pill" :title="`仅统计当前可调度账户的 7 天总额度\n${stats.quotaNote}`">
        <span class="qs-label">按限制最大额度</span>
        <strong class="qs-val tabular">{{ money(stats.maxLimited) }}</strong>
      </span>
      <span v-if="stats.useLimit && stats.priced" class="qs-pill" :title="`不计停调限制的剩余可用额度\n${stats.quotaNote}`">
        <span class="qs-label">剩余可用（不限）</span>
        <strong class="qs-val tabular">{{ money(stats.remainingUnlimited) }}</strong>
      </span>
      <span class="qs-pill tone-teal" :title="stats.quotaNote">
        <span class="qs-label">{{ stats.useLimit ? '剩余可用（按限制）' : '剩余可用' }}</span>
        <strong class="qs-val tabular">{{ stats.priced ? money(stats.useLimit ? stats.remainingLimited : stats.remainingUnlimited) : '—' }}</strong>
      </span>

      <button
        type="button"
        class="qs-pill qs-toggle"
        :class="[concurrencyTone, { open: openKey === 'concurrency' }]"
        :aria-expanded="openKey === 'concurrency'"
        :title="`${stats.normalCap.scopeLabel}：空闲可用 ${stats.normalCap.availableSlots} / 总并发 ${stats.normalCap.totalSlots}（已用 ${stats.normalCap.usedSlots}，可调度 ${stats.normalCap.schedulableAccounts}/${stats.normalCap.totalAccounts} 号）\n点击查看各套餐与各模型可用并发`"
        @click="toggle('concurrency')"
      >
        <span class="qs-label">正常并发</span>
        <strong class="qs-val tabular">{{ stats.normalCap.availableSlots }}/{{ stats.normalCap.totalSlots }}</strong>
        <ChevronDown :size="13" class="qs-caret" aria-hidden="true" />
      </button>

      <button
        type="button"
        class="qs-pill qs-toggle tone-info"
        :disabled="todayUsageLoading"
        :title="todayUsageTitle"
        @click="loadTodayUsage(true)"
      >
        <span class="qs-label">今日使用</span>
        <strong class="qs-val tabular">{{ todayUsage?.available ? money(todayUsage.usd) : '—' }}</strong>
      </button>

      <button
        type="button"
        class="qs-pill qs-toggle"
        :class="cacheRateTone"
        :disabled="todayUsageLoading"
        :title="todayUsageTitle"
        @click="loadTodayUsage(true)"
      >
        <span class="qs-label">缓存率</span>
        <strong class="qs-val tabular">{{ todayUsage?.cacheHitRate != null ? `${todayUsage.cacheHitRate.toFixed(1)}%` : '—' }}</strong>
      </button>

      <span v-if="stats.paid.recovering > 0" class="qs-pill tone-info" title="处于降智复活观察期的账户数">
        <span class="qs-label">观察中</span>
        <strong class="qs-val tabular">{{ stats.paid.recovering }}</strong>
      </span>
      <span v-if="stats.expiringSoon > 0" class="qs-pill tone-amber" title="距离订阅到期不足提醒天数的账户数">
        <span class="qs-label">快到期</span>
        <strong class="qs-val tabular">{{ stats.expiringSoon }}</strong>
      </span>
    </div>

    <div v-if="popData" class="qs-popover" role="dialog" :aria-label="`${popData.title} 分布`">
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
    <div v-if="openKey === 'concurrency'" class="qs-popover qs-popover-conc" role="dialog" aria-label="正常分组可用并发与模型分布">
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
.tone-green .qs-val, .tone-green { color: #0f8a5f; }
.tone-red .qs-val, .tone-red { color: #dc2626; }
.tone-teal .qs-val { color: #0f766e; }
.tone-info .qs-val, .tone-info { color: #0284c7; }
.tone-amber .qs-val { color: #d97706; }
.qs-pill.tone-teal {
  border-color: color-mix(in srgb, #0f766e 26%, var(--separator-strong));
}

.qs-popover {
  position: absolute;
  top: calc(100% + 6px);
  left: 0;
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
  left: 0;
  right: auto;
  width: min(460px, calc(100vw - 24px));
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
  background: rgba(15, 118, 110, 0.08);
  border-color: rgba(15, 118, 110, 0.25);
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
  color: #0f766e;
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
  .qs-popover-conc {
    left: 0;
    right: auto;
  }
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
