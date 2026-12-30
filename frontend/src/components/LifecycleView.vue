<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { Archive, ArrowRight, Calendar, CircleCheck, Copy, DollarSign, Download, Layers, ListChecks, Pencil, Plus, RefreshCw, Search, SearchX, Trash2, TrendingUp, Upload } from '@lucide/vue'
import { ZButton } from '@codex-proxy/ui/button'
import { ZCheckbox } from '@codex-proxy/ui/checkbox'
import { ZInput } from '@codex-proxy/ui/input'
import { ZSelect } from '@codex-proxy/ui/select'
import { ZTable, type TableColumn } from '@codex-proxy/ui/table'
import { ZEmpty } from '@codex-proxy/ui/empty'
import ViewportDialog from './ViewportDialog.vue'
import { api, date } from '../api'
import { copyText } from '../clipboard'
import { planDisplayName, planStyle, planTierClass } from '../plans'
import { hideProbeTooltip, showProbeTooltip } from '../probeTooltip'
import type {
  BillingCycleSummary,
  DailyHealthCell,
  LifecycleDetailResponse,
  LifecycleProfileView,
  LifecycleResponse,
  LifecycleStage,
  MigrationPreview,
  ProbeBar,
} from '../types'

const props = defineProps<{ focusAccountId?: string | null; regionPresets?: string[] }>()
const emit = defineEmits<{ error: [message: string]; notice: [message: string]; migrated: []; clearFocus: [] }>()

const DEFAULT_REGION_PRESETS = ['美区', '菲区', '智利', '埃及', '土区', '印度', '巴西', '尼日利亚', '加拿大', '黑充'] as const
const effectiveRegionPresets = computed(() => props.regionPresets?.length ? props.regionPresets : [...DEFAULT_REGION_PRESETS])
const PLAN_OPTIONS = [
  { value: 'free', label: 'Free' },
  { value: 'go', label: 'Go' },
  { value: 'plus', label: 'Plus' },
  { value: 'team', label: 'Team 1x' },
  { value: 'team5x', label: 'Team 5x' },
  { value: 'pro100', label: 'Pro 100' },
  { value: 'pro200', label: 'Pro 200' },
  { value: 'pro500', label: 'Pro 500' },
]
const CURRENCY_OPTIONS = [{ value: 'CNY', label: 'CNY (¥)' }, { value: 'USD', label: 'USD ($)' }]
const STAGE_EDIT_OPTIONS = [{ value: 'active', label: '正常使用中' }, { value: 'archived', label: '已删除归档' }]
const RANGE_OPTIONS = [
  { value: 'today', label: '今日' },
  { value: '7d', label: '近 7 天' },
  { value: '30d', label: '近 30 天' },
  { value: 'all', label: '全生命周期' },
  { value: 'custom', label: '自定义' },
] as const

const loading = ref(false)
const busy = ref(false)
const reconciling = ref(false)
const data = ref<LifecycleResponse>({
  profiles: [],
  summary: { total: 0, active: 0, archived: 0, totalOutputUsd: 0, totalCostUsd: 0, overallRoi: null, totalTokens: 0, totalRequests: 0, avgNormalRatio: null },
  cnyPerUsd: 7.2,
})
const search = ref('')
const stageFilter = ref<'' | LifecycleStage>('active')
const planFilter = ref('')
const regionFilter = ref('')
const planOptions = computed(() => {
  const plans = Array.from(new Set(data.value.profiles.map(p => p.currentPlan || 'unknown'))).sort()
  return [{ value: '', label: '全部套餐' }, ...plans.map(p => ({ value: p, label: planDisplayName(p) }))]
})
const regionOptions = computed(() => {
  const counts = new Map<string, number>()
  let unset = 0
  for (const p of data.value.profiles) {
    const r = p.billingRegion?.trim()
    if (r) counts.set(r, (counts.get(r) || 0) + 1)
    else unset++
  }
  const items = Array.from(counts.entries())
    .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0], 'zh-Hans-CN'))
    .map(([r, c]) => ({ value: r, label: `${r} (${c})` }))
  if (unset > 0) items.push({ value: '__unset__', label: `未设地区 (${unset})` })
  return [{ value: '', label: '全部地区' }, ...items]
})

const filtered = computed(() => {
  const kw = search.value.trim().toLowerCase()
  return data.value.profiles.filter(p => {
    if (stageFilter.value && p.stage !== stageFilter.value) return false
    if (planFilter.value && (p.currentPlan || 'unknown') !== planFilter.value) return false
    if (regionFilter.value) {
      const r = p.billingRegion?.trim() || ''
      if (regionFilter.value === '__unset__' ? r !== '' : r !== regionFilter.value) return false
    }
    if (!kw) return true
    return [p.email, p.accountName, p.id, p.upstreamAccountId, p.sourceBatch, p.billingRegion, p.snapshotProxyName, p.notes, p.archiveReason]
      .filter(Boolean)
      .join(' ')
      .toLowerCase()
      .includes(kw)
  })
})

const columns: TableColumn<LifecycleProfileView>[] = [
  { key: 'select', label: '', kind: 'selection', width: 40 },
  { key: 'account', label: '账户 / 沉淀状态', kind: 'identity', minWidth: 230 },
  { key: 'plans', label: '套餐演进', kind: 'custom', minWidth: 165 },
  { key: 'cycle', label: '充值周期 & 回本', kind: 'custom', minWidth: 205 },
  { key: 'trajectory', label: '全周期健康轨迹', kind: 'custom', minWidth: 195 },
  { key: 'output', label: '终身总产出', kind: 'custom', minWidth: 150 },
  { key: 'meta', label: '到期 / 备注', kind: 'custom', minWidth: 160 },
  { key: 'actions', label: '操作', kind: 'actions', width: 108 },
]

// ── Row selection & delete confirmation ──────────────────────────────────────
const selectedIds = ref<string[]>([])
watch(() => data.value.profiles, list => {
  const valid = new Set(list.map(p => p.id))
  selectedIds.value = selectedIds.value.filter(id => valid.has(id))
})
const selectedProfiles = computed(() => {
  const set = new Set(selectedIds.value)
  return data.value.profiles.filter(p => set.has(p.id))
})
const allFilteredSelected = computed(() =>
  filtered.value.length > 0 && filtered.value.every(p => selectedIds.value.includes(p.id)),
)
function selectOne(id: string, checked: boolean) {
  selectedIds.value = checked
    ? Array.from(new Set([...selectedIds.value, id]))
    : selectedIds.value.filter(x => x !== id)
}
function selectAllFiltered(checked: boolean) {
  const ids = filtered.value.map(p => p.id)
  selectedIds.value = checked
    ? Array.from(new Set([...selectedIds.value, ...ids]))
    : selectedIds.value.filter(id => !ids.includes(id))
}

const deleteOpen = ref(false)
const deleteTargets = ref<LifecycleProfileView[]>([])
const deleteTotalUsd = computed(() => deleteTargets.value.reduce((s, p) => s + (p.totalUsd || 0), 0))
const deleteActiveCount = computed(() => deleteTargets.value.filter(p => p.stage === 'active').length)

const resetOpen = ref(false)
const resetting = ref(false)

function openDeleteConfirm(targets: LifecycleProfileView[]) {
  if (!targets.length) return
  deleteTargets.value = targets
  deleteOpen.value = true
}

async function confirmDeleteProfiles() {
  const ids = deleteTargets.value.map(p => p.id)
  if (!ids.length) return
  busy.value = true
  try {
    const res = await api.deleteLifecycle(ids)
    data.value = res
    const removedSet = new Set(ids)
    selectedIds.value = selectedIds.value.filter(id => !removedSet.has(id))
    if (activeProfile.value && removedSet.has(activeProfile.value.id)) {
      detailOpen.value = false
      detail.value = null
    }
    deleteOpen.value = false
    deleteTargets.value = []
    emit('notice', `已永久删除 ${res.deleted} 个生命周期档案（不影响 CPR 账号本身）。`)
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
}

async function confirmResetAll() {
  resetting.value = true
  busy.value = true
  try {
    const res = await api.resetLifecycle()
    data.value = res
    selectedIds.value = []
    detailOpen.value = false
    detail.value = null
    resetOpen.value = false
    stageFilter.value = 'active'
    emit('notice', `已清空原有 ${res.cleared} 条生命周期记录，并按当前 CPR 重建了 ${res.summary.active} 个纯净档案。`)
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    resetting.value = false
    busy.value = false
  }
}

function fmtTokens(n: number): string {
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2)}B`
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`
  return String(n)
}
function fmtUsd(v: number | null | undefined): string {
  if (v == null || !Number.isFinite(v)) return '$0.00'
  if (v >= 1000) return `$${v.toFixed(1)}`
  if (v > 0 && v < 1) return `$${v.toFixed(4)}`
  return `$${v.toFixed(2)}`
}
function fmtCostOrig(cost: number | null | undefined, cur: string): string {
  if (cost == null || !Number.isFinite(cost) || cost <= 0) return '未设成本'
  return cur?.toUpperCase() === 'USD' ? `$${cost.toFixed(cost % 1 ? 2 : 0)}` : `¥${cost.toFixed(cost % 1 ? 1 : 0)}`
}
function fmtDurMs(ms: number): string {
  if (ms <= 0) return '0'
  const mins = Math.floor(ms / 60_000)
  if (mins < 60) return `${Math.max(1, mins)}分`
  const hours = Math.floor(ms / 3_600_000)
  if (hours < 24) return `${hours}小时`
  const days = Math.floor(hours / 24)
  const rem = hours % 24
  return rem ? `${days}天${rem}小时` : `${days}天`
}
function fmtShortDate(v: string | number | null | undefined): string {
  if (v == null || v === '') return ''
  const ts = typeof v === 'number' ? v : Date.parse(v)
  if (!Number.isFinite(ts)) return String(v).slice(0, 10)
  const d = new Date(ts)
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
}
function fmtShortDateTime(ts: number | null | undefined): string {
  if (!ts) return '—'
  const d = new Date(ts)
  return `${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}
function fmtFullDateTime(ts: number | string | null | undefined): string {
  if (!ts) return '未记录'
  const n = typeof ts === 'number' ? ts : Date.parse(ts)
  if (!Number.isFinite(n)) return String(ts)
  const d = new Date(n)
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}
function fmtMsSec(ms: number | null | undefined): string {
  if (ms == null) return '—'
  return ms >= 1000 ? `${(ms / 1000).toFixed(2)}s` : `${ms}ms`
}
function healthLabel(state: string): string {
  if (state === 'normal') return '正常'
  if (state === 'recovering') return '观察中'
  if (state === 'degraded') return '降智'
  return '未检测'
}
function healthTone(state: string): string {
  if (state === 'normal') return 'tone-success'
  if (state === 'recovering') return 'tone-info'
  if (state === 'degraded') return 'tone-danger'
  return 'tone-neutral'
}
function planDotColor(plan: string): string {
  const k = (plan || '').toLowerCase()
  if (k === 'pro500' || k === 'promax') return '#d97706'
  if (k === 'pro200' || k === 'pro') return '#9333ea'
  if (k === 'pro100' || k === 'prolite') return '#4f46e5'
  if (k === 'team5x' || k.includes('business_prolite') || k.includes('business_premium')) return '#059669'
  if (k === 'plus') return '#0284c7'
  if (k === 'team' || k.includes('business')) return '#0d9488'
  if (k === 'go') return '#10b981'
  return '#94a3b8'
}

async function load() {
  loading.value = true
  try {
    data.value = await api.lifecycle()
    tryOpenFocused()
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    loading.value = false
  }
}

function formatReconcileChanges(r?: LifecycleResponse['reconcile']): string {
  if (!r) return ''
  const parts: string[] = []
  if (r.newlyArchived > 0) parts.push(`新归档 ${r.newlyArchived} 个`)
  if (r.restoredActive > 0) parts.push(`恢复使用 ${r.restoredActive} 个`)
  if (r.mergedDuplicates > 0) parts.push(`合并重复 ${r.mergedDuplicates} 个`)
  if (r.createdActive > 0) parts.push(`新增档案 ${r.createdActive} 个`)
  return parts.length ? `（${parts.join('，')}）` : '（全部档案状态已与当前 CPR 一致）'
}

async function reconcileNow() {
  reconciling.value = true
  busy.value = true
  try {
    const res = await api.reconcileLifecycle()
    data.value = res
    emit(
      'notice',
      `一键整理完成：正常使用中 ${res.summary.active} 个，已删除归档 ${res.summary.archived} 个${formatReconcileChanges(res.reconcile)}。`,
    )
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    reconciling.value = false
    busy.value = false
  }
}

async function syncNow() {
  busy.value = true
  try {
    const res = await api.syncLifecycle()
    data.value = res
    emit(
      'notice',
      `生命周期同步完成：正常使用中 ${res.summary.active} 个，已删除归档 ${res.summary.archived} 个${formatReconcileChanges(res.reconcile)}。`,
    )
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
}

// ── Rich Archive Detail Modal ────────────────────────────────────────────────
const detailOpen = ref(false)
const detailLoading = ref(false)
const detail = ref<LifecycleDetailResponse | null>(null)
const activeProfile = computed(() => detail.value?.profile ?? null)
const detailRange = ref<'today' | '7d' | '30d' | 'all' | 'custom'>('all')
const customStartDate = ref('')
const customEndDate = ref('')
const timelineMode = ref<'merged' | 'raw'>('merged')
const hoveredDayDate = ref<string | null>(null)
const eventFilter = ref<'all' | 'plan' | 'degradation' | 'ops'>('all')

// Profile edit form
const editNotes = ref('')
const editBatch = ref('')
const editReason = ref('')
const editRegion = ref('')
const editCost = ref('')
const editCurrency = ref('CNY')
const editExpires = ref('')
const editRegistered = ref('')
const editStage = ref<LifecycleStage>('active')

// Plan history inline editor
const editingPlans = ref(false)
const planDraft = ref<{ plan: string; at: string; note: string }[]>([])

// Billing cycle inline editor
const cycleEditorOpen = ref(false)
const editingCycleId = ref<string | null>(null)
const cyclePlan = ref('plus')
const cycleRegion = ref('')
const cycleStartDate = ref('')
const cycleEndDate = ref('')
const cycleCost = ref('')
const cycleCurrency = ref('CNY')
const cycleNote = ref('')

function hydrateEditForm(p: LifecycleProfileView) {
  editNotes.value = p.notes || ''
  editBatch.value = p.sourceBatch || ''
  editReason.value = p.archiveReason || ''
  editRegion.value = p.billingRegion || ''
  editCost.value = p.monthlyCost != null ? String(p.monthlyCost) : ''
  editCurrency.value = p.monthlyCostCurrency || 'CNY'
  editExpires.value = p.subscriptionExpiresAt ? fmtShortDate(p.subscriptionExpiresAt) : ''
  editRegistered.value = p.registeredAt ? fmtShortDate(p.registeredAt) : ''
  editStage.value = p.stage
}

async function fetchDetail(id: string, opts?: { range?: 'today' | '7d' | '30d' | 'all' | 'custom'; refreshCycles?: boolean }) {
  detailLoading.value = true
  try {
    const r = opts?.range ?? detailRange.value
    const payload: { id: string; range: string; startMs?: number; endMs?: number; refreshCycles?: boolean } = {
      id,
      range: r,
      refreshCycles: opts?.refreshCycles ?? false,
    }
    if (r === 'custom') {
      if (customStartDate.value) payload.startMs = Date.parse(`${customStartDate.value}T00:00:00+08:00`)
      if (customEndDate.value) payload.endMs = Date.parse(`${customEndDate.value}T23:59:59+08:00`)
    }
    const res = await api.lifecycleDetail(payload)
    detail.value = res
    hydrateEditForm(res.profile)
    hoveredDayDate.value = res.dailyHealth.length ? res.dailyHealth[res.dailyHealth.length - 1]!.date : null
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    detailLoading.value = false
  }
}

async function openDetail(p: LifecycleProfileView) {
  detailOpen.value = true
  detailRange.value = 'all'
  editingPlans.value = false
  cycleEditorOpen.value = false
  eventFilter.value = 'all'
  await fetchDetail(p.id, { range: 'all', refreshCycles: true })
}

async function switchDetailAccount(id: string) {
  editingPlans.value = false
  cycleEditorOpen.value = false
  await fetchDetail(id, { range: detailRange.value, refreshCycles: true })
}

async function selectRange(r: 'today' | '7d' | '30d' | 'all' | 'custom') {
  detailRange.value = r
  if (!activeProfile.value) return
  if (r === 'custom') {
    if (!customStartDate.value) customStartDate.value = fmtShortDate(Date.now() - 29 * 86_400_000)
    if (!customEndDate.value) customEndDate.value = fmtShortDate(Date.now())
  }
  await fetchDetail(activeProfile.value.id, { range: r, refreshCycles: false })
}

async function refreshCyclesNow() {
  if (!activeProfile.value) return
  await fetchDetail(activeProfile.value.id, { range: detailRange.value, refreshCycles: true })
  data.value = await api.lifecycle()
  emit('notice', '已从 CPR 同步各充值周期产额与回本数据。')
}

function tryOpenFocused() {
  if (!props.focusAccountId) return
  const hit = data.value.profiles.find(p => p.cprAccountId === props.focusAccountId || p.id === props.focusAccountId)
  if (hit) {
    openDetail(hit)
    emit('clearFocus')
  }
}
watch(() => props.focusAccountId, tryOpenFocused)

const milestones = computed(() => {
  const p = activeProfile.value
  if (!p) return []
  return [
    { label: '注册时间', value: fmtFullDateTime(p.registeredAt) },
    { label: '入库时间', value: fmtFullDateTime(p.firstSeenAt) },
    { label: '首次产出', value: fmtFullDateTime(p.firstUsedAt) },
    { label: '最近使用', value: fmtFullDateTime(p.lastUsedAt || p.lastSeenAt) },
    { label: '到期时间', value: fmtFullDateTime(p.subscriptionExpiresAt) },
    { label: '归档时间', value: p.stage === 'archived' ? fmtFullDateTime(p.archivedAt) : '正常使用中' },
  ]
})

const activeDailyCell = computed<DailyHealthCell | null>(() => {
  const list = detail.value?.dailyHealth || []
  if (!list.length) return null
  if (hoveredDayDate.value) {
    const hit = list.find(c => c.date === hoveredDayDate.value)
    if (hit) return hit
  }
  return list[list.length - 1] ?? null
})

function formatDailyReadout(cell: DailyHealthCell): string {
  const plan = planDisplayName(cell.planType)
  const cost = fmtUsd(cell.usd)
  if (cell.normalRuns === 0 && cell.degradedRuns === 0) {
    return `${cell.label} · 套餐 ${plan} · 当日无智商探测 · 产额 ${cost}（${cell.requests} 次请求）`
  }
  return `${cell.label} · 套餐 ${plan} · 正常 ${cell.normalRuns} / 降智 ${cell.degradedRuns} · 产额 ${cost}（${cell.requests} 次请求）`
}

const displayedSegments = computed(() => {
  if (!detail.value) return []
  const now = detail.value.profile.stage === 'archived'
    ? (detail.value.profile.archivedAt || detail.value.profile.lastSeenAt)
    : Date.now()
  const src = timelineMode.value === 'merged'
    ? detail.value.mergedSegments
    : detail.value.rawSegments.map(s => ({ ...s, absorbedJitters: 0 }))
  const totalDur = src.reduce((acc, s) => acc + Math.max(60_000, (s.end || now) - s.start), 0) || 1
  return src.map((s, idx) => {
    const end = s.end || now
    const dur = Math.max(0, end - s.start)
    return {
      ...s,
      isCurrent: idx === src.length - 1 && !s.end && detail.value!.profile.stage === 'active',
      durMs: dur,
      durText: fmtDurMs(dur),
      weight: dur / totalDur,
    }
  })
})

const totalCyclesOutputUsd = computed(() => (detail.value?.cycles || []).reduce((s, c) => s + c.outputUsd, 0))
const totalCyclesCostUsd = computed(() => (detail.value?.cycles || []).reduce((s, c) => s + (c.costUsd || 0), 0))
const totalCyclesRoi = computed(() => totalCyclesCostUsd.value > 0 ? totalCyclesOutputUsd.value / totalCyclesCostUsd.value : null)

const filteredEvents = computed(() => {
  const list = [...(activeProfile.value?.events || [])].reverse()
  if (eventFilter.value === 'all') return list
  if (eventFilter.value === 'plan') return list.filter(e => e.kind === 'plan_changed' || e.kind === 'cycle')
  if (eventFilter.value === 'degradation') return list.filter(e => ['degraded', 'recovering', 'restored'].includes(e.kind))
  return list.filter(e => !['plan_changed', 'degraded', 'recovering', 'restored'].includes(e.kind))
})

function startEditPlans() {
  const src = detail.value?.planJourney || []
  planDraft.value = src.length
    ? src.map(s => ({ plan: s.plan, at: fmtShortDate(s.at), note: s.note || '' }))
    : [{ plan: activeProfile.value?.currentPlan || 'plus', at: fmtShortDate(activeProfile.value?.firstSeenAt || Date.now()), note: '' }]
  editingPlans.value = true
}

function applyPlanPreset(plans: string[]) {
  const base = activeProfile.value?.firstSeenAt || (Date.now() - 14 * 86_400_000)
  const stepMs = Math.max(86_400_000, Math.floor((Date.now() - base) / Math.max(1, plans.length)))
  planDraft.value = plans.map((plan, idx) => ({
    plan,
    at: fmtShortDate(base + idx * stepMs),
    note: '',
  }))
}

async function savePlanHistory() {
  if (!activeProfile.value) return
  busy.value = true
  try {
    const steps = planDraft.value
      .filter(r => r.plan)
      .map(r => ({
        plan: r.plan,
        at: r.at ? Date.parse(`${r.at}T00:00:00+08:00`) : Date.now(),
        note: r.note.trim(),
      }))
    await api.updateLifecycle({ id: activeProfile.value.id, replacePlanHistory: steps })
    editingPlans.value = false
    await fetchDetail(activeProfile.value.id, { range: detailRange.value, refreshCycles: false })
    data.value = await api.lifecycle()
    emit('notice', '套餐升级历程已更新。')
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
}

function openNewCycle() {
  const p = activeProfile.value
  editingCycleId.value = null
  cyclePlan.value = p?.currentPlan && p.currentPlan !== 'unknown' ? p.currentPlan : 'plus'
  cycleRegion.value = p?.billingRegion || ''
  const endTs = p?.subscriptionExpiresAt ? Date.parse(p.subscriptionExpiresAt) : (Date.now() + 30 * 86_400_000)
  const validEnd = Number.isFinite(endTs) ? endTs : Date.now() + 30 * 86_400_000
  cycleStartDate.value = fmtShortDate(validEnd - 30 * 86_400_000)
  cycleEndDate.value = fmtShortDate(validEnd)
  cycleCost.value = p?.monthlyCost != null ? String(p.monthlyCost) : ''
  cycleCurrency.value = p?.monthlyCostCurrency || 'CNY'
  cycleNote.value = ''
  cycleEditorOpen.value = true
}

function openEditCycle(c: BillingCycleSummary) {
  editingCycleId.value = c.id
  cyclePlan.value = c.plan || 'plus'
  cycleRegion.value = c.region || ''
  cycleStartDate.value = fmtShortDate(c.startAt)
  cycleEndDate.value = fmtShortDate(c.endAt)
  cycleCost.value = c.cost != null ? String(c.cost) : ''
  cycleCurrency.value = c.costCurrency || 'CNY'
  cycleNote.value = c.note || ''
  cycleEditorOpen.value = true
}

async function saveCycle() {
  if (!activeProfile.value) return
  if (!cycleStartDate.value || !cycleEndDate.value) {
    emit('error', '请填写充值周期的开始与结束日期')
    return
  }
  const startAt = Date.parse(`${cycleStartDate.value}T00:00:00+08:00`)
  const endAt = Date.parse(`${cycleEndDate.value}T23:59:59+08:00`)
  if (!Number.isFinite(startAt) || !Number.isFinite(endAt) || endAt <= startAt) {
    emit('error', '周期结束日期必须晚于开始日期')
    return
  }
  const costVal = cycleCost.value.trim() === '' ? null : Number(cycleCost.value)
  if (costVal !== null && (!Number.isFinite(costVal) || costVal < 0)) {
    emit('error', '周期成本必须为非负数字')
    return
  }
  busy.value = true
  try {
    await api.updateLifecycle({
      id: activeProfile.value.id,
      upsertCycle: {
        id: editingCycleId.value,
        plan: cyclePlan.value,
        region: cycleRegion.value.trim(),
        startAt,
        endAt,
        cost: costVal,
        costCurrency: cycleCurrency.value,
        note: cycleNote.value.trim(),
      },
    })
    cycleEditorOpen.value = false
    await fetchDetail(activeProfile.value.id, { range: detailRange.value, refreshCycles: true })
    data.value = await api.lifecycle()
    emit('notice', editingCycleId.value ? '充值周期已更新并同步产额。' : '已新增充值周期并同步产额。')
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
}

async function deleteCycle(c: BillingCycleSummary) {
  if (!activeProfile.value) return
  busy.value = true
  try {
    await api.updateLifecycle({ id: activeProfile.value.id, deleteCycleId: c.id })
    await fetchDetail(activeProfile.value.id, { range: detailRange.value, refreshCycles: false })
    data.value = await api.lifecycle()
    emit('notice', `已删除第 ${c.index} 期充值周期记录。`)
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
}

async function saveDetail() {
  if (!activeProfile.value) return
  busy.value = true
  try {
    const costNum = editCost.value.trim() === '' ? null : Number(editCost.value)
    if (costNum !== null && (!Number.isFinite(costNum) || costNum < 0)) {
      throw new Error('默认月费必须为非负数字')
    }
    const regTs = editRegistered.value.trim() ? Date.parse(`${editRegistered.value.trim()}T00:00:00+08:00`) : null
    await api.updateLifecycle({
      id: activeProfile.value.id,
      notes: editNotes.value,
      sourceBatch: editBatch.value,
      archiveReason: editReason.value,
      billingRegion: editRegion.value.trim() || null,
      registeredAt: Number.isFinite(regTs as number) ? regTs : null,
      monthlyCost: costNum,
      monthlyCostCurrency: editCurrency.value,
      subscriptionExpiresAt: editExpires.value.trim() ? new Date(`${editExpires.value.trim()}T23:59:59+08:00`).toISOString() : null,
      stage: editStage.value,
    })
    await fetchDetail(activeProfile.value.id, { range: detailRange.value, refreshCycles: false })
    data.value = await api.lifecycle()
    emit('notice', '生命周期档案已保存。')
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
}

function hoverRecentBar(event: MouseEvent | FocusEvent, bar: ProbeBar, idx: number, total: number) {
  const el = event.currentTarget as HTMLElement | null
  if (!el) return
  showProbeTooltip(el, '历史智商色条', bar, total - idx, total)
}

// Migration & full snapshot modal
const importOpen = ref(false)
const importKind = ref<'migration' | 'snapshot' | ''>('')
const importPayload = ref<unknown>(null)
const migrationPreview = ref<MigrationPreview | null>(null)
const snapshotSummary = ref<{ healthCount: number; lifecycleCount: number; exportedAt?: number } | null>(null)
const exportedSnapshot = ref('')

async function onImportFile(event: Event) {
  const input = event.target as HTMLInputElement
  const file = input.files?.[0]
  if (!file) return
  busy.value = true
  migrationPreview.value = null
  snapshotSummary.value = null
  importKind.value = ''
  importPayload.value = null
  try {
    const parsed = JSON.parse(await file.text())
    if (parsed?.format === 'sentinel-migration-v1') {
      migrationPreview.value = await api.previewMigration(parsed)
      importKind.value = 'migration'
      importPayload.value = parsed
    } else if (parsed?.format === 'cpr-sentinel-snapshot') {
      snapshotSummary.value = {
        healthCount: Object.keys(parsed.health || {}).length,
        lifecycleCount: Object.keys(parsed.lifecycle || {}).length,
        exportedAt: parsed.exportedAt,
      }
      importKind.value = 'snapshot'
      importPayload.value = parsed
    } else {
      throw new Error('仅支持 sentinel-migration-v1 迁移包或 cpr-sentinel-snapshot 全量快照文件')
    }
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
    input.value = ''
  }
}

async function confirmImport() {
  if (!importPayload.value) return
  busy.value = true
  try {
    if (importKind.value === 'migration') {
      const r = await api.importMigration(importPayload.value)
      emit('notice', `迁移完成：匹配 CPR 现存账号 ${r.matchedActive} 个，归档老账号 ${r.archivedOnly} 个，导入题库 ${r.importedCases} 道。`)
    } else if (importKind.value === 'snapshot') {
      const r = await api.importSnapshot(importPayload.value)
      emit('notice', `全量快照已恢复：健康档案 ${r.restoredHealth} 个，生命周期档案 ${r.restoredLifecycle} 个。`)
    }
    importOpen.value = false
    data.value = await api.lifecycle()
    emit('migrated')
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
}

async function exportFullSnapshot() {
  busy.value = true
  try {
    const snap = await api.exportSnapshot()
    const text = JSON.stringify(snap, null, 2) + '\n'
    exportedSnapshot.value = text
    if (window.top === window) {
      const url = URL.createObjectURL(new Blob([text], { type: 'application/json' }))
      const a = document.createElement('a')
      a.href = url
      a.download = `cpr-sentinel-snapshot-${new Date().toISOString().slice(0, 10)}.json`
      a.click()
      setTimeout(() => URL.revokeObjectURL(url), 1000)
    }
    emit('notice', '全量快照已导出（含配置、题库、健康色条与全部生命周期沉淀档案）。')
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
}

async function copySnapshot() {
  const ok = await copyText(exportedSnapshot.value)
  if (ok) {
    emit('notice', '全量快照 JSON 已复制到剪贴板。')
  } else {
    emit('error', '复制失败，请手动全选下方文本框复制。')
  }
}

onMounted(load)
</script>

<template>
  <div class="view lifecycle-view">
    <section class="overview overview-history" aria-label="生命周期沉淀概览">
      <button type="button" class="ov-tile ov-filter tone-primary" :class="{ active: stageFilter === 'active' }" @click="stageFilter = 'active'">
        <span class="ov-head"><span class="ov-icon"><Layers :size="15" /></span><span class="ov-label">正常使用中</span></span>
        <span class="ov-value tabular">{{ data.summary.active }}</span>
        <span class="ov-foot">全部沉淀 {{ data.summary.total }} · 已删除归档 {{ data.summary.archived }}（永不删除）</span>
      </button>
      <div class="ov-tile ov-status tone-success">
        <span class="ov-head"><span class="ov-icon"><DollarSign :size="15" /></span><span class="ov-label">累计总产出</span></span>
        <span class="ov-value tabular">{{ fmtUsd(data.summary.totalOutputUsd) }}</span>
        <span class="ov-foot">{{ fmtTokens(data.summary.totalTokens) }} Token · {{ data.summary.totalRequests.toLocaleString() }} 次请求</span>
      </div>
      <div class="ov-tile ov-status">
        <span class="ov-head"><span class="ov-icon"><TrendingUp :size="15" /></span><span class="ov-label">综合回本倍数</span></span>
        <span class="ov-value tabular" :class="data.summary.overallRoi != null && data.summary.overallRoi >= 1 ? 'text-ok' : ''">
          {{ data.summary.overallRoi == null ? '未填成本' : `${data.summary.overallRoi.toFixed(2)}x` }}
        </span>
        <span class="ov-foot">累计投入 {{ fmtUsd(data.summary.totalCostUsd || 0) }}（CNY 按 {{ data.cnyPerUsd || 7.2 }} 折算）</span>
      </div>
      <button type="button" class="ov-tile ov-filter" :class="{ active: stageFilter==='archived' }" @click="stageFilter = stageFilter === 'archived' ? 'active' : 'archived'">
        <span class="ov-head"><span class="ov-icon"><Archive :size="15" /></span><span class="ov-label">已删除归档 / 正常率</span></span>
        <span class="ov-value tabular">{{ data.summary.archived }} 个</span>
        <span class="ov-foot">全池平均正常占比 {{ data.summary.avgNormalRatio == null ? '—' : `${data.summary.avgNormalRatio.toFixed(1)}%` }} · 点击筛归档</span>
      </button>
    </section>

    <section class="panel list-panel">
      <div class="list-toolbar">
        <div class="list-filters">
          <ZInput v-model="search" class="list-search" placeholder="搜索邮箱、名称、地区、代理、批次或备注" clearable aria-label="搜索生命周期档案"><template #prefix><Search :size="15" /></template></ZInput>
          <div class="seg-toggle stage-tabs" role="tablist" aria-label="沉淀状态切换">
            <button type="button" role="tab" :aria-selected="stageFilter === 'active'" :class="{ active: stageFilter === 'active' }" @click="stageFilter = 'active'">
              正常使用中 <span class="tab-cnt tabular">{{ data.summary.active }}</span>
            </button>
            <button type="button" role="tab" :aria-selected="stageFilter === 'archived'" :class="{ active: stageFilter === 'archived' }" @click="stageFilter = 'archived'">
              已删除归档 <span class="tab-cnt tabular">{{ data.summary.archived }}</span>
            </button>
            <button type="button" role="tab" :aria-selected="stageFilter === ''" :class="{ active: stageFilter === '' }" @click="stageFilter = ''">
              全部 <span class="tab-cnt tabular">{{ data.summary.total }}</span>
            </button>
          </div>
          <ZSelect v-model="planFilter" class="list-filter" :options="planOptions" aria-label="套餐筛选" />
          <ZSelect v-model="regionFilter" class="list-filter" :options="regionOptions" aria-label="地区筛选" />
        </div>
        <div class="list-actions">
          <ZButton :disabled="busy" @click="importOpen = true"><template #icon><Upload :size="15" /></template>导入迁移 / 快照</ZButton>
          <ZButton :disabled="busy" @click="exportFullSnapshot"><template #icon><Download :size="15" /></template>导出快照</ZButton>
          <ZButton :disabled="busy" :loading="reconciling" title="比对当前 CPR 账户池：不存在于 CPR 的账号全部归入已删除归档，重复档案自动合并，历史数据永不删除" @click="reconcileNow"><template #icon><ListChecks :size="15" /></template>一键整理</ZButton>
          <ZButton type="primary" :disabled="busy" :loading="busy && !reconciling" @click="syncNow"><template #icon><RefreshCw :size="15" /></template>同步账户与周期</ZButton>
        </div>
      </div>

      <div v-if="stageFilter === 'archived'" class="archived-banner">
        <Archive :size="14" />
        <span>已从 CPR 删除或未在当前 CPR 账户池中的账号均永久归档于此；不需要的历史记录可勾选后手动删除。</span>
      </div>

      <div class="selection-bar" :class="{ 'has-selection': selectedProfiles.length }">
        <ZCheckbox
          :model-value="allFilteredSelected"
          :disabled="!filtered.length || busy"
          :label="allFilteredSelected ? '取消全选' : `全选当前列表（${filtered.length}）`"
          @change="selectAllFiltered"
        />
        <span class="selection-count">已选 <b>{{ selectedProfiles.length }}</b> 个 · 当前显示 <b>{{ filtered.length }}</b> 个</span>
        <ZButton v-if="selectedProfiles.length" size="small" variant="text" @click="selectedIds = []">清空选择</ZButton>
        <span class="selection-tail">
          <ZButton
            type="danger"
            variant="plain"
            size="small"
            :disabled="busy || !selectedProfiles.length"
            @click="openDeleteConfirm(selectedProfiles)"
          >
            <template #icon><Trash2 :size="13" /></template>删除所选（{{ selectedProfiles.length }}）
          </ZButton>
          <ZButton
            type="danger"
            variant="text"
            size="small"
            :disabled="busy || !data.profiles.length"
            title="清空全部迁入/历史生命周期数据，并立即按当前 CPR 现存账号重新生成纯净档案"
            @click="resetOpen = true"
          >
            清空并从 CPR 重建
          </ZButton>
        </span>
      </div>

      <div v-if="exportedSnapshot" class="snapshot-box">
        <div class="snapshot-bar">
          <strong>全量快照 JSON（用于换服迁移或灾难恢复，含已删除归档账号）</strong>
          <div class="row-actions">
            <ZButton size="small" @click="copySnapshot"><template #icon><Copy :size="13" /></template>复制 JSON</ZButton>
            <ZButton size="small" variant="text" @click="exportedSnapshot = ''">收起</ZButton>
          </div>
        </div>
        <textarea class="control mono" :value="exportedSnapshot" readonly rows="5" />
      </div>

      <ZTable class="lifecycle-table" :columns="columns" :data="filtered" :row-key="p => p.id" :loading="loading" empty-text="暂无生命周期档案">
        <template #empty>
          <ZEmpty v-if="data.profiles.length" :icon="SearchX" title="没有匹配的档案" description="调整搜索词或筛选条件后再试。" surface="none" class="table-empty" />
          <ZEmpty v-else :icon="Layers" title="暂无生命周期档案" description="点击右上角「同步账户与周期」同步现有 CPR 账号，后台也会每 10 分钟自动沉淀且删号永不删除。" surface="none" class="table-empty" />
        </template>
        <template #select="{row}">
          <ZCheckbox
            :model-value="selectedIds.includes(row.id)"
            :disabled="busy"
            :aria-label="`选择 ${row.email || row.accountName}`"
            @change="selectOne(row.id, $event)"
          />
        </template>
        <template #account="{row}">
          <div class="identity lc-clickable" @click="openDetail(row)">
            <span class="avatar" :class="row.stage === 'archived' ? 'is-archived' : ''" aria-hidden="true">{{ (row.email || row.accountName || '?').slice(0, 1).toUpperCase() }}</span>
            <div>
              <b :title="row.email || row.accountName">{{ row.email || row.accountName }}</b>
              <small class="lc-sub">
                <span class="pill sm" :class="row.stage === 'archived' ? 'tone-neutral' : 'tone-success'">{{ row.stage === 'archived' ? '已删除归档' : '正常使用中' }}</span>
                <span v-if="row.billingRegion" class="pill sm region-tag">{{ row.billingRegion }}</span>
                <span v-if="row.sourceBatch" class="pill sm tone-info">{{ row.sourceBatch }}</span>
              </small>
            </div>
          </div>
        </template>
        <template #plans="{row}">
          <div class="plan-chain">
            <template v-if="row.planHistory.length">
              <template v-for="(step, idx) in row.planHistory.slice(-4)" :key="`${step.plan}-${idx}-${step.at}`">
                <ArrowRight v-if="idx > 0" :size="12" class="chain-arrow" aria-hidden="true" />
                <span class="pill sm plan-pill" :class="planTierClass(step.plan)" :style="planStyle(step.plan)" :title="`${planDisplayName(step.plan)} · ${date(step.at)}`">{{ planDisplayName(step.plan) }}</span>
              </template>
            </template>
            <span v-else class="pill sm plan-pill" :class="planTierClass(row.currentPlan)" :style="planStyle(row.currentPlan)">{{ planDisplayName(row.currentPlan) }}</span>
          </div>
        </template>
        <template #cycle="{row}">
          <div class="cycle-cell tabular" @click="openDetail(row)">
            <template v-if="row.currentCycle">
              <div class="cycle-top">
                <span class="cycle-idx">第{{ row.currentCycle.index }}期</span>
                <strong class="cycle-usd">{{ fmtUsd(row.currentCycle.outputUsd) }}</strong>
                <span v-if="row.currentCycle.roiMultiple != null" class="roi-badge" :class="row.currentCycle.roiMultiple >= 1 ? 'is-profit' : 'is-pending'">
                  {{ row.currentCycle.roiMultiple >= 1 ? `已回本 ${row.currentCycle.roiMultiple.toFixed(1)}x` : `回本 ${Math.round(row.currentCycle.roiMultiple * 100)}%` }}
                </span>
                <span v-else class="roi-badge is-unset">未设成本</span>
              </div>
              <small class="cycle-sub">
                {{ fmtShortDate(row.currentCycle.startAt).slice(5) }}~{{ fmtShortDate(row.currentCycle.endAt).slice(5) }}
                <template v-if="row.currentCycle.cost"> · 成本 {{ fmtCostOrig(row.currentCycle.cost, row.currentCycle.costCurrency) }}</template>
                <template v-if="(row.billingCycles?.length || 0) > 1"> · 共{{ row.billingCycles?.length }}期</template>
              </small>
            </template>
            <template v-else-if="row.overallRoi != null">
              <div class="cycle-top">
                <span class="roi-badge" :class="row.overallRoi >= 1 ? 'is-profit' : 'is-pending'">
                  {{ row.overallRoi >= 1 ? `已回本 ${row.overallRoi.toFixed(1)}x` : `回本 ${Math.round(row.overallRoi * 100)}%` }}
                </span>
              </div>
              <small class="cycle-sub">成本 {{ fmtCostOrig(row.monthlyCost, row.monthlyCostCurrency) }}</small>
            </template>
            <span v-else class="cell-empty">点档案记周期</span>
          </div>
        </template>
        <template #trajectory="{row}">
          <div class="traj-cell">
            <div v-if="row.normalRatio != null" class="traj-bar" :title="`正常 ${fmtDurMs(row.totalNormalMs)} · 降智 ${fmtDurMs(row.totalDegradedMs)} · 切换 ${row.switchCount} 次`">
              <i class="is-normal" :style="{ width: `${row.normalRatio}%` }" />
              <i class="is-degraded" :style="{ width: `${100 - row.normalRatio}%` }" />
            </div>
            <div class="traj-meta tabular">
              <b v-if="row.normalRatio != null" :class="row.normalRatio >= 85 ? 'text-ok' : 'text-warn'">{{ row.normalRatio.toFixed(1) }}% 正常</b>
              <span v-else class="cell-empty">尚无时间线</span>
              <span v-if="row.normalRatio != null">{{ fmtDurMs(row.totalNormalMs) }} / 降智 {{ fmtDurMs(row.totalDegradedMs) }}</span>
            </div>
          </div>
        </template>
        <template #output="{row}">
          <div class="out-cell tabular">
            <strong>{{ fmtUsd(row.totalUsd) }}</strong>
            <small>
              <template v-if="row.output.migratedUsd > 0">迁入 {{ fmtUsd(row.output.migratedUsd) }} + CPR {{ fmtUsd(row.cprUsd) }}</template>
              <template v-else>{{ fmtTokens(row.totalTokens) }} · {{ row.totalRequests }} 次</template>
            </small>
          </div>
        </template>
        <template #meta="{row}">
          <div class="meta-cell">
            <span v-if="row.subscriptionExpiresAt" class="meta-exp tabular">到期 {{ fmtShortDate(row.subscriptionExpiresAt) }}</span>
            <span v-if="row.stage === 'archived' && row.archiveReason" class="meta-reason">{{ row.archiveReason }}</span>
            <span v-if="row.notes" class="meta-note" :title="row.notes">{{ row.notes }}</span>
            <span v-if="!row.subscriptionExpiresAt && !row.archiveReason && !row.notes" class="cell-empty">—</span>
          </div>
        </template>
        <template #actions="{row}">
          <div class="row-actions">
            <ZButton size="small" @click="openDetail(row)">档案</ZButton>
            <button
              type="button"
              class="icon-btn danger"
              :disabled="busy"
              title="删除此生命周期档案"
              :aria-label="`删除 ${row.email || row.accountName}`"
              @click.stop="openDeleteConfirm([row])"
            >
              <Trash2 :size="13" />
            </button>
          </div>
        </template>
      </ZTable>
    </section>

    <!-- Rich Account Lifecycle Archive Dialog -->
    <ViewportDialog v-model="detailOpen" title="账号生命周期档案" width="58rem">
      <div v-if="detailLoading && !activeProfile" class="lc-loading">正在加载生命周期档案与周期产额…</div>
      <div v-else-if="activeProfile && detail" class="lc-archive">
        <!-- 1. Identity & Milestones Header Card -->
        <section class="arc-card arc-header">
          <div class="arc-head-top">
            <div class="arc-ident">
              <div class="arc-title-row">
                <h3>{{ activeProfile.accountName || activeProfile.email || activeProfile.id }}</h3>
                <span class="mono arc-id">{{ activeProfile.cprAccountId ? `#${activeProfile.cprAccountId}` : activeProfile.id.slice(0, 12) }}</span>
                <span class="pill sm tone-info">{{ activeProfile.provider || 'openai' }}</span>
                <span class="pill sm plan-pill" :class="planTierClass(activeProfile.currentPlan)" :style="planStyle(activeProfile.currentPlan)">{{ planDisplayName(activeProfile.currentPlan) }}</span>
                <span v-if="activeProfile.sourceBatch" class="pill sm tone-warning">{{ activeProfile.sourceBatch }}</span>
              </div>
              <div class="arc-meta-row">
                <span>{{ activeProfile.email || '未记录邮箱' }}</span>
                <span>代理：<b>{{ activeProfile.snapshotProxyName || '直连' }}</b></span>
                <span class="arc-groups">
                  分组快照：
                  <template v-if="activeProfile.snapshotGroups?.length">
                    <span v-for="(g, i) in activeProfile.snapshotGroups" :key="i" class="mini-tag">{{ g }}</span>
                  </template>
                  <b v-else>无分组</b>
                </span>
              </div>
            </div>
            <div class="arc-status-pills">
              <span class="pill" :class="activeProfile.stage === 'archived' ? 'tone-neutral' : 'tone-success'">
                {{ activeProfile.stage === 'archived' ? '已删除归档（数据永久沉淀）' : '正常使用中' }}
              </span>
              <span class="pill tone-info tabular">
                {{ activeProfile.survivalDays.toFixed(1) }} 天 · 活跃 {{ activeProfile.activeDays }} 天
              </span>
              <span v-if="activeProfile.currentHealthState !== 'unknown'" class="pill" :class="healthTone(activeProfile.currentHealthState)">
                {{ healthLabel(activeProfile.currentHealthState) }}
              </span>
            </div>
          </div>

          <div class="arc-milestones">
            <div v-for="m in milestones" :key="m.label" class="ms-cell">
              <span class="ms-label">{{ m.label }}</span>
              <b class="ms-val tabular" :title="m.value">{{ m.value }}</b>
            </div>
          </div>
        </section>

        <!-- 2. Billing Cycles & Break-Even ROI Card -->
        <section class="arc-card">
          <div class="arc-sec-head">
            <h4><Calendar :size="15" />充值周期产额与回本分析</h4>
            <div class="row-actions">
              <ZButton size="small" :loading="detailLoading" :disabled="busy" @click="refreshCyclesNow"><template #icon><RefreshCw :size="13" /></template>刷新周期产额</ZButton>
              <ZButton size="small" type="primary" :disabled="busy" @click="openNewCycle"><template #icon><Plus :size="13" /></template>新增充值周期</ZButton>
            </div>
          </div>
          <div class="arc-sub-pill tabular">
            共 <b>{{ detail.cycles.length }}</b> 期 · 周期累计产出 <b class="text-ok">{{ fmtUsd(totalCyclesOutputUsd) }}</b>
            <template v-if="totalCyclesCostUsd > 0">
              · 总投入 <b>{{ fmtUsd(totalCyclesCostUsd) }}</b>
              · 综合回本 <b :class="totalCyclesRoi && totalCyclesRoi >= 1 ? 'text-ok' : 'text-warn'">{{ totalCyclesRoi?.toFixed(2) }}x</b>
            </template>
          </div>

          <!-- Inline Billing Cycle Editor -->
          <div v-if="cycleEditorOpen" class="inline-editor">
            <div class="ie-grid">
              <div class="field"><span class="field-label">套餐</span><ZSelect v-model="cyclePlan" :options="PLAN_OPTIONS" /></div>
              <div class="field"><span class="field-label">开始日期</span><input v-model="cycleStartDate" type="date" class="control"></div>
              <div class="field"><span class="field-label">结束 / 到期日期</span><input v-model="cycleEndDate" type="date" class="control"></div>
              <div class="field"><span class="field-label">投入成本</span><ZInput v-model="cycleCost" placeholder="如 140 或 20" /></div>
              <div class="field"><span class="field-label">成本币种</span><ZSelect v-model="cycleCurrency" :options="CURRENCY_OPTIONS" /></div>
              <div class="field"><span class="field-label">备注</span><ZInput v-model="cycleNote" placeholder="如：首月土区 / 第2月续订" /></div>
              <div class="field span-all">
                <span class="field-label">充值地区</span>
                <div class="chip-row">
                  <button v-for="r in effectiveRegionPresets" :key="r" type="button" class="quick-chip" :class="{ active: cycleRegion === r }" @click="cycleRegion = cycleRegion === r ? '' : r">{{ r }}</button>
                  <input v-model="cycleRegion" class="control chip-input" placeholder="自定义地区（1-20字）" maxlength="20">
                </div>
              </div>
            </div>
            <div class="ie-actions">
              <ZButton size="small" @click="cycleEditorOpen = false">取消</ZButton>
              <ZButton size="small" type="primary" :loading="busy" @click="saveCycle">保存并拉取该期产额</ZButton>
            </div>
          </div>

          <div v-if="detail.cycles.length" class="cycle-list">
            <div v-for="c in [...detail.cycles].reverse()" :key="c.id" class="cycle-row" :class="{ 'is-current': c.isCurrent }">
              <div class="cy-left">
                <div class="cy-head">
                  <span class="cy-idx">第 {{ c.index }} 期</span>
                  <span v-if="c.isCurrent" class="tag-now">当期</span>
                  <span class="pill sm plan-pill" :class="planTierClass(c.plan)" :style="planStyle(c.plan)">{{ planDisplayName(c.plan) }}</span>
                  <span v-if="c.region" class="pill sm region-tag">{{ c.region }}</span>
                  <span class="mono cy-dates tabular">{{ fmtShortDate(c.startAt) }} ~ {{ fmtShortDate(c.endAt) }}</span>
                  <span v-if="c.note" class="cy-note">· {{ c.note }}</span>
                </div>
                <div class="cy-progress-wrap">
                  <div class="cy-progress-track">
                    <i
                      class="cy-progress-fill"
                      :class="c.roiMultiple != null && c.roiMultiple >= 1 ? 'is-profit' : 'is-pending'"
                      :style="{ width: `${c.roiMultiple == null ? (c.outputUsd > 0 ? 100 : 0) : Math.min(100, Math.max(4, Math.round(c.roiMultiple * 100)))}%` }"
                    />
                  </div>
                  <span class="cy-meta tabular">
                    请求 {{ c.requests.toLocaleString() }} 次 · {{ fmtTokens(c.tokens) }} Token
                    <template v-if="c.costUsd"> · 折合成本 {{ fmtUsd(c.costUsd) }}</template>
                  </span>
                </div>
              </div>
              <div class="cy-right tabular">
                <div class="cy-nums">
                  <div class="cy-output">
                    <span>周期产额</span>
                    <strong>{{ fmtUsd(c.outputUsd) }}</strong>
                  </div>
                  <div class="cy-cost">
                    <span>投入成本</span>
                    <b>{{ fmtCostOrig(c.cost, c.costCurrency) }}</b>
                  </div>
                  <div class="cy-roi">
                    <span v-if="c.roiMultiple != null" class="roi-badge lg" :class="c.roiMultiple >= 1 ? 'is-profit' : 'is-pending'">
                      {{ c.roiMultiple >= 1 ? `已回本 ${c.roiMultiple.toFixed(2)}x` : `回本中 ${Math.round(c.roiMultiple * 100)}%` }}
                    </span>
                    <span v-else class="roi-badge lg is-unset">未设成本</span>
                    <small v-if="c.netUsd != null" :class="c.netUsd >= 0 ? 'text-ok' : 'text-warn'">
                      {{ c.netUsd >= 0 ? `净赚 +${fmtUsd(c.netUsd)}` : `还差 ${fmtUsd(Math.abs(c.netUsd))}` }}
                    </small>
                  </div>
                </div>
                <div class="cy-ops">
                  <button type="button" class="icon-btn" title="编辑此周期" @click="openEditCycle(c)"><Pencil :size="13" /></button>
                  <button type="button" class="icon-btn danger" title="删除此周期" @click="deleteCycle(c)"><Trash2 :size="13" /></button>
                </div>
              </div>
            </div>
          </div>
          <div v-else class="arc-empty">
            尚未生成充值周期（同步到付费账号到期日后自动建期，也可点击右上角「新增充值周期」手工录入历史/当前充值周期来核算回本）。
          </div>
        </section>

        <!-- 3. Full Lifecycle Journey Card: Plan Evolution + Dual-Track Daily Grid + Mainline Phases -->
        <section class="arc-card">
          <div class="arc-sec-head">
            <h4>全生命周期轨迹（套餐升级与智商过程）</h4>
            <ZButton v-if="!editingPlans" size="small" @click="startEditPlans">编辑套餐历程</ZButton>
          </div>

          <!-- Part A: Plan Upgrade Path -->
          <div class="arc-subsec">
            <div class="subsec-label">套餐升级历程</div>
            <div v-if="!editingPlans && detail.planJourney.length" class="journey-chain">
              <template v-for="(st, idx) in detail.planJourney" :key="`${st.plan}-${idx}-${st.at}`">
                <span v-if="idx > 0" class="journey-arrow">→</span>
                <div class="stage-box" :class="{ 'is-current': st.isCurrent }">
                  <div class="stage-box-top">
                    <i class="stage-dot" :style="{ background: planDotColor(st.plan) }" />
                    <b>{{ planDisplayName(st.plan) }}</b>
                    <span v-if="st.isCurrent" class="tag-now">当前</span>
                    <span class="stage-dur tabular">{{ fmtDurMs(st.durationMs) }}</span>
                    <span v-if="st.outputUsd > 0" class="stage-usd tabular">{{ fmtUsd(st.outputUsd) }}</span>
                  </div>
                  <div class="stage-box-sub tabular">
                    {{ fmtShortDate(st.at) }}<template v-if="st.end"> ~ {{ fmtShortDate(st.end) }}</template>
                    <template v-if="st.note"> · {{ st.note }}</template>
                  </div>
                </div>
              </template>
              <template v-if="activeProfile.stage === 'archived'">
                <span class="journey-arrow">→</span>
                <div class="stage-box is-archived">
                  <div class="stage-box-top"><b>{{ activeProfile.archiveReason || '已删除归档' }}</b></div>
                  <div class="stage-box-sub tabular">{{ fmtShortDate(activeProfile.archivedAt) }}</div>
                </div>
              </template>
            </div>
            <div v-else-if="!editingPlans" class="arc-empty">暂无套餐阶段记录，可点击右上角「编辑套餐历程」补录。</div>

            <!-- Inline Plan History Editor -->
            <div v-if="editingPlans" class="inline-editor">
              <div class="preset-bar">
                <ZButton size="small" @click="applyPlanPreset(['free', 'plus', 'pro200'])">预设 Free → Plus → Pro 200</ZButton>
                <ZButton size="small" @click="applyPlanPreset(['free', 'plus', 'pro500'])">预设 Free → Plus → Pro 500</ZButton>
                <ZButton size="small" @click="applyPlanPreset(['plus', 'free'])">预设 Plus → 到期 Free</ZButton>
                <ZButton size="small" @click="planDraft.push({ plan: 'plus', at: fmtShortDate(Date.now()), note: '' })">+ 添加阶段</ZButton>
              </div>
              <div class="plan-draft-rows">
                <div v-for="(row, idx) in planDraft" :key="idx" class="plan-draft-row">
                  <ZSelect v-model="row.plan" :options="PLAN_OPTIONS" class="pd-plan" />
                  <input v-model="row.at" type="date" class="control pd-date">
                  <ZInput v-model="row.note" placeholder="备注（如：升级卡 / 满9天升Pro）" class="pd-note" />
                  <button type="button" class="icon-btn danger" @click="planDraft.splice(idx, 1)">×</button>
                </div>
              </div>
              <div class="ie-actions">
                <ZButton size="small" @click="editingPlans = false">取消</ZButton>
                <ZButton size="small" type="primary" :loading="busy" @click="savePlanHistory">保存套餐历程</ZButton>
              </div>
            </div>
          </div>

          <!-- Part B: Dual-Track Daily Calendar Grid -->
          <div v-if="detail.dailyHealth.length" class="arc-subsec border-top">
            <div class="dual-head">
              <span class="subsec-label">双轨日历视图（上轨：套餐 · 下轨：每日智商）</span>
              <span v-if="activeDailyCell" class="dual-readout tabular">{{ formatDailyReadout(activeDailyCell) }}</span>
            </div>
            <div class="dual-tracks">
              <div class="track-plan">
                <div
                  v-for="cell in detail.dailyHealth"
                  :key="`p-${cell.date}`"
                  class="tp-cell"
                  :class="{ active: hoveredDayDate === cell.date }"
                  :style="{ background: planDotColor(cell.planType) }"
                  @mouseenter="hoveredDayDate = cell.date"
                  @click="hoveredDayDate = cell.date"
                />
              </div>
              <div class="track-iq">
                <button
                  v-for="cell in detail.dailyHealth"
                  :key="`iq-${cell.date}`"
                  type="button"
                  class="ti-cell"
                  :class="[`st-${cell.status}`, { active: hoveredDayDate === cell.date }]"
                  :aria-label="formatDailyReadout(cell)"
                  @mouseenter="hoveredDayDate = cell.date"
                  @focus="hoveredDayDate = cell.date"
                  @click="hoveredDayDate = cell.date"
                />
              </div>
              <div v-if="displayedSegments.length" class="track-continuous">
                <span
                  v-for="(seg, idx) in displayedSegments"
                  :key="`c-${idx}`"
                  class="tc-span"
                  :class="seg.state === 'degraded' ? 'is-degraded' : 'is-normal'"
                  :style="{ flexGrow: Math.max(0.02, seg.weight) }"
                  :title="`${seg.state === 'degraded' ? '降智' : '正常'} ${seg.durText} · ${seg.rounds} 轮`"
                />
              </div>
              <div class="dual-axis">
                <span class="tabular">{{ detail.dailyHealth[0]?.label }}</span>
                <div class="dual-legend">
                  <span><i class="lg-dot st-normal" />全天正常</span>
                  <span><i class="lg-dot st-mixed" />部分降智/波动</span>
                  <span><i class="lg-dot st-degraded" />主要降智</span>
                  <span><i class="lg-dot st-none" />未检测</span>
                </div>
                <span class="tabular">{{ detail.dailyHealth[detail.dailyHealth.length - 1]?.label }}</span>
              </div>
            </div>
          </div>

          <!-- Part C: Mainline Normal / Degraded Segments -->
          <div class="arc-subsec border-top">
            <div class="mainline-head">
              <div class="ml-title">
                <span class="subsec-label">正常 / 降智主线阶段</span>
                <span v-if="activeProfile.currentHealthState !== 'unknown'" class="pill sm" :class="healthTone(activeProfile.currentHealthState)">{{ healthLabel(activeProfile.currentHealthState) }}</span>
                <span v-if="activeProfile.billingRegion" class="pill sm region-tag">{{ activeProfile.billingRegion }}</span>
              </div>
              <div v-if="detail.rawSegments.length" class="seg-toggle">
                <button type="button" :class="{ active: timelineMode === 'merged' }" @click="timelineMode = 'merged'">主线视图（合并 &lt;1h 抖动 · {{ detail.mergedSegments.length }} 段）</button>
                <button type="button" :class="{ active: timelineMode === 'raw' }" @click="timelineMode = 'raw'">原始明细（{{ detail.rawSegments.length }} 段）</button>
              </div>
            </div>

            <div class="ml-kpis tabular">
              <div class="ml-kpi is-ok"><span>累计正常时长</span><b>{{ fmtDurMs(activeProfile.totalNormalMs) }}</b></div>
              <div class="ml-kpi is-bad"><span>累计降智时长</span><b>{{ fmtDurMs(activeProfile.totalDegradedMs) }}</b></div>
              <div class="ml-kpi"><span>正常时长占比</span><b class="text-accent">{{ activeProfile.normalRatio == null ? '—' : `${activeProfile.normalRatio.toFixed(2)}%` }}</b></div>
              <div class="ml-kpi"><span>状态切换 / 段数</span><b>{{ Math.max(0, displayedSegments.length - 1) }} 次（共 {{ displayedSegments.length }} 段）</b></div>
            </div>

            <div v-if="displayedSegments.length" class="seg-list">
              <div v-for="(seg, idx) in displayedSegments" :key="`seg-${idx}`" class="seg-row">
                <div class="seg-row-left">
                  <span class="pill sm" :class="seg.state === 'degraded' ? 'tone-danger' : 'tone-success'">{{ seg.state === 'degraded' ? '降智' : '正常' }}</span>
                  <span class="mono tabular seg-time">{{ fmtShortDateTime(seg.start) }} ~ {{ seg.isCurrent ? '至今' : fmtShortDateTime(seg.end || seg.last) }}</span>
                  <span v-if="seg.isCurrent" class="tag-now">当前</span>
                </div>
                <div class="seg-row-right tabular">
                  <div class="seg-mini-bar"><i :class="seg.state === 'degraded' ? 'is-degraded' : 'is-normal'" :style="{ width: `${Math.min(100, Math.max(8, Math.round(seg.weight * 100)))}%` }" /></div>
                  <b class="seg-dur">{{ seg.durText }}</b>
                  <span class="seg-rounds">{{ seg.rounds }} 轮<template v-if="seg.absorbedJitters"> · 含 {{ seg.absorbedJitters }} 次抖动</template></span>
                </div>
              </div>
            </div>
            <div v-else class="arc-empty">暂无正常/降智分段记录，账号完成智商检测后自动生成。</div>

            <!-- Compact recent bars + pass rate strip -->
            <div class="bars-strip">
              <div class="bars-left">
                <span class="subsec-label">最近智商色条：</span>
                <div v-if="activeProfile.recentBars?.length" class="mini-bars">
                  <button
                    v-for="(b, idx) in [...activeProfile.recentBars].reverse()"
                    :key="`${b.at}-${idx}`"
                    type="button"
                    class="mbar"
                    :class="`is-${b.outcome}`"
                    @mouseenter="hoverRecentBar($event, b, idx, activeProfile.recentBars.length)"
                    @mouseleave="hideProbeTooltip"
                  />
                </div>
                <span v-else class="cell-empty">暂无探测色条</span>
              </div>
              <div class="bars-right tabular">
                <span>智商通过率：<b class="text-ok">{{ activeProfile.probePassRate == null ? '—' : `${activeProfile.probePassRate.toFixed(2)}%` }}</b></span>
                <span>当前连续正常：<b class="text-accent">{{ (activeProfile.currentStreakMs / 86_400_000).toFixed(1) }} 天</b></span>
                <span v-if="activeProfile.lastDegradedAt">最近降智：<b>{{ fmtShortDateTime(activeProfile.lastDegradedAt) }}</b></span>
              </div>
            </div>
          </div>
        </section>

        <!-- 4. Same-Email Related Profiles -->
        <section v-if="detail.relatedProfiles.length" class="arc-card arc-related">
          <div class="arc-sec-head">
            <h4>同邮箱历史服役记录（{{ activeProfile.email }}）</h4>
            <span class="cell-empty">点击切换查看其他服役周期</span>
          </div>
          <div class="related-list">
            <button v-for="rel in detail.relatedProfiles" :key="rel.id" type="button" class="rel-chip" @click="switchDetailAccount(rel.id)">
              <b>{{ rel.accountName }}</b>
              <span class="pill sm" :class="rel.stage === 'archived' ? 'tone-neutral' : 'tone-success'">{{ rel.stage === 'archived' ? (rel.archiveReason || '已归档') : '正常使用中' }}</span>
              <span class="tabular">{{ rel.survivalDays.toFixed(1) }} 天 · {{ fmtUsd(rel.totalUsd) }}</span>
            </button>
          </div>
        </section>

        <!-- 5. Time-Range Usage & Reliability Breakdown -->
        <section class="arc-range-block">
          <div class="range-bar">
            <div class="range-pills">
              <button
                v-for="opt in RANGE_OPTIONS"
                :key="opt.value"
                type="button"
                class="range-pill"
                :class="{ active: detailRange === opt.value }"
                @click="selectRange(opt.value)"
              >
                {{ opt.label }}
              </button>
            </div>
            <div v-if="detailRange === 'custom'" class="custom-range">
              <input v-model="customStartDate" type="date" class="control sm">
              <span>~</span>
              <input v-model="customEndDate" type="date" class="control sm">
              <ZButton size="small" @click="selectRange('custom')">查询</ZButton>
            </div>
          </div>

          <div class="stats-grid tabular">
            <div class="stat-card">
              <div class="sc-head"><span>官方标准产额</span><span class="mini-tag">{{ detail.rangeStats.source === 'cpr' ? 'CPR 实时' : detail.rangeStats.source === 'merged' ? 'CPR + 沉淀' : '本地沉淀' }}</span></div>
              <div class="sc-big text-ok">{{ fmtUsd(detail.rangeStats.usd) }}</div>
              <div class="sc-kv"><span>累计投入折合</span><b>{{ activeProfile.totalCostUsd > 0 ? fmtUsd(activeProfile.totalCostUsd) : '未填成本' }}</b></div>
              <div class="sc-kv">
                <span>综合回本倍数</span>
                <b :class="activeProfile.overallRoi != null && activeProfile.overallRoi >= 1 ? 'text-ok' : ''">
                  {{ activeProfile.overallRoi == null ? '—' : `${activeProfile.overallRoi.toFixed(2)}x` }}
                </b>
              </div>
            </div>

            <div class="stat-card">
              <div class="sc-head">
                <span>Token 构成</span>
                <span v-if="detail.rangeStats.cacheHitRate != null" class="pill sm tone-info">缓存命中率 {{ detail.rangeStats.cacheHitRate.toFixed(2) }}%</span>
              </div>
              <div class="sc-big">{{ fmtTokens(detail.rangeStats.totalTokens) }}</div>
              <div class="sc-two">
                <div><span>输入 Input</span><b>{{ fmtTokens(detail.rangeStats.inputTokens) }}</b></div>
                <div><span>输出 Output</span><b>{{ fmtTokens(detail.rangeStats.outputTokens) }}</b></div>
                <div><span>缓存读取</span><b>{{ fmtTokens(detail.rangeStats.cachedTokens) }}</b></div>
                <div><span>缓存写入</span><b>{{ fmtTokens(detail.rangeStats.cacheWriteTokens) }}</b></div>
              </div>
            </div>

            <div class="stat-card">
              <div class="sc-head"><span>有效成功率（不含 429）</span></div>
              <div class="sc-big text-ok">{{ detail.rangeStats.effectiveSuccessRate == null ? '—' : `${detail.rangeStats.effectiveSuccessRate.toFixed(2)}%` }}</div>
              <div class="sc-kv"><span>总成功率（含 429）</span><b>{{ detail.rangeStats.totalSuccessRate == null ? '—' : `${detail.rangeStats.totalSuccessRate.toFixed(2)}%` }}</b></div>
              <div class="sc-kv"><span>成功 / 总请求</span><b>{{ detail.rangeStats.succeeded }} / {{ detail.rangeStats.requests }}</b></div>
              <div class="sc-kv"><span>平均 TTFT / 总耗时</span><b>{{ fmtMsSec(detail.rangeStats.avgTtftMs) }} / {{ fmtMsSec(detail.rangeStats.avgLatencyMs) }}</b></div>
            </div>

            <div class="stat-card">
              <div class="sc-head"><span>上游错误拆解</span><b>{{ detail.rangeStats.failed }}</b></div>
              <div class="err-grid">
                <div><span>403</span><b>{{ detail.rangeStats.errors.e403 }}</b></div>
                <div><span>503/529</span><b>{{ detail.rangeStats.errors.e503 }}</b></div>
                <div><span>401</span><b>{{ detail.rangeStats.errors.e401 }}</b></div>
                <div><span>429</span><b>{{ detail.rangeStats.errors.e429 }}</b></div>
                <div><span>5xx</span><b>{{ detail.rangeStats.errors.e5xx }}</b></div>
                <div><span>Other</span><b>{{ detail.rangeStats.errors.other }}</b></div>
              </div>
            </div>
          </div>
        </section>

        <!-- 6. Events & Review Notes -->
        <section class="arc-card">
          <div class="arc-sec-head">
            <h4>生命周期事件时间线（{{ filteredEvents.length }}）</h4>
            <div class="seg-toggle">
              <button type="button" :class="{ active: eventFilter === 'all' }" @click="eventFilter = 'all'">全部</button>
              <button type="button" :class="{ active: eventFilter === 'plan' }" @click="eventFilter = 'plan'">套餐与周期</button>
              <button type="button" :class="{ active: eventFilter === 'degradation' }" @click="eventFilter = 'degradation'">降智与恢复</button>
              <button type="button" :class="{ active: eventFilter === 'ops' }" @click="eventFilter = 'ops'">归档与运维</button>
            </div>
          </div>
          <ol v-if="filteredEvents.length" class="lc-events-list">
            <li v-for="(ev, idx) in filteredEvents" :key="`${ev.at}-${idx}`">
              <span class="ev-dot" :class="`kind-${ev.kind}`" />
              <div class="ev-body">
                <strong>{{ ev.title }}</strong>
                <span v-if="ev.detail" class="ev-detail">{{ ev.detail }}</span>
              </div>
              <time class="tabular">{{ date(ev.at) }}</time>
            </li>
          </ol>
          <div v-else class="arc-empty">当前分类下暂无事件记录。</div>
        </section>

        <section class="arc-card">
          <div class="arc-sec-head"><h4>复盘与资产档案</h4></div>
          <div class="lc-grid">
            <div class="field"><span class="field-label">来源批次</span><ZInput v-model="editBatch" placeholder="如：2026-12 土区批" /></div>
            <div class="field"><span class="field-label">沉淀状态</span><ZSelect v-model="editStage" :options="STAGE_EDIT_OPTIONS" /></div>
            <div class="field"><span class="field-label">默认月费（新周期自动继承）</span><ZInput v-model="editCost" placeholder="可选数值，如 140" /></div>
            <div class="field"><span class="field-label">币种</span><ZSelect v-model="editCurrency" :options="CURRENCY_OPTIONS" /></div>
            <div class="field"><span class="field-label">注册日期</span><input v-model="editRegistered" type="date" class="control"></div>
            <div class="field"><span class="field-label">订阅到期日期</span><input v-model="editExpires" type="date" class="control"></div>
            <div class="field"><span class="field-label">充值账单地区</span><ZInput v-model="editRegion" placeholder="如：土区 / 菲区 / 美区" /></div>
            <div class="field"><span class="field-label">归档原因</span><ZInput v-model="editReason" placeholder="如：封号 / 到期弃用 / 已从 CPR 删除" /></div>
            <div class="field span-all"><span class="field-label">复盘备注</span><textarea v-model="editNotes" class="control" rows="2" placeholder="记录购买来源、升级过程、代理或卡段复盘经验" /></div>
          </div>
        </section>
      </div>
      <template #footer>
        <div class="dlg-footer-between">
          <ZButton
            v-if="activeProfile"
            type="danger"
            variant="plain"
            :disabled="busy"
            @click="openDeleteConfirm([activeProfile])"
          >
            <template #icon><Trash2 :size="14" /></template>删除档案
          </ZButton>
          <div class="row-actions">
            <ZButton @click="detailOpen = false">关闭</ZButton>
            <ZButton type="primary" :loading="busy" :disabled="busy || !activeProfile" @click="saveDetail">保存档案</ZButton>
          </div>
        </div>
      </template>
    </ViewportDialog>

    <!-- Delete Lifecycle Profiles Confirmation Dialog -->
    <ViewportDialog v-model="deleteOpen" title="删除生命周期档案" width="32rem">
      <div class="del-dlg">
        <p class="del-lead">
          确认永久删除以下 <b>{{ deleteTargets.length }}</b> 个生命周期档案？（合计历史产出 <b class="tabular">{{ fmtUsd(deleteTotalUsd) }}</b>）
        </p>
        <div class="del-chips">
          <span v-for="item in deleteTargets.slice(0, 8)" :key="item.id" class="del-chip">
            {{ item.email || item.accountName }}
          </span>
          <span v-if="deleteTargets.length > 8" class="del-chip muted">另 {{ deleteTargets.length - 8 }} 个</span>
        </div>
        <div class="notice tone-warning">
          <span>
            此操作仅删除哨兵中沉淀的生命周期历史记录，<b>不会删除或影响 CPR 中的账号</b>。
            <template v-if="deleteActiveCount > 0">其中有 {{ deleteActiveCount }} 个仍在 CPR 账户池中，下次同步会自动新建空白档案（不含已删历史基线）。</template>
          </span>
        </div>
      </div>
      <template #footer>
        <ZButton :disabled="busy" @click="deleteOpen = false">取消</ZButton>
        <ZButton type="danger" :loading="busy" :disabled="busy || !deleteTargets.length" @click="confirmDeleteProfiles">
          确认删除（{{ deleteTargets.length }}）
        </ZButton>
      </template>
    </ViewportDialog>

    <!-- Reset All Lifecycle Data & Rebuild from CPR Confirmation Dialog -->
    <ViewportDialog v-model="resetOpen" title="清空并从 CPR 重新建立生命周期" width="32rem">
      <div class="del-dlg">
        <p class="del-lead">
          将清空全部 <b>{{ data.summary.total }}</b> 条现有生命周期档案（包括迁入的历史产额、已删除归档与手工备注），并立即按当前 CPR 现存账号与 CPR 实时用量/健康轨迹重新建立纯净档案。
        </p>
        <div class="notice tone-warning">
          <span>
            此操作<b>不会影响 CPR 中的任何账号、分组、并发或探针配置</b>，仅重置「生命周期」历史档案为纯 CPR 数据。如需备份可先点「导出快照」。
          </span>
        </div>
      </div>
      <template #footer>
        <ZButton :disabled="busy" @click="resetOpen = false">取消</ZButton>
        <ZButton type="danger" :loading="resetting" :disabled="busy" @click="confirmResetAll">
          确认清空并重建
        </ZButton>
      </template>
    </ViewportDialog>

    <!-- Migration & Snapshot Import Dialog -->
    <ViewportDialog v-model="importOpen" title="导入旧数据迁移包 / 全量快照" width="42rem">
      <div class="mig-dlg">
        <p class="help">支持导入两种 JSON：① 由 <code>scripts/export_from_sub2api.py</code> 导出的 <code>sentinel-migration-v1.json</code>（按 <code>chatgpt_account_id</code> 与邮箱自动匹配 CPR 账号，已删老号自动落归档）；② 本插件导出的 <code>cpr-sentinel-snapshot-*.json</code> 全量快照。</p>
        <input type="file" accept=".json,application/json" class="control" @change="onImportFile">
        <div v-if="migrationPreview" class="mig-preview">
          <div class="notice tone-info"><CircleCheck :size="15" /><span>共解析 <b>{{ migrationPreview.totalAccounts }}</b> 个历史账号：匹配 CPR 现存账号 <b>{{ migrationPreview.matchedActive }}</b> 个，自动归档老账号 <b>{{ migrationPreview.archivedOnly }}</b> 个，题库 <b>{{ migrationPreview.probeCasesCount }}</b> 道，历史累计产出 <b>${{ migrationPreview.totalMigratedUsd.toFixed(2) }}</b>。</span></div>
          <div v-if="migrationPreview.samples.length" class="mig-samples">
            <div v-for="(s, i) in migrationPreview.samples" :key="i" class="mig-row">
              <span>{{ s.email || s.accountName }}</span>
              <span class="pill sm" :class="s.matchedCprId ? 'tone-success' : 'tone-neutral'">{{ s.matchedCprId ? '匹配现存账号' : '归档保留' }}</span>
              <b class="tabular">${{ s.migratedUsd.toFixed(2) }}</b>
            </div>
          </div>
        </div>
        <div v-else-if="snapshotSummary" class="notice tone-warning">
          <span>检测到全量快照：包含 <b>{{ snapshotSummary.healthCount }}</b> 个健康色条档案与 <b>{{ snapshotSummary.lifecycleCount }}</b> 个生命周期档案（导出时间：{{ date(snapshotSummary.exportedAt) }}）。导入将恢复全部配置与档案。</span>
        </div>
      </div>
      <template #footer>
        <ZButton @click="importOpen = false">取消</ZButton>
        <ZButton type="primary" :disabled="busy || !importPayload" :loading="busy" @click="confirmImport">确认导入</ZButton>
      </template>
    </ViewportDialog>
  </div>
</template>

<style scoped>
.lc-clickable { cursor: pointer; }
.stage-tabs { flex-shrink: 0; align-items: center; }
.stage-tabs button { display: inline-flex; align-items: center; gap: 5px; padding: 5px 10px; font-size: 12.5px; white-space: nowrap; }
.stage-tabs .tab-cnt { font-size: 11px; padding: 0 5px; border-radius: 999px; background: var(--fill-2); color: var(--label-3); font-weight: 500; }
.stage-tabs button.active .tab-cnt { background: rgba(79, 70, 229, 0.14); color: var(--accent-text); }
.archived-banner { display: flex; align-items: center; gap: 7px; padding: 8px 16px; border-bottom: 1px solid var(--separator); background: rgba(245, 158, 11, 0.08); color: var(--orange-text); font-size: 12px; }
.lifecycle-view .selection-tail { display: inline-flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.dlg-footer-between { width: 100%; display: flex; align-items: center; justify-content: space-between; gap: 10px; }
.del-dlg { display: flex; flex-direction: column; gap: 12px; }
.del-lead { margin: 0; font-size: 13.5px; color: var(--label); line-height: 1.5; }
.del-chips { display: flex; flex-wrap: wrap; gap: 6px; }
.del-chip { padding: 3px 9px; border-radius: 999px; font-size: 12px; background: var(--surface-fill); border: 1px solid var(--separator); color: var(--label-2); max-width: 240px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.del-chip.muted { color: var(--label-3); border-style: dashed; }
.avatar.is-archived { opacity: 0.65; filter: grayscale(0.4); }
.lc-sub { display: inline-flex; align-items: center; gap: 5px; margin-top: 2px; flex-wrap: wrap; }
.region-tag { background: rgba(13, 148, 136, 0.14); color: var(--teal-text); border: 1px solid rgba(13, 148, 136, 0.30); }
.plan-chain { display: inline-flex; align-items: center; gap: 4px; flex-wrap: wrap; }
.chain-arrow { color: var(--label-3); flex-shrink: 0; }

/* Table cycle & ROI column */
.cycle-cell { display: flex; flex-direction: column; gap: 3px; cursor: pointer; }
.cycle-top { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
.cycle-idx { font-size: 11px; color: var(--label-3); font-weight: 500; }
.cycle-usd { font-size: 13px; color: var(--label); }
.cycle-sub { font-size: 11px; color: var(--label-3); }
.roi-badge { display: inline-flex; align-items: center; padding: 1px 6px; border-radius: 999px; font-size: 10.5px; font-weight: 600; line-height: 1.4; }
.roi-badge.lg { padding: 2px 8px; font-size: 11.5px; }
.roi-badge.is-profit { background: rgba(16, 185, 129, 0.15); color: var(--green-text); }
.roi-badge.is-pending { background: rgba(245, 158, 11, 0.15); color: var(--orange-text); }
.roi-badge.is-unset { background: var(--fill-2); color: var(--label-3); border: 1px dashed var(--separator-strong); }

.traj-cell { display: flex; flex-direction: column; gap: 4px; min-width: 175px; }
.traj-bar { display: flex; height: 7px; border-radius: 999px; overflow: hidden; background: var(--fill-2); }
.traj-bar .is-normal { background: #10b981; }
.traj-bar .is-degraded { background: #ef4444; }
.traj-meta { display: flex; align-items: baseline; gap: 6px; flex-wrap: wrap; font-size: 11.5px; color: var(--label-3); }
.text-ok { color: var(--green-text) !important; }
.text-warn { color: var(--orange-text) !important; }
.text-accent { color: var(--accent-text) !important; }
.out-cell { display: flex; flex-direction: column; gap: 2px; }
.out-cell strong { font-size: 13.5px; color: var(--label); }
.out-cell small { font-size: 11px; color: var(--label-3); }
.meta-cell { display: flex; flex-direction: column; gap: 2px; font-size: 11.5px; color: var(--label-2); max-width: 190px; }
.meta-exp { color: var(--label); font-weight: 500; }
.meta-reason { color: var(--orange-text); }
.meta-note { color: var(--label-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.snapshot-box { padding: 12px 16px; border-bottom: 1px solid var(--separator); background: var(--surface-fill); display: flex; flex-direction: column; gap: 8px; }
.snapshot-bar { display: flex; align-items: center; justify-content: space-between; gap: 10px; font-size: 13px; }

/* Rich Archive Modal */
.lc-loading { padding: 48px 16px; text-align: center; color: var(--label-3); font-size: 13px; }
.lc-archive { display: flex; flex-direction: column; gap: 14px; }
.arc-card { padding: 14px 16px; border-radius: var(--radius-md); background: var(--surface); border: 1px solid var(--separator); display: flex; flex-direction: column; gap: 12px; }
.arc-header { background: var(--surface-fill); }
.arc-head-top { display: flex; align-items: flex-start; justify-content: space-between; gap: 12px; flex-wrap: wrap; }
.arc-ident { display: flex; flex-direction: column; gap: 6px; min-width: 0; flex: 1; }
.arc-title-row { display: flex; align-items: center; gap: 7px; flex-wrap: wrap; }
.arc-title-row h3 { margin: 0; font-size: 15.5px; font-weight: 600; color: var(--label); }
.arc-id { font-size: 11.5px; padding: 1px 6px; border-radius: 5px; background: var(--fill-2); color: var(--label-2); }
.arc-meta-row { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; font-size: 12px; color: var(--label-3); }
.arc-meta-row b { color: var(--label-2); font-weight: 500; }
.arc-groups { display: inline-flex; align-items: center; gap: 4px; flex-wrap: wrap; }
.mini-tag { font-size: 11px; padding: 1px 6px; border-radius: 5px; background: var(--fill-2); color: var(--label-2); }
.arc-status-pills { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
.arc-milestones { display: grid; grid-template-columns: repeat(6, minmax(0, 1fr)); gap: 8px; padding-top: 10px; border-top: 1px solid var(--separator); }
.ms-cell { padding: 6px 9px; border-radius: var(--radius-sm); background: var(--surface); border: 1px solid var(--separator); min-width: 0; }
.ms-label { display: block; font-size: 11px; color: var(--label-3); }
.ms-val { display: block; margin-top: 2px; font-size: 11px; font-weight: 500; color: var(--label); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

.arc-sec-head { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
.arc-sec-head h4 { margin: 0; font-size: 13.5px; font-weight: 600; color: var(--label); display: inline-flex; align-items: center; gap: 6px; }
.arc-sec-title { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
.arc-sub-pill { font-size: 12px; color: var(--label-3); }
.arc-sub-pill b { color: var(--label); }
.arc-subsec { display: flex; flex-direction: column; gap: 8px; }
.arc-subsec.border-top { padding-top: 12px; border-top: 1px solid var(--separator); }
.subsec-label { font-size: 12px; font-weight: 500; color: var(--label-3); }
.arc-empty { font-size: 12px; color: var(--label-3); padding: 8px 0; }

/* Billing Cycles List */
.cycle-list { display: flex; flex-direction: column; gap: 8px; }
.cycle-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 10px 12px; border-radius: var(--radius-sm); background: var(--surface-fill); border: 1px solid var(--separator); flex-wrap: wrap; }
.cycle-row.is-current { border-color: rgba(16, 185, 129, 0.45); background: rgba(16, 185, 129, 0.04); }
.cy-left { display: flex; flex-direction: column; gap: 6px; flex: 1; min-width: 240px; }
.cy-head { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; font-size: 12px; }
.cy-idx { font-weight: 600; color: var(--label); }
.tag-now { padding: 1px 5px; border-radius: 4px; background: #4f46e5; color: #fff; font-size: 10px; font-weight: 600; line-height: 1.3; }
.cy-dates { font-size: 11.5px; color: var(--label-2); }
.cy-note { font-size: 11.5px; color: var(--label-3); }
.cy-progress-wrap { display: flex; align-items: center; gap: 10px; }
.cy-progress-track { flex: 1; max-width: 220px; height: 6px; border-radius: 999px; background: var(--fill-2); overflow: hidden; }
.cy-progress-fill { display: block; height: 100%; border-radius: 999px; transition: width 0.25s ease; }
.cy-progress-fill.is-profit { background: #10b981; }
.cy-progress-fill.is-pending { background: #f59e0b; }
.cy-meta { font-size: 11px; color: var(--label-3); }
.cy-right { display: flex; align-items: center; gap: 12px; }
.cy-nums { display: flex; align-items: center; gap: 14px; }
.cy-output, .cy-cost, .cy-roi { display: flex; flex-direction: column; align-items: flex-end; gap: 1px; }
.cy-output span, .cy-cost span { font-size: 10.5px; color: var(--label-3); }
.cy-output strong { font-size: 14.5px; color: var(--green-text); }
.cy-cost b { font-size: 12.5px; color: var(--label); }
.cy-roi small { font-size: 11px; font-weight: 500; }
.cy-ops { display: inline-flex; align-items: center; gap: 4px; }
.icon-btn { width: 26px; height: 26px; border-radius: 6px; border: 1px solid var(--separator); background: var(--surface); color: var(--label-2); cursor: pointer; display: inline-flex; align-items: center; justify-content: center; }
.icon-btn:hover { border-color: var(--accent); color: var(--accent); }
.icon-btn.danger:hover { border-color: #ef4444; color: #ef4444; }

/* Inline editors */
.inline-editor { padding: 12px; border-radius: var(--radius-sm); background: var(--surface-fill); border: 1px solid rgba(79, 70, 229, 0.28); display: flex; flex-direction: column; gap: 10px; }
.ie-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px 10px; }
.ie-grid .span-all { grid-column: 1 / -1; }
.ie-actions { display: flex; justify-content: flex-end; gap: 8px; }
.chip-row { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
.quick-chip { padding: 4px 9px; border-radius: 999px; border: 1px solid var(--separator-strong); background: var(--surface); color: var(--label-2); font-size: 12px; cursor: pointer; }
.quick-chip.active { background: rgba(13, 148, 136, 0.16); border-color: var(--teal-text); color: var(--teal-text); font-weight: 600; }
.chip-input { width: 150px; min-height: 28px; padding: 4px 8px; font-size: 12px; }
.preset-bar { display: flex; gap: 6px; flex-wrap: wrap; }
.plan-draft-rows { display: flex; flex-direction: column; gap: 6px; }
.plan-draft-row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.pd-plan { width: 120px; }
.pd-date { width: 145px; }
.pd-note { flex: 1; min-width: 150px; }

/* Journey Plan Path */
.journey-chain { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
.journey-arrow { color: var(--label-3); font-weight: 600; font-size: 12px; }
.stage-box { padding: 6px 10px; border-radius: 8px; border: 1px solid var(--separator); background: var(--surface-fill); display: flex; flex-direction: column; gap: 2px; }
.stage-box.is-current { border-color: rgba(79, 70, 229, 0.45); background: rgba(79, 70, 229, 0.06); }
.stage-box.is-archived { border-color: rgba(239, 68, 68, 0.35); background: rgba(239, 68, 68, 0.06); }
.stage-box-top { display: flex; align-items: center; gap: 6px; font-size: 12px; }
.stage-dot { width: 8px; height: 8px; border-radius: 50%; flex-shrink: 0; }
.stage-dur { font-size: 11px; color: var(--label-3); }
.stage-usd { font-size: 11.5px; font-weight: 600; color: var(--green-text); }
.stage-box-sub { font-size: 10.5px; color: var(--label-3); }

/* Dual-Track Daily Grid */
.dual-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; flex-wrap: wrap; }
.dual-readout { padding: 3px 9px; border-radius: 6px; background: var(--surface-fill); border: 1px solid var(--separator); font-size: 11.5px; color: var(--label-2); font-weight: 500; }
.dual-tracks { display: flex; flex-direction: column; gap: 4px; }
.track-plan, .track-iq { display: flex; width: 100%; gap: 2px; }
.tp-cell { flex: 1; height: 7px; border-radius: 2px; opacity: 0.9; cursor: pointer; }
.tp-cell.active { opacity: 1; outline: 1.5px solid var(--label); }
.ti-cell { flex: 1; height: 24px; border-radius: 3px; border: none; padding: 0; cursor: pointer; opacity: 0.9; transition: transform 0.1s; }
.ti-cell:hover, .ti-cell.active { opacity: 1; transform: scaleY(1.08); outline: 1.5px solid var(--label); }
.st-normal { background: #10b981; }
.st-mixed { background: #f59e0b; }
.st-degraded { background: #f43f5e; }
.st-none { background: var(--fill-2); }
.track-continuous { display: flex; width: 100%; height: 9px; border-radius: 999px; overflow: hidden; background: var(--fill-2); margin-top: 2px; }
.tc-span.is-normal { background: #10b981; }
.tc-span.is-degraded { background: #f43f5e; }
.dual-axis { display: flex; align-items: center; justify-content: space-between; gap: 8px; flex-wrap: wrap; font-size: 11px; color: var(--label-3); }
.dual-legend { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
.dual-legend span { display: inline-flex; align-items: center; gap: 4px; }
.lg-dot { display: inline-block; width: 8px; height: 8px; border-radius: 2px; }

/* Mainline Phase List */
.mainline-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; flex-wrap: wrap; }
.ml-title { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
.seg-toggle { display: inline-flex; padding: 2px; border-radius: 8px; background: var(--surface-fill); border: 1px solid var(--separator); gap: 2px; }
.seg-toggle button { border: none; background: transparent; color: var(--label-3); padding: 4px 9px; border-radius: 6px; font-size: 11.5px; cursor: pointer; }
.seg-toggle button.active { background: var(--surface); color: var(--label); font-weight: 600; box-shadow: 0 1px 2px rgba(0, 0, 0, 0.06); }
.ml-kpis { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 8px; }
.ml-kpi { padding: 8px 11px; border-radius: var(--radius-sm); background: var(--surface-fill); border: 1px solid var(--separator); }
.ml-kpi.is-ok { background: rgba(16, 185, 129, 0.08); border-color: rgba(16, 185, 129, 0.25); }
.ml-kpi.is-bad { background: rgba(244, 63, 94, 0.08); border-color: rgba(244, 63, 94, 0.25); }
.ml-kpi span { display: block; font-size: 11px; color: var(--label-3); }
.ml-kpi b { display: block; margin-top: 2px; font-size: 13.5px; color: var(--label); }
.ml-kpi.is-ok b { color: var(--green-text); }
.ml-kpi.is-bad b { color: var(--red-text); }
.seg-list { max-height: 200px; overflow: auto; border: 1px solid var(--separator); border-radius: var(--radius-sm); }
.seg-row { display: flex; align-items: center; justify-content: space-between; gap: 10px; padding: 7px 10px; font-size: 12px; border-bottom: 1px solid var(--separator); flex-wrap: wrap; }
.seg-row:last-child { border-bottom: none; }
.seg-row-left { display: flex; align-items: center; gap: 8px; }
.seg-time { font-size: 11.5px; color: var(--label-2); }
.seg-row-right { display: flex; align-items: center; gap: 10px; }
.seg-mini-bar { width: 84px; height: 6px; border-radius: 999px; background: var(--fill-2); overflow: hidden; }
.seg-mini-bar i { display: block; height: 100%; border-radius: 999px; }
.seg-mini-bar .is-normal { background: #10b981; }
.seg-mini-bar .is-degraded { background: #f43f5e; }
.seg-dur { min-width: 64px; text-align: right; color: var(--label); }
.seg-rounds { min-width: 84px; text-align: right; font-size: 11px; color: var(--label-3); }

.bars-strip { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; padding-top: 8px; border-top: 1px solid var(--separator); font-size: 12px; }
.bars-left, .bars-right { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; color: var(--label-3); }
.bars-right b { color: var(--label); }
.mini-bars { display: inline-flex; gap: 3px; align-items: center; }
.mbar { width: 7px; height: 15px; border-radius: 2px; border: none; padding: 0; cursor: pointer; }
.mbar.is-pass { background: #10b981; }
.mbar.is-fail { background: #ef4444; }
.mbar.is-error { background: #f59e0b; }

/* Related same-email accounts */
.arc-related { background: rgba(79, 70, 229, 0.04); border-color: rgba(79, 70, 229, 0.25); }
.related-list { display: flex; gap: 8px; flex-wrap: wrap; }
.rel-chip { display: inline-flex; align-items: center; gap: 7px; padding: 6px 10px; border-radius: 8px; border: 1px solid var(--separator); background: var(--surface); color: var(--label); font-size: 12px; cursor: pointer; }
.rel-chip:hover { border-color: var(--accent); }

/* Range Stats Grid */
.arc-range-block { display: flex; flex-direction: column; gap: 10px; }
.range-bar { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
.range-pills { display: inline-flex; gap: 6px; flex-wrap: wrap; }
.range-pill { padding: 5px 11px; border-radius: 8px; border: 1px solid var(--separator); background: var(--surface); color: var(--label-2); font-size: 12px; font-weight: 500; cursor: pointer; }
.range-pill.active { background: #0f766e; border-color: #0f766e; color: #fff; }
.custom-range { display: inline-flex; align-items: center; gap: 6px; }
.control.sm { width: auto; min-height: 30px; padding: 3px 8px; font-size: 12px; }
.stats-grid { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 10px; }
.stat-card { padding: 12px 13px; border-radius: var(--radius-md); background: var(--surface); border: 1px solid var(--separator); display: flex; flex-direction: column; gap: 7px; }
.sc-head { display: flex; align-items: center; justify-content: space-between; gap: 6px; font-size: 12px; color: var(--label-3); }
.sc-big { font-size: 20px; font-weight: 700; color: var(--label); line-height: 1.2; }
.sc-kv { display: flex; align-items: center; justify-content: space-between; gap: 6px; font-size: 11.5px; color: var(--label-3); }
.sc-kv b { color: var(--label); font-weight: 600; }
.sc-two { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 4px 8px; font-size: 11px; color: var(--label-3); }
.sc-two b { display: block; color: var(--label); font-size: 12px; }
.err-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 6px; }
.err-grid > div { padding: 5px 6px; border-radius: 6px; background: var(--surface-fill); text-align: center; }
.err-grid span { display: block; font-size: 10.5px; color: var(--label-3); }
.err-grid b { display: block; font-size: 12.5px; color: var(--label); margin-top: 1px; }

/* Events & Form */
.lc-events-list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; max-height: 200px; overflow: auto; }
.lc-events-list li { display: flex; align-items: baseline; gap: 10px; font-size: 12px; padding: 6px 8px; border-radius: var(--radius-sm); background: var(--surface-fill); }
.ev-dot { width: 8px; height: 8px; border-radius: 50%; background: var(--accent); flex-shrink: 0; align-self: center; }
.ev-dot.kind-degraded { background: #ef4444; }
.ev-dot.kind-restored { background: #10b981; }
.ev-dot.kind-recovering { background: #0ea5e9; }
.ev-dot.kind-archived { background: #64748b; }
.ev-dot.kind-cycle { background: #0d9488; }
.ev-body { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
.ev-detail { color: var(--label-3); font-size: 11.5px; }
.lc-events-list time { color: var(--label-3); font-size: 11.5px; white-space: nowrap; }

.lc-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px 14px; }
.lc-grid .span-all { grid-column: 1 / -1; }
.mig-dlg { display: flex; flex-direction: column; gap: 12px; }
.mig-preview { display: flex; flex-direction: column; gap: 10px; }
.mig-samples { display: flex; flex-direction: column; gap: 6px; max-height: 200px; overflow: auto; }
.mig-row { display: flex; align-items: center; justify-content: space-between; gap: 10px; padding: 6px 10px; border-radius: var(--radius-sm); background: var(--surface-fill); font-size: 12.5px; }
.control {
  width: 100%; min-height: 36px; padding: 7px 11px; border-radius: var(--radius-control);
  border: 1px solid var(--separator-strong); background: var(--surface); color: var(--label);
  font: inherit; font-size: 13px; box-sizing: border-box;
}
.control:focus { outline: none; border-color: var(--accent); box-shadow: 0 0 0 3px var(--focus-ring); }

@media (max-width: 900px) {
  .arc-milestones { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .stats-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .ml-kpis { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .ie-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
}
@media (max-width: 640px) {
  .arc-milestones { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .stats-grid { grid-template-columns: minmax(0, 1fr); }
  .lc-grid { grid-template-columns: minmax(0, 1fr); }
  .ie-grid { grid-template-columns: minmax(0, 1fr); }
}
</style>
