<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { Archive, ArrowRight, CircleCheck, Copy, DatabaseBackup, DollarSign, Download, Layers, Plus, RefreshCw, Search, SearchX, Upload } from '@lucide/vue'
import { ZButton } from '@codex-proxy/ui/button'
import { ZInput } from '@codex-proxy/ui/input'
import { ZSelect } from '@codex-proxy/ui/select'
import { ZTable, type TableColumn } from '@codex-proxy/ui/table'
import { ZEmpty } from '@codex-proxy/ui/empty'
import ViewportDialog from './ViewportDialog.vue'
import { api, date } from '../api'
import { planDisplayName, planStyle, planTierClass } from '../plans'
import type { LifecycleProfileView, LifecycleResponse, LifecycleStage, MigrationPreview } from '../types'

const props = defineProps<{ focusAccountId?: string | null }>()
const emit = defineEmits<{ error: [message: string]; notice: [message: string]; migrated: []; clearFocus: [] }>()

const loading = ref(false)
const busy = ref(false)
const data = ref<LifecycleResponse>({
  profiles: [],
  summary: { total: 0, active: 0, archived: 0, totalOutputUsd: 0, totalTokens: 0, totalRequests: 0, avgNormalRatio: null },
})
const search = ref('')
const stageFilter = ref<'' | LifecycleStage>('')
const planFilter = ref('')

const stageOptions = [
  { value: '', label: '全部阶段' },
  { value: 'active', label: '仅活跃账号' },
  { value: 'archived', label: '已删号归档' },
]
const planOptions = computed(() => {
  const plans = Array.from(new Set(data.value.profiles.map(p => p.currentPlan || 'unknown'))).sort()
  return [{ value: '', label: '全部套餐' }, ...plans.map(p => ({ value: p, label: p }))]
})

const filtered = computed(() => {
  const kw = search.value.trim().toLowerCase()
  return data.value.profiles.filter(p => {
    if (stageFilter.value && p.stage !== stageFilter.value) return false
    if (planFilter.value && (p.currentPlan || 'unknown') !== planFilter.value) return false
    if (!kw) return true
    return [p.email, p.accountName, p.id, p.upstreamAccountId, p.sourceBatch, p.notes, p.archiveReason]
      .filter(Boolean)
      .join(' ')
      .toLowerCase()
      .includes(kw)
  })
})

const columns: TableColumn<LifecycleProfileView>[] = [
  { key: 'account', label: '账户 / 状态', kind: 'identity', minWidth: 230 },
  { key: 'plans', label: '套餐演进', kind: 'custom', minWidth: 185 },
  { key: 'trajectory', label: '全周期健康轨迹', kind: 'custom', minWidth: 220 },
  { key: 'output', label: '终身总产出', kind: 'custom', minWidth: 170 },
  { key: 'meta', label: '批次 / 到期 / 备注', kind: 'custom', minWidth: 185 },
  { key: 'actions', label: '操作', kind: 'actions', width: 92 },
]

function fmtTokens(n: number): string {
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2)}B`
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`
  return String(n)
}

function fmtDurMs(ms: number): string {
  if (ms <= 0) return '0小时'
  const hours = Math.floor(ms / 3_600_000)
  if (hours < 1) return `${Math.max(1, Math.floor(ms / 60_000))}分`
  if (hours < 48) return `${hours}小时`
  const days = Math.floor(hours / 24)
  const rem = hours % 24
  return rem ? `${days}天${rem}h` : `${days}天`
}

function fmtShortDate(iso: string | null | undefined): string {
  if (!iso) return ''
  const ts = Date.parse(iso)
  if (!Number.isFinite(ts)) return iso.slice(0, 10)
  const d = new Date(ts)
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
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

async function syncNow() {
  busy.value = true
  try {
    data.value = await api.syncLifecycle()
    emit('notice', `生命周期同步完成：共 ${data.value.summary.total} 个档案（活跃 ${data.value.summary.active}，已归档 ${data.value.summary.archived}）。`)
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
}

// Detail modal
const detailOpen = ref(false)
const activeProfile = ref<LifecycleProfileView | null>(null)
const editNotes = ref('')
const editBatch = ref('')
const editReason = ref('')
const editCost = ref('')
const editCurrency = ref('CNY')
const editExpires = ref('')
const editStage = ref<LifecycleStage>('active')
const manualPlan = ref('plus')
const manualPlanNote = ref('')
const manualPlanOptions = ['free', 'go', 'plus', 'team', 'pro100', 'pro200', 'pro500'].map(v => ({ value: v, label: v }))
const currencyOptions = [{ value: 'CNY', label: 'CNY' }, { value: 'USD', label: 'USD' }]
const stageEditOptions = [{ value: 'active', label: '活跃' }, { value: 'archived', label: '已归档' }]

function openDetail(p: LifecycleProfileView) {
  activeProfile.value = p
  editNotes.value = p.notes || ''
  editBatch.value = p.sourceBatch || ''
  editReason.value = p.archiveReason || ''
  editCost.value = p.monthlyCost != null ? String(p.monthlyCost) : ''
  editCurrency.value = p.monthlyCostCurrency || 'CNY'
  editExpires.value = p.subscriptionExpiresAt ? fmtShortDate(p.subscriptionExpiresAt) : ''
  editStage.value = p.stage
  manualPlanNote.value = ''
  detailOpen.value = true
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

async function saveDetail() {
  if (!activeProfile.value) return
  busy.value = true
  try {
    const costNum = editCost.value.trim() === '' ? null : Number(editCost.value)
    if (costNum !== null && (!Number.isFinite(costNum) || costNum < 0)) {
      throw new Error('月费必须为非负数字')
    }
    const { profile } = await api.updateLifecycle({
      id: activeProfile.value.id,
      notes: editNotes.value,
      sourceBatch: editBatch.value,
      archiveReason: editReason.value,
      monthlyCost: costNum,
      monthlyCostCurrency: editCurrency.value,
      subscriptionExpiresAt: editExpires.value.trim() ? new Date(editExpires.value.trim()).toISOString() : null,
      stage: editStage.value,
    })
    activeProfile.value = profile
    data.value = await api.lifecycle()
    emit('notice', '生命周期档案已保存。')
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
}

async function addManualPlan() {
  if (!activeProfile.value) return
  busy.value = true
  try {
    const { profile } = await api.updateLifecycle({
      id: activeProfile.value.id,
      addPlanStep: { plan: manualPlan.value, note: manualPlanNote.value },
    })
    activeProfile.value = profile
    manualPlanNote.value = ''
    data.value = await api.lifecycle()
    emit('notice', `已补录套餐阶段：${manualPlan.value}。`)
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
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
    emit('notice', '全量快照已导出（含配置、题库、健康色条与生命周期档案）。')
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    busy.value = false
  }
}

async function copySnapshot() {
  try {
    await navigator.clipboard.writeText(exportedSnapshot.value)
    emit('notice', '全量快照 JSON 已复制到剪贴板。')
  } catch {
    emit('error', '复制失败，请手动全选下方文本框复制。')
  }
}

onMounted(load)
</script>

<template>
  <div class="view lifecycle-view">
    <section class="overview overview-history" aria-label="生命周期概览">
      <button type="button" class="ov-tile ov-filter tone-primary" :class="{ active: !stageFilter }" @click="stageFilter=''">
        <span class="ov-head"><span class="ov-icon"><Layers :size="15" /></span><span class="ov-label">全部档案</span></span>
        <span class="ov-value tabular">{{ data.summary.total }}</span>
        <span class="ov-foot">活跃 {{ data.summary.active }} · 已删号归档 {{ data.summary.archived }}</span>
      </button>
      <div class="ov-tile ov-status tone-success">
        <span class="ov-head"><span class="ov-icon"><DollarSign :size="15" /></span><span class="ov-label">累计总产出</span></span>
        <span class="ov-value tabular">${{ data.summary.totalOutputUsd.toFixed(2) }}</span>
        <span class="ov-foot">含历史迁入基线与 CPR 累计产出</span>
      </div>
      <div class="ov-tile ov-status">
        <span class="ov-head"><span class="ov-icon"><DatabaseBackup :size="15" /></span><span class="ov-label">累计 Token</span></span>
        <span class="ov-value tabular">{{ fmtTokens(data.summary.totalTokens) }}</span>
        <span class="ov-foot">累计请求 {{ data.summary.totalRequests.toLocaleString() }} 次</span>
      </div>
      <button type="button" class="ov-tile ov-filter" :class="{ active: stageFilter==='archived' }" @click="stageFilter = stageFilter === 'archived' ? '' : 'archived'">
        <span class="ov-head"><span class="ov-icon"><Archive :size="15" /></span><span class="ov-label">平均正常占比</span></span>
        <span class="ov-value tabular">{{ data.summary.avgNormalRatio == null ? '—' : `${data.summary.avgNormalRatio.toFixed(1)}%` }}</span>
        <span class="ov-foot">已归档 {{ data.summary.archived }} 个（点此筛选）</span>
      </button>
    </section>

    <section class="panel list-panel">
      <div class="list-toolbar">
        <div class="list-filters">
          <ZInput v-model="search" class="list-search" placeholder="搜索邮箱、名称、批次、备注或上游 ID" clearable aria-label="搜索生命周期档案"><template #prefix><Search :size="15" /></template></ZInput>
          <ZSelect v-model="stageFilter" class="list-filter" :options="stageOptions" aria-label="阶段筛选" />
          <ZSelect v-model="planFilter" class="list-filter" :options="planOptions" aria-label="套餐筛选" />
        </div>
        <div class="list-actions">
          <ZButton :disabled="busy" @click="importOpen = true"><template #icon><Upload :size="15" /></template>导入迁移 / 快照</ZButton>
          <ZButton :disabled="busy" @click="exportFullSnapshot"><template #icon><Download :size="15" /></template>导出全量快照</ZButton>
          <ZButton type="primary" :disabled="busy" :loading="busy" @click="syncNow"><template #icon><RefreshCw :size="15" /></template>同步账户</ZButton>
        </div>
      </div>

      <div v-if="exportedSnapshot" class="snapshot-box">
        <div class="snapshot-bar">
          <strong>全量快照 JSON（用于换服迁移或灾难恢复）</strong>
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
          <ZEmpty v-else :icon="Layers" title="暂无生命周期档案" description="点击右上角「同步账户」同步现有 CPR 账号，或导入旧版 sub2api 迁移包。" surface="none" class="table-empty" />
        </template>
        <template #account="{row}">
          <div class="identity">
            <span class="avatar" aria-hidden="true">{{ (row.email || row.accountName || '?').slice(0, 1).toUpperCase() }}</span>
            <div>
              <b :title="row.email || row.accountName">{{ row.email || row.accountName }}</b>
              <small class="lc-sub">
                <span class="pill sm" :class="row.stage === 'archived' ? 'tone-neutral' : 'tone-success'">{{ row.stage === 'archived' ? '已归档' : '活跃' }}</span>
                <span v-if="row.sourceBatch" class="pill sm tone-info">{{ row.sourceBatch }}</span>
                <span v-if="row.upstreamAccountId" class="mono" :title="row.upstreamAccountId">{{ row.upstreamAccountId.slice(0, 8) }}</span>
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
        <template #trajectory="{row}">
          <div class="traj-cell">
            <div v-if="row.normalRatio != null" class="traj-bar" :title="`正常 ${fmtDurMs(row.totalNormalMs)} · 降智 ${fmtDurMs(row.totalDegradedMs)} · 切换 ${row.switchCount} 次`">
              <i class="is-normal" :style="{ width: `${row.normalRatio}%` }" />
              <i class="is-degraded" :style="{ width: `${100 - row.normalRatio}%` }" />
            </div>
            <div class="traj-meta tabular">
              <b v-if="row.normalRatio != null" :class="row.normalRatio >= 85 ? 'text-ok' : 'text-warn'">{{ row.normalRatio.toFixed(1) }}% 正常</b>
              <span v-else class="cell-empty">尚无时间线</span>
              <span v-if="row.normalRatio != null">正常 {{ fmtDurMs(row.totalNormalMs) }} · 降智 {{ fmtDurMs(row.totalDegradedMs) }}</span>
            </div>
          </div>
        </template>
        <template #output="{row}">
          <div class="out-cell tabular">
            <strong>${{ row.totalUsd.toFixed(2) }}</strong>
            <small>
              <template v-if="row.output.migratedUsd > 0">迁入 ${{ row.output.migratedUsd.toFixed(1) }} + CPR ${{ row.cprUsd.toFixed(1) }}</template>
              <template v-else>{{ fmtTokens(row.totalTokens) }} tok · {{ row.totalRequests }} 次</template>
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
          <div class="row-actions"><ZButton size="small" @click="openDetail(row)">详情</ZButton></div>
        </template>
      </ZTable>
    </section>

    <!-- Detail Dialog -->
    <ViewportDialog v-model="detailOpen" title="账号全生命周期档案" width="52rem">
      <div v-if="activeProfile" class="lc-dlg">
        <div class="lc-hero">
          <div class="lc-hero-head">
            <div>
              <strong>{{ activeProfile.email || activeProfile.accountName }}</strong>
              <div class="lc-hero-sub">
                <span class="pill sm" :class="activeProfile.stage === 'archived' ? 'tone-neutral' : 'tone-success'">{{ activeProfile.stage === 'archived' ? '已归档' : '活跃' }}</span>
                <span class="mono">{{ activeProfile.id }}</span>
                <span v-if="activeProfile.upstreamAccountId" class="mono">OAI: {{ activeProfile.upstreamAccountId }}</span>
              </div>
            </div>
            <div class="lc-hero-usd tabular">
              <span>终身总产出</span>
              <strong>${{ activeProfile.totalUsd.toFixed(2) }}</strong>
            </div>
          </div>

          <div class="lc-kpis tabular">
            <div><span>迁入历史产出</span><b>${{ activeProfile.output.migratedUsd.toFixed(2) }}</b></div>
            <div><span>CPR 累计产出</span><b>${{ activeProfile.cprUsd.toFixed(2) }}</b></div>
            <div><span>累计 Token</span><b>{{ fmtTokens(activeProfile.totalTokens) }}</b></div>
            <div><span>正常占比</span><b>{{ activeProfile.normalRatio == null ? '—' : `${activeProfile.normalRatio.toFixed(1)}%` }}</b></div>
            <div><span>累计正常 / 降智</span><b>{{ fmtDurMs(activeProfile.totalNormalMs) }} / {{ fmtDurMs(activeProfile.totalDegradedMs) }}</b></div>
          </div>

          <div v-if="activeProfile.normalRatio != null" class="traj-bar lg">
            <i class="is-normal" :style="{ width: `${activeProfile.normalRatio}%` }" />
            <i class="is-degraded" :style="{ width: `${100 - activeProfile.normalRatio}%` }" />
          </div>

          <div class="lc-plan-strip">
            <span class="field-label">套餐演进：</span>
            <template v-for="(step, idx) in activeProfile.planHistory" :key="`${step.plan}-${idx}`">
              <ArrowRight v-if="idx > 0" :size="13" class="chain-arrow" />
              <span class="pill sm plan-pill" :class="planTierClass(step.plan)" :style="planStyle(step.plan)" :title="`${step.source} · ${date(step.at)}${step.note ? ' · ' + step.note : ''}`">{{ planDisplayName(step.plan) }}</span>
            </template>
            <span v-if="!activeProfile.planHistory.length" class="cell-empty">暂无记录</span>
          </div>
        </div>

        <div class="lc-form">
          <div class="lc-grid">
            <div class="field"><span class="field-label">来源批次</span><ZInput v-model="editBatch" placeholder="例如：2026-12 土区批" /></div>
            <div class="field"><span class="field-label">档案状态</span><ZSelect v-model="editStage" :options="stageEditOptions" /></div>
            <div class="field"><span class="field-label">月费</span><ZInput v-model="editCost" placeholder="可选数值" /></div>
            <div class="field"><span class="field-label">币种</span><ZSelect v-model="editCurrency" :options="currencyOptions" /></div>
            <div class="field"><span class="field-label">订阅到期日期</span><input v-model="editExpires" type="date" class="control"></div>
            <div class="field"><span class="field-label">归档原因</span><ZInput v-model="editReason" placeholder="如：封号 / 到期弃用" /></div>
            <div class="field span-all"><span class="field-label">备注</span><textarea v-model="editNotes" class="control" rows="2" placeholder="记录购买来源、升级过程或复盘备注" /></div>
          </div>

          <div class="manual-plan-row">
            <span class="field-label">手工补录套餐阶段</span>
            <ZSelect v-model="manualPlan" :options="manualPlanOptions" class="mp-select" />
            <ZInput v-model="manualPlanNote" placeholder="可选说明（如：满9天升级 Pro）" class="mp-note" />
            <ZButton size="small" :disabled="busy" @click="addManualPlan"><template #icon><Plus :size="13" /></template>补录阶段</ZButton>
          </div>
        </div>

        <div v-if="activeProfile.events.length" class="lc-events">
          <h4>关键事件时间线（{{ activeProfile.events.length }}）</h4>
          <ol>
            <li v-for="(ev, idx) in [...activeProfile.events].reverse()" :key="`${ev.at}-${idx}`">
              <span class="ev-dot" :class="`kind-${ev.kind}`" />
              <div class="ev-body">
                <strong>{{ ev.title }}</strong>
                <span v-if="ev.detail" class="ev-detail">{{ ev.detail }}</span>
              </div>
              <time class="tabular">{{ date(ev.at) }}</time>
            </li>
          </ol>
        </div>
      </div>
      <template #footer>
        <ZButton @click="detailOpen = false">关闭</ZButton>
        <ZButton type="primary" :loading="busy" :disabled="busy" @click="saveDetail">保存档案</ZButton>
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
.lc-sub { display: inline-flex; align-items: center; gap: 6px; margin-top: 2px; flex-wrap: wrap; }
.plan-chain { display: inline-flex; align-items: center; gap: 4px; flex-wrap: wrap; }
.chain-arrow { color: var(--label-3); flex-shrink: 0; }
.traj-cell { display: flex; flex-direction: column; gap: 4px; min-width: 190px; }
.traj-bar { display: flex; height: 7px; border-radius: 999px; overflow: hidden; background: var(--fill-2); }
.traj-bar.lg { height: 10px; }
.traj-bar .is-normal { background: #10b981; }
.traj-bar .is-degraded { background: #ef4444; }
.traj-meta { display: flex; align-items: baseline; gap: 8px; flex-wrap: wrap; font-size: 11.5px; color: var(--label-3); }
.traj-meta .text-ok { color: #0f8a5f; }
.traj-meta .text-warn { color: #d97706; }
.out-cell { display: flex; flex-direction: column; gap: 2px; }
.out-cell strong { font-size: 13.5px; color: var(--label); }
.out-cell small { font-size: 11px; color: var(--label-3); }
.meta-cell { display: flex; flex-direction: column; gap: 2px; font-size: 11.5px; color: var(--label-2); max-width: 220px; }
.meta-exp { color: var(--label); font-weight: 500; }
.meta-reason { color: #b45309; }
.meta-note { color: var(--label-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.snapshot-box { padding: 12px 16px; border-bottom: 1px solid var(--separator); background: var(--surface-fill); display: flex; flex-direction: column; gap: 8px; }
.snapshot-bar { display: flex; align-items: center; justify-content: space-between; gap: 10px; font-size: 13px; }
.lc-dlg { display: flex; flex-direction: column; gap: 16px; }
.lc-hero { display: flex; flex-direction: column; gap: 12px; padding: 14px 16px; border-radius: var(--radius-md); background: var(--surface-fill); border: 1px solid var(--separator); }
.lc-hero-head { display: flex; align-items: flex-start; justify-content: space-between; gap: 12px; flex-wrap: wrap; }
.lc-hero-head strong { font-size: 15px; }
.lc-hero-sub { display: flex; align-items: center; gap: 8px; margin-top: 4px; font-size: 12px; color: var(--label-3); flex-wrap: wrap; }
.lc-hero-usd { text-align: right; }
.lc-hero-usd span { display: block; font-size: 11.5px; color: var(--label-3); }
.lc-hero-usd strong { font-size: 20px; color: #0f8a5f; }
.lc-kpis { display: grid; grid-template-columns: repeat(auto-fit, minmax(120px, 1fr)); gap: 8px; }
.lc-kpis > div { padding: 8px 10px; border-radius: var(--radius-sm); background: var(--surface); border: 1px solid var(--separator); }
.lc-kpis span { display: block; font-size: 11px; color: var(--label-3); }
.lc-kpis b { font-size: 13px; color: var(--label); }
.lc-plan-strip { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
.lc-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px 14px; }
.lc-grid .span-all { grid-column: 1 / -1; }
.manual-plan-row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; margin-top: 12px; padding-top: 12px; border-top: 1px solid var(--separator); }
.mp-select { width: 120px; }
.mp-note { flex: 1; min-width: 160px; }
.lc-events h4 { margin: 0 0 8px; font-size: 13px; font-weight: 600; }
.lc-events ol { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; max-height: 220px; overflow: auto; }
.lc-events li { display: flex; align-items: baseline; gap: 10px; font-size: 12px; padding: 6px 8px; border-radius: var(--radius-sm); background: var(--surface-fill); }
.ev-dot { width: 8px; height: 8px; border-radius: 50%; background: var(--accent); flex-shrink: 0; align-self: center; }
.ev-dot.kind-degraded { background: #ef4444; }
.ev-dot.kind-restored { background: #10b981; }
.ev-dot.kind-recovering { background: #0ea5e9; }
.ev-dot.kind-archived { background: #64748b; }
.ev-body { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
.ev-detail { color: var(--label-3); font-size: 11.5px; }
.lc-events time { color: var(--label-3); font-size: 11.5px; white-space: nowrap; }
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
@media (max-width: 640px) { .lc-grid { grid-template-columns: minmax(0, 1fr); } }
</style>
