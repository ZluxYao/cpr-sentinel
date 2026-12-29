<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Check, Copy, FileText, LoaderCircle } from '@lucide/vue'
import { ZButton } from '@codex-proxy/ui/button'
import ViewportDialog from './ViewportDialog.vue'
import { date } from '../api'
import type { Account, AccountTimelineDetail, ProbeBar } from '../types'

const open = defineModel<boolean>({ required: true })
const props = defineProps<{
  account: Account | null
  detail: AccountTimelineDetail | null
  loading: boolean
  now: number
  observeHours?: number
  minPassRounds?: number
  initialBar?: { seriesKey: string; barIndex: number } | null
  availableJobIds?: Set<string>
}>()
const emit = defineEmits<{ openLifecycle: [accountId: string]; openReport: [jobId: string] }>()

const selectedIndex = ref<number | null>(null)
const selectedBarRef = ref<{ seriesKey: string; barIndex: number } | null>(null)
const copiedBar = ref(false)
let copiedTimer: ReturnType<typeof setTimeout> | undefined

function pickDefaultBar() {
  if (props.initialBar) {
    selectedBarRef.value = { ...props.initialBar }
    return
  }
  const first = props.detail?.bars?.[0]
  if (first?.items.length) {
    selectedBarRef.value = { seriesKey: first.key, barIndex: first.items.length - 1 }
  } else {
    selectedBarRef.value = null
  }
}

watch(() => props.detail?.accountId, () => { selectedIndex.value = null; pickDefaultBar() })
watch(() => props.initialBar, () => { if (open.value) pickDefaultBar() })
watch(open, (v) => {
  if (v) pickDefaultBar()
  else { selectedIndex.value = null; copiedBar.value = false }
})

const activeBar = computed(() => {
  const list = props.detail?.bars ?? []
  if (!list.length) return null
  const refVal = selectedBarRef.value
  const series = (refVal && list.find(s => s.key === refVal.seriesKey)) || list[0]
  if (!series?.items.length) return null
  const idx = refVal && series.key === refVal.seriesKey
    ? Math.min(Math.max(0, refVal.barIndex), series.items.length - 1)
    : series.items.length - 1
  return { series, bar: series.items[idx], idx }
})

async function copyBarPreview(text: string) {
  try {
    await navigator.clipboard.writeText(text)
    copiedBar.value = true
    clearTimeout(copiedTimer)
    copiedTimer = setTimeout(() => { copiedBar.value = false }, 1800)
  } catch { /* ignore clipboard errors in restricted contexts */ }
}

function formatDurMs(ms: number): string {
  if (!ms || ms <= 0) return '0分钟'
  const minutes = Math.floor(ms / 60_000)
  if (minutes < 60) return `${Math.max(1, minutes)}分钟`
  const hours = Math.floor(minutes / 60)
  if (hours < 48) {
    const remM = minutes % 60
    return remM ? `${hours}小时${remM}分` : `${hours}小时`
  }
  const days = Math.floor(hours / 24)
  const remH = hours % 24
  return remH ? `${days}天${remH}小时` : `${days}天`
}

const segments = computed(() => props.detail?.segments ?? [])
const totalDurationMs = computed(() => {
  if (!segments.value.length) return 0
  return segments.value.reduce((sum, seg) => {
    const end = seg.end ?? Math.max(props.now, seg.last)
    return sum + Math.max(60_000, end - seg.start)
  }, 0)
})

const barSegments = computed(() => {
  const total = totalDurationMs.value || 1
  return segments.value.map((seg, idx) => {
    const end = seg.end ?? Math.max(props.now, seg.last)
    const rawMs = Math.max(0, end - seg.start)
    const weight = Math.max(60_000, rawMs)
    const pct = (weight / total) * 100
    return { seg, idx, end, rawMs, pct }
  })
})

const activeSeg = computed(() => {
  if (!barSegments.value.length) return null
  if (selectedIndex.value != null && barSegments.value[selectedIndex.value]) {
    return barSegments.value[selectedIndex.value]
  }
  return barSegments.value[barSegments.value.length - 1]
})

const reversedSegments = computed(() => [...barSegments.value].reverse())
const totalBlips = computed(() => segments.value.reduce((s, x) => s + (x.blips || 0), 0))

const phaseBadge = computed(() => {
  const d = props.detail
  if (!d) return { text: '未知', tone: 'neutral' }
  if (d.recovery?.phase === 'recovering') return { text: '复活观察中', tone: 'info' }
  if (d.currentState === 'degraded') return { text: '已降智', tone: 'danger' }
  if (d.recovery?.phase === 'degraded') return { text: '已移入隔离', tone: 'danger' }
  if (d.currentState === 'normal') return { text: '全部正常', tone: 'success' }
  return { text: '尚未检测', tone: 'neutral' }
})

function barTitle(seriesName: string, bar: ProbeBar): string {
  const st = bar.outcome === 'pass' ? '通过' : bar.outcome === 'fail' ? '异常/答错' : '请求报错'
  return [
    `${seriesName} · ${st}`,
    date(bar.at),
    bar.model ? `模型 ${bar.model}` : '',
    bar.elapsedMs ? `${(bar.elapsedMs / 1000).toFixed(1)}s` : '',
    bar.preview ? `${bar.outcome === 'error' ? '报错' : '回复'}：${bar.preview}` : '',
  ].filter(Boolean).join('\n')
}
</script>

<template>
  <ViewportDialog
    v-model="open"
    :title="account ? `健康生命线 · ${account.email || account.name}` : '健康生命线'"
    width="52rem"
  >
    <div v-if="detail" class="tl-body">
      <div class="tl-head">
        <span class="pill dot" :class="`tone-${phaseBadge.tone}`">{{ phaseBadge.text }}</span>
        <span v-if="detail.recovery?.phase === 'recovering'" class="tl-rec-chip tabular">
          持续正常 {{ formatDurMs(Math.max(0, now - (detail.recovery.enteredAt || now))) }} / {{ observeHours ?? 24 }}h
          <template v-if="detail.recovery.errorBlips"> · 容错 {{ detail.recovery.errorBlips }}</template>
        </span>
        <span v-if="loading" class="tl-loading"><LoaderCircle :size="13" class="spin" /> 同步完整历史…</span>
        <span v-else-if="detail.lastAt" class="tl-meta">最近检测 {{ date(detail.lastAt) }}</span>
      </div>

      <div class="tl-kpis">
        <div class="tl-kpi">
          <span>正常总时长</span>
          <strong class="tone-success tabular">{{ formatDurMs(detail.totalNormalMs) }}</strong>
          <small v-if="detail.normalRatio != null" class="tabular">正常占比 {{ detail.normalRatio.toFixed(1) }}%</small>
        </div>
        <div class="tl-kpi">
          <span>降智总时长</span>
          <strong class="tone-danger tabular">{{ formatDurMs(detail.totalDegradedMs) }}</strong>
          <small class="tabular">状态切换 {{ detail.switchCount }} 次</small>
        </div>
        <div class="tl-kpi">
          <span>连续正常 / 当前段</span>
          <strong class="tabular" :class="detail.currentState === 'degraded' ? 'tone-danger' : 'tone-success'">
            {{ detail.streakSince ? formatDurMs(Math.max(0, now - detail.streakSince)) + '+' : detail.stateSince ? formatDurMs(Math.max(0, now - detail.stateSince)) : '—' }}
          </strong>
          <small class="tabular">累计容错 {{ totalBlips }} 次</small>
        </div>
      </div>

      <section class="tl-section">
        <div class="tl-sec-head">
          <h4>完整状态生命线（共 {{ segments.length }} 段）</h4>
          <span class="tl-legend">
            <i><b class="is-normal" />正常</i>
            <i><b class="is-degraded" />降智</i>
          </span>
        </div>

        <template v-if="barSegments.length">
          <div class="tl-track" role="list" aria-label="完整状态比例生命线">
            <button
              v-for="item in barSegments"
              :key="`${item.idx}-${item.seg.start}`"
              type="button"
              class="tl-seg"
              :class="[`is-${item.seg.state}`, { active: activeSeg?.idx === item.idx }]"
              :style="{ flexGrow: Math.max(1, item.pct), minWidth: '6px' }"
              :title="`${item.seg.state === 'normal' ? '正常' : '降智'} · ${date(item.seg.start)} → ${item.seg.end ? date(item.seg.end) : '至今'} · ${formatDurMs(item.rawMs)}（${item.seg.rounds} 轮${item.seg.blips ? `，容错 ${item.seg.blips} 次` : ''}）`"
              @click="selectedIndex = item.idx"
              @mouseenter="selectedIndex = item.idx"
            />
          </div>
          <div class="tl-axis tabular">
            <span>起点 {{ date(barSegments[0].seg.start) }}</span>
            <span>{{ barSegments[barSegments.length - 1].seg.end ? date(barSegments[barSegments.length - 1].seg.end!) : '至今' }}</span>
          </div>
          <div v-if="activeSeg" class="tl-focus">
            <span class="pill sm dot" :class="activeSeg.seg.state === 'normal' ? 'tone-success' : 'tone-danger'">
              {{ activeSeg.seg.state === 'normal' ? '正常' : '降智' }}
            </span>
            <span class="tabular">{{ date(activeSeg.seg.start) }} → {{ activeSeg.seg.end ? date(activeSeg.seg.end) : '至今' }}</span>
            <b class="tabular">持续 {{ formatDurMs(activeSeg.rawMs) }}</b>
            <span class="tl-focus-meta tabular">{{ activeSeg.seg.rounds }} 轮<template v-if="activeSeg.seg.blips"> · 容错 {{ activeSeg.seg.blips }} 次</template></span>
          </div>
        </template>
        <p v-else class="tl-empty">暂无检测时间线记录，执行一次检测后会在此呈现完整生命线。</p>
      </section>

      <section v-if="detail.bars.length" class="tl-section">
        <div class="tl-sec-head">
          <h4>探针最近 30 轮色条（左新右旧）</h4>
          <span class="tl-hint">最左为最新一轮，点击任意色格查看完整回复或报错详情</span>
        </div>
        <div class="tl-bars">
          <div v-for="series in detail.bars" :key="series.key" class="tl-bar-row">
            <span class="tl-bar-name">{{ series.name }}</span>
            <span class="tl-bar-strip">
              <button
                v-for="(bar, revIdx) in [...series.items].reverse()"
                :key="`${series.key}-${series.items.length - 1 - revIdx}-${bar.at}`"
                type="button"
                class="tl-pill"
                :class="[`is-${bar.outcome}`, { active: activeBar?.series.key === series.key && activeBar?.idx === series.items.length - 1 - revIdx }]"
                :title="barTitle(series.name, bar)"
                :aria-label="`${series.name} 第 ${series.items.length - revIdx} 轮`"
                @click="selectedBarRef = { seriesKey: series.key, barIndex: series.items.length - 1 - revIdx }"
              />
            </span>
            <span class="tl-bar-count tabular">{{ series.items.length }} 次</span>
          </div>
        </div>
        <div v-if="activeBar" class="tl-bar-detail">
          <div class="tl-bar-detail-head">
            <strong>{{ activeBar.series.name }}</strong>
            <span class="pill sm dot" :class="activeBar.bar.outcome === 'pass' ? 'tone-success' : activeBar.bar.outcome === 'fail' ? 'tone-danger' : 'tone-warning'">
              {{ activeBar.bar.outcome === 'pass' ? '通过' : activeBar.bar.outcome === 'fail' ? '异常 / 答错' : '请求报错' }}
            </span>
            <span class="tl-bar-detail-meta tabular">
              第 {{ activeBar.idx + 1 }}/{{ activeBar.series.items.length }} 轮 · {{ date(activeBar.bar.at) }}
              <template v-if="activeBar.bar.model"> · <code class="mono">{{ activeBar.bar.model }}</code></template>
              <template v-if="activeBar.bar.elapsedMs"> · {{ (activeBar.bar.elapsedMs / 1000).toFixed(1) }}s</template>
            </span>
            <div class="tl-bar-detail-actions">
              <button
                v-if="activeBar.bar.preview"
                type="button"
                class="tl-mini-btn"
                @click="copyBarPreview(activeBar.bar.preview!)"
              >
                <Check v-if="copiedBar" :size="12" /><Copy v-else :size="12" />
                {{ copiedBar ? '已复制' : '复制' }}
              </button>
              <button
                v-if="activeBar.bar.jobId && (!availableJobIds || availableJobIds.has(activeBar.bar.jobId))"
                type="button"
                class="tl-mini-btn is-primary"
                @click="emit('openReport', activeBar.bar.jobId!)"
              >
                <FileText :size="12" />完整报告
              </button>
            </div>
          </div>
          <pre class="tl-bar-detail-pre" :class="{ 'is-error': activeBar.bar.outcome === 'error', 'is-fail': activeBar.bar.outcome === 'fail' }">{{ activeBar.bar.preview || '（该轮无返回内容记录）' }}</pre>
        </div>
      </section>

      <section v-if="reversedSegments.length" class="tl-section">
        <div class="tl-sec-head">
          <h4>分段明细（由近到远）</h4>
        </div>
        <div class="tl-list">
          <div
            v-for="item in reversedSegments"
            :key="`row-${item.idx}`"
            class="tl-row"
            :class="{ active: activeSeg?.idx === item.idx }"
            @click="selectedIndex = item.idx"
          >
            <span class="pill sm dot" :class="item.seg.state === 'normal' ? 'tone-success' : 'tone-danger'">
              {{ item.seg.state === 'normal' ? '正常' : '降智' }}
            </span>
            <span class="tl-row-range tabular">{{ date(item.seg.start) }} → {{ item.seg.end ? date(item.seg.end) : '至今' }}</span>
            <strong class="tl-row-dur tabular">{{ formatDurMs(item.rawMs) }}</strong>
            <span class="tl-row-meta tabular">{{ item.seg.rounds }} 轮<template v-if="item.seg.blips"> · 容错{{ item.seg.blips }}</template></span>
          </div>
        </div>
      </section>
    </div>

    <template #footer>
      <ZButton v-if="account" @click="open = false; emit('openLifecycle', account.id)">查看完整生命周期档案</ZButton>
      <ZButton type="primary" @click="open = false">关闭</ZButton>
    </template>
  </ViewportDialog>
</template>

<style scoped>
.tl-body {
  display: flex;
  flex-direction: column;
  gap: 14px;
  font-size: 13px;
}
.tl-head {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}
.tl-rec-chip {
  font-size: 12px;
  color: #0369a1;
  background: rgba(14, 165, 233, 0.12);
  padding: 2px 8px;
  border-radius: 6px;
  font-weight: 500;
}
.tl-loading, .tl-meta {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  color: var(--label-3);
}
.tl-kpis {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
}
.tl-kpi {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 10px 12px;
  border-radius: var(--radius-md);
  background: var(--surface-fill);
}
.tl-kpi > span {
  font-size: 12px;
  color: var(--label-3);
}
.tl-kpi > strong {
  font-size: 18px;
  font-weight: 600;
  color: var(--label);
}
.tl-kpi > strong.tone-success { color: #0f8a5f; }
.tl-kpi > strong.tone-danger { color: #dc2626; }
.tl-kpi > small {
  font-size: 11.5px;
  color: var(--label-2);
}
.tl-section {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 12px 14px;
  border-radius: var(--radius-card);
  border: 1px solid var(--separator);
  background: var(--surface);
}
.tl-sec-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.tl-sec-head h4 {
  margin: 0;
  font-size: 13px;
  font-weight: 600;
  color: var(--label);
}
.tl-hint {
  font-size: 11.5px;
  color: var(--label-3);
}
.tl-legend {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  font-size: 11.5px;
  color: var(--label-2);
}
.tl-legend i {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-style: normal;
}
.tl-legend b {
  display: inline-block;
  width: 10px;
  height: 10px;
  border-radius: 3px;
}
.tl-legend b.is-normal { background: #10b981; }
.tl-legend b.is-degraded { background: #ef4444; }
.tl-track {
  display: flex;
  align-items: stretch;
  gap: 2px;
  height: 24px;
  padding: 2px;
  border-radius: 8px;
  background: var(--fill-2);
  overflow: hidden;
}
.tl-seg {
  border: 0;
  padding: 0;
  border-radius: 5px;
  cursor: pointer;
  opacity: 0.88;
  transition: opacity 0.12s ease, transform 0.12s ease, box-shadow 0.12s ease;
}
.tl-seg:hover, .tl-seg.active {
  opacity: 1;
  box-shadow: inset 0 0 0 1.5px rgb(255 255 255 / 80%);
}
.tl-seg.is-normal { background: #10b981; }
.tl-seg.is-degraded { background: #ef4444; }
.tl-axis {
  display: flex;
  justify-content: space-between;
  font-size: 11.5px;
  color: var(--label-3);
}
.tl-focus {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px 10px;
  padding: 8px 10px;
  border-radius: 8px;
  background: var(--surface-fill);
  font-size: 12px;
  color: var(--label-2);
}
.tl-focus b { color: var(--label); }
.tl-focus-meta { margin-left: auto; color: var(--label-3); }
.tl-empty {
  margin: 0;
  padding: 14px;
  text-align: center;
  color: var(--label-3);
  background: var(--surface-fill);
  border-radius: 8px;
}
.tl-bars {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.tl-bar-row {
  display: flex;
  align-items: center;
  gap: 10px;
}
.tl-bar-name {
  width: 72px;
  flex-shrink: 0;
  font-size: 12px;
  color: var(--label-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.tl-bar-strip {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  flex-wrap: nowrap;
  overflow-x: auto;
}
.tl-pill {
  display: inline-block;
  width: 6px;
  height: 18px;
  padding: 0;
  border: 0;
  border-radius: 2px;
  flex-shrink: 0;
  cursor: pointer;
  transition: transform 0.12s ease, box-shadow 0.12s ease;
}
.tl-pill:hover {
  transform: scaleY(1.16);
}
.tl-pill.active {
  transform: scaleY(1.22);
  box-shadow: 0 0 0 2px var(--surface), 0 0 0 3.5px var(--accent, #2563eb);
}
.tl-pill.is-pass { background: #10b981; }
.tl-pill.is-fail { background: #ef4444; }
.tl-pill.is-error { background: #f59e0b; }
.tl-bar-count {
  margin-left: auto;
  font-size: 11.5px;
  color: var(--label-3);
}
.tl-bar-detail {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 10px 12px;
  border-radius: 9px;
  background: var(--surface-fill);
  border: 1px solid var(--separator);
}
.tl-bar-detail-head {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px 8px;
  font-size: 12px;
}
.tl-bar-detail-meta {
  color: var(--label-3);
  font-size: 11.5px;
}
.tl-bar-detail-actions {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.tl-mini-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 24px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid var(--separator);
  background: var(--surface);
  color: var(--label-2);
  font-size: 11.5px;
  cursor: pointer;
  transition: background-color 0.12s ease, color 0.12s ease;
}
.tl-mini-btn:hover { background: var(--fill-1); color: var(--label); }
.tl-mini-btn.is-primary { color: var(--accent, #2563eb); border-color: rgba(37, 99, 235, 0.28); }
.tl-bar-detail-pre {
  margin: 0;
  padding: 8px 10px;
  border-radius: 6px;
  background: var(--surface);
  border: 1px solid var(--separator);
  font-family: var(--font-mono, ui-monospace, SFMono-Regular, Menlo, monospace);
  font-size: 12px;
  line-height: 1.5;
  color: var(--label);
  white-space: pre-wrap;
  word-break: break-word;
  max-height: 180px;
  overflow-y: auto;
  user-select: text;
}
.tl-bar-detail-pre.is-error { border-color: rgba(245, 158, 11, 0.45); color: #b45309; }
.tl-bar-detail-pre.is-fail { border-color: rgba(239, 68, 68, 0.35); }
.tl-list {
  display: flex;
  flex-direction: column;
  max-height: 210px;
  overflow-y: auto;
  gap: 4px;
}
.tl-row {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 6px 8px;
  border-radius: 7px;
  cursor: pointer;
  font-size: 12px;
  transition: background-color 0.12s ease;
}
.tl-row:hover, .tl-row.active {
  background: var(--fill-1);
}
.tl-row-range {
  color: var(--label-2);
  flex: 1;
  min-width: 0;
}
.tl-row-dur {
  color: var(--label);
  font-weight: 600;
}
.tl-row-meta {
  color: var(--label-3);
  min-width: 76px;
  text-align: right;
}
@media (max-width: 640px) {
  .tl-kpis { grid-template-columns: minmax(0, 1fr); }
  .tl-row { flex-wrap: wrap; gap: 4px 8px; }
  .tl-row-meta { text-align: left; }
}
</style>
