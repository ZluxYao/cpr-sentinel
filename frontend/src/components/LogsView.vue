<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import {
  ArrowDownLeft,
  ArrowUpRight,
  Check,
  CircleAlert,
  Copy,
  RefreshCw,
  ScrollText,
  Search,
  SearchX,
  ShieldAlert,
} from '@lucide/vue'
import { ZButton } from '@codex-proxy/ui/button'
import { ZInput } from '@codex-proxy/ui/input'
import { ZPagination } from '@codex-proxy/ui/pagination'
import { ZSelect } from '@codex-proxy/ui/select'
import { ZSwitch } from '@codex-proxy/ui/switch'
import ViewportDialog from './ViewportDialog.vue'
import { api, date } from '../api'
import { copyText } from '../clipboard'
import { planDisplayName, planStyle, planTierClass } from '../plans'
import type { RequestLogAttempt, RequestLogDetail, RequestLogItem, UpstreamErrorItem } from '../types'

const emit = defineEmits<{ error: [message: string] }>()

type LogMode = 'requests' | 'upstream_errors'
const mode = ref<LogMode>('requests')
const range = ref<'1h' | '3h' | 'today' | '24h' | '7d'>('3h')
const statusFilter = ref<'all' | 'success' | 'error'>('error')
const originFilter = ref<'' | 'upstream' | 'proxy' | 'connection' | 'unknown'>('')
const accountSearch = ref('')
const keySearch = ref('')
const modelSearch = ref('')
const opsSearch = ref('')
const hideProbeKey = ref(true)
const autoRefresh = ref(false)

const loading = ref(false)
const page = ref(1)
const pageSize = ref(30)
const total = ref(0)
const totalApproximate = ref(false)
const hiddenProbeCount = ref(0)
const probeKeyName = ref<string | null>(null)
const requestItems = ref<RequestLogItem[]>([])
const upstreamErrorItems = ref<UpstreamErrorItem[]>([])

const detailOpen = ref(false)
const detailLoading = ref(false)
const detailError = ref('')
const detail = ref<RequestLogDetail | null>(null)
const copiedField = ref('')

const rangeOptions = [
  { value: '1h', label: '近 1 小时' },
  { value: '3h', label: '近 3 小时' },
  { value: 'today', label: '今日' },
  { value: '24h', label: '近 24 小时' },
  { value: '7d', label: '近 7 天' },
]
const statusOptions = [
  { value: 'all', label: '全部状态' },
  { value: 'success', label: '仅成功' },
  { value: 'error', label: '仅失败' },
]
const originOptions = [
  { value: '', label: '全部归属' },
  { value: 'upstream', label: '上游故障' },
  { value: 'proxy', label: '网关/策略' },
  { value: 'connection', label: '连接异常' },
  { value: 'unknown', label: '未分类' },
]

const visibleRequests = computed(() => {
  if (!hideProbeKey.value || !probeKeyName.value || keySearch.value.trim()) return requestItems.value
  return requestItems.value.filter(r => r.clientApiKeyName !== probeKeyName.value)
})

const visibleOpsErrors = computed(() => {
  if (!hideProbeKey.value || !probeKeyName.value) return upstreamErrorItems.value
  return upstreamErrorItems.value.filter(r => r.clientApiKeyName !== probeKeyName.value)
})

let debounceTimer: ReturnType<typeof setTimeout> | undefined
let pollTimer: ReturnType<typeof setInterval> | undefined
let suppressPageWatch = false

function scheduleLoad(resetPage = false) {
  if (resetPage) page.value = 1
  if (debounceTimer) clearTimeout(debounceTimer)
  debounceTimer = setTimeout(() => { void loadLogs() }, 220)
}

async function loadLogs(silent = false) {
  if (!silent) loading.value = true
  try {
    if (mode.value === 'requests') {
      const effectiveStatus = originFilter.value ? 'error' : statusFilter.value
      const res = await api.logsRequests({
        page: page.value,
        pageSize: pageSize.value,
        range: range.value,
        status: effectiveStatus,
        errorOrigin: effectiveStatus === 'error' ? originFilter.value : undefined,
        account: accountSearch.value,
        keyName: keySearch.value,
        model: modelSearch.value,
        excludeProbeKey: hideProbeKey.value,
      })
      requestItems.value = res.items ?? []
      total.value = res.total ?? 0
      totalApproximate.value = Boolean(res.totalApproximate)
      hiddenProbeCount.value = res.hiddenProbeCount ?? 0
      if (res.currentPage && res.currentPage !== page.value) {
        suppressPageWatch = true
        page.value = res.currentPage
        suppressPageWatch = false
      }
      if (res.probeKeyName !== undefined) probeKeyName.value = res.probeKeyName ?? null
    } else {
      const res = await api.logsUpstreamErrors({
        page: page.value,
        pageSize: pageSize.value,
        range: range.value,
        search: opsSearch.value,
        model: modelSearch.value,
        excludeProbeKey: hideProbeKey.value,
      })
      upstreamErrorItems.value = res.items ?? []
      total.value = res.total ?? 0
      totalApproximate.value = Boolean(res.totalApproximate)
      hiddenProbeCount.value = res.hiddenProbeCount ?? 0
      if (res.currentPage && res.currentPage !== page.value) {
        suppressPageWatch = true
        page.value = res.currentPage
        suppressPageWatch = false
      }
      if (res.probeKeyName !== undefined) probeKeyName.value = res.probeKeyName ?? null
    }
  } catch (e) {
    if (!silent) emit('error', (e as Error).message)
  } finally {
    if (!silent) loading.value = false
  }
}

async function openDetail(requestId: string | null | undefined) {
  if (!requestId) return
  detailOpen.value = true
  detailLoading.value = true
  detailError.value = ''
  detail.value = null
  try {
    detail.value = await api.logsDetail(requestId)
  } catch (e) {
    detailError.value = (e as Error).message
  } finally {
    detailLoading.value = false
  }
}

async function copyVal(key: string, val: string | null | undefined) {
  if (!val) return
  if (await copyText(val)) {
    copiedField.value = key
    setTimeout(() => { if (copiedField.value === key) copiedField.value = '' }, 1600)
  }
}

watch(originFilter, val => {
  if (val && statusFilter.value !== 'error') statusFilter.value = 'error'
})
watch(statusFilter, val => {
  if (val !== 'error' && originFilter.value) originFilter.value = ''
})
watch([mode, range, statusFilter, originFilter, pageSize, hideProbeKey], () => {
  page.value = 1
  void loadLogs()
})
watch(page, () => {
  if (suppressPageWatch) return
  void loadLogs()
})
watch([accountSearch, keySearch, modelSearch, opsSearch], () => { scheduleLoad(true) })

watch(autoRefresh, on => {
  if (pollTimer) { clearInterval(pollTimer); pollTimer = undefined }
  if (on) {
    pollTimer = setInterval(() => {
      if (!detailOpen.value && !loading.value) void loadLogs(true)
    }, 10_000)
  }
})

onMounted(() => { void loadLogs() })
onUnmounted(() => {
  if (debounceTimer) clearTimeout(debounceTimer)
  if (pollTimer) clearInterval(pollTimer)
})

function shortTime(iso?: string | null, display?: string | null): string {
  if (iso) {
    const d = new Date(iso)
    if (!Number.isNaN(d.getTime())) {
      const m = String(d.getMonth() + 1).padStart(2, '0')
      const day = String(d.getDate()).padStart(2, '0')
      const hh = String(d.getHours()).padStart(2, '0')
      const mm = String(d.getMinutes()).padStart(2, '0')
      const ss = String(d.getSeconds()).padStart(2, '0')
      return `${m}-${day} ${hh}:${mm}:${ss}`
    }
  }
  return display || '—'
}

function isErrorOutcome(outcome: string | null | undefined): boolean {
  const s = (outcome || '').toLowerCase()
  return s === 'failed' || s === 'incomplete' || s === 'rejected'
}

function outcomeBadge(outcome: string | null | undefined, recovered?: boolean): { text: string; tone: string; pulse?: boolean } {
  const s = (outcome || '').toLowerCase()
  if (s === 'running' || s === 'in_progress' || s === 'pending') {
    return { text: '进行中', tone: 'tone-primary', pulse: true }
  }
  if (s === 'succeeded' || s === 'success') {
    return recovered
      ? { text: '重试成功', tone: 'tone-info' }
      : { text: '成功', tone: 'tone-success' }
  }
  if (s === 'cancelled') return { text: '已取消', tone: 'tone-neutral' }
  if (s === 'incomplete') return { text: '未完成', tone: 'tone-warning' }
  if (s === 'rejected') return { text: '被拒绝', tone: 'tone-danger' }
  if (s === 'failed') return { text: '失败', tone: 'tone-danger' }
  return { text: outcome || '未知', tone: 'tone-neutral' }
}

function originBadge(origin?: string | null, outcome?: string | null): { text: string; tone: string } | null {
  if (outcome !== undefined && !isErrorOutcome(outcome)) return null
  switch (origin) {
    case 'upstream': return { text: '上游故障', tone: 'tone-danger' }
    case 'proxy': return { text: '网关/策略', tone: 'tone-warning' }
    case 'connection': return { text: '连接异常', tone: 'tone-warning' }
    case 'client': return { text: '客户端侧', tone: 'tone-neutral' }
    case 'unknown': return { text: '未分类', tone: 'tone-neutral' }
    default: return null
  }
}

function statusCodeTone(code?: number | null): string {
  if (code == null) return 'tone-neutral'
  if (code >= 200 && code < 300) return 'tone-success'
  if (code === 429 || code === 408) return 'tone-warning'
  if (code >= 400) return 'tone-danger'
  return 'tone-neutral'
}

function shortTransport(t?: string | null): string {
  const s = (t || '').toLowerCase()
  if (!s) return ''
  if (s.includes('websocket') || s === 'ws') return 'WS'
  if (s.includes('sse')) return 'SSE'
  if (s.includes('http')) return 'HTTP'
  return s.toUpperCase()
}

function shortAuth(kind?: string | null): string {
  const s = (kind || '').toLowerCase()
  if (!s) return ''
  if (s.includes('siwc')) return 'SIWC'
  if (s.includes('oauth')) return 'OAuth'
  if (s.includes('api_key') || s.includes('apikey')) return 'API Key'
  return kind || ''
}

function shortUa(ua?: string | null): string {
  if (!ua) return ''
  const s = ua.trim()
  if (/codex/i.test(s)) return 'Codex'
  if (/claude/i.test(s)) return 'Claude'
  if (/cursor/i.test(s)) return 'Cursor'
  if (/openai/i.test(s)) return 'OpenAI SDK'
  if (/python|httpx|aiohttp/i.test(s)) return 'Python'
  if (/node|undici|axios/i.test(s)) return 'Node'
  if (/curl/i.test(s)) return 'curl'
  if (/mozilla|chrome|safari/i.test(s)) return 'Browser'
  return s.slice(0, 18)
}

function fmtMs(ms?: number | null): string {
  if (ms == null || !Number.isFinite(ms)) return '—'
  if (ms < 1000) return `${Math.round(ms)}ms`
  return `${(ms / 1000).toFixed(ms >= 10000 ? 1 : 2)}s`
}

function fmtTokens(n?: number | null): string {
  if (n == null || n === 0) return '0'
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`
  if (n >= 1000) return `${(n / 1000).toFixed(1)}K`
  return String(n)
}

function calcTps(item: RequestLogItem | RequestLogDetail): string {
  const out = item.tokenDetails?.outputTokens ?? 0
  const totalMs = item.latencyDetails?.upstreamResponseMs ?? item.latencyMs ?? 0
  if (!out || !totalMs) return ''
  const ttft = item.firstTokenLatencyMs ?? item.latencyDetails?.firstTextMs ?? item.latencyDetails?.firstReasoningMs ?? item.latencyDetails?.firstEventMs ?? 0
  const genMs = totalMs > ttft + 50 ? totalMs - ttft : totalMs
  const tps = (out * 1000) / Math.max(1, genMs)
  if (!Number.isFinite(tps) || tps <= 0) return ''
  return tps >= 100 ? `${Math.round(tps)} t/s` : `${tps.toFixed(1)} t/s`
}

function calcCacheRate(item: RequestLogItem | RequestLogDetail): string {
  const inp = item.tokenDetails?.inputTokens ?? 0
  const cached = item.tokenDetails?.cachedInputTokens ?? 0
  const denom = Math.max(inp, cached)
  if (!denom || !cached) return ''
  return `${Math.round((cached * 100) / denom)}%`
}

const latencyWaterfall = computed(() => {
  const d = detail.value
  if (!d) return []
  const ld = d.latencyDetails
  const totalMs = Math.max(d.latencyMs ?? 0, ld?.upstreamResponseMs ?? 0, 1)
  const items: { label: string; ms: number; pct: number; tone: string }[] = []
  const push = (label: string, ms: number | null | undefined, tone: string) => {
    if (ms != null && Number.isFinite(ms) && ms > 0) {
      items.push({ label, ms, pct: Math.min(100, Math.max(2, (ms / totalMs) * 100)), tone })
    }
  }
  push('网关准入', ld?.admissionDecisionMs, 'is-down')
  push('选号等待', ld?.accountSelectionWaitMs, 'is-down')
  push('WS 建连', ld?.wsConnectMs, 'is-up')
  push('上游响应头', ld?.upstreamHeadersMs, 'is-up')
  push('思考首字', ld?.firstReasoningMs, 'is-up')
  push('正文首字', ld?.firstTextMs ?? d.firstTokenLatencyMs, 'is-up')
  push('上游处理', ld?.openaiProcessingMs, 'is-up')
  push('上游总耗时', ld?.upstreamResponseMs, 'is-up')
  push('端到端总耗时', d.latencyMs, 'is-total')
  return items
})

function attemptTone(a: RequestLogAttempt): { text: string; tone: string } {
  return outcomeBadge(a.outcome, false)
}

function formatRawJson(val: unknown): string {
  if (val == null) return ''
  if (typeof val === 'string') {
    const trimmed = val.trim()
    if (!trimmed) return ''
    try {
      return JSON.stringify(JSON.parse(trimmed), null, 2)
    } catch {
      return trimmed
    }
  }
  try {
    return JSON.stringify(val, null, 2)
  } catch {
    return String(val)
  }
}

const detailClientStatus = computed(() => detail.value?.clientStatusCode ?? detail.value?.statusCode ?? null)

const detailIsSseStreamError = computed(() => {
  const d = detail.value
  if (!d) return false
  return isErrorOutcome(d.logicalOutcome) && detailClientStatus.value === 200
})

const hasDownstreamErrorBox = computed(() => {
  const d = detail.value
  if (!d) return false
  return Boolean(
    isErrorOutcome(d.logicalOutcome)
      || d.message
      || d.errorCode
      || d.errorKind,
  )
})

const downstreamCopyText = computed(() => {
  const d = detail.value
  if (!d) return ''
  return JSON.stringify({
    clientStatusCode: detailClientStatus.value,
    logicalOutcome: d.logicalOutcome,
    errorOrigin: d.errorOrigin ?? null,
    errorKind: d.errorKind ?? null,
    errorCode: d.errorCode ?? null,
    message: d.message ?? null,
  }, null, 2)
})

const upstreamErrorCopyText = computed(() => {
  const d = detail.value
  if (!d) return ''
  return JSON.stringify({
    upstreamStatusCode: d.upstreamStatusCode ?? null,
    websocketCloseCode: d.websocketCloseCode ?? null,
    upstreamRequestId: d.upstreamRequestId ?? null,
    upstreamError: d.upstreamError ?? null,
  }, null, 2)
})

const detailOpsErrors = computed<UpstreamErrorItem[]>(() => {
  const items = detail.value?.opsErrors ?? []
  return [...items].sort((a, b) => (a.attemptIndex ?? 9999) - (b.attemptIndex ?? 9999))
})

function opsErrorsForAttempt(attemptIndex: number): UpstreamErrorItem[] {
  return detailOpsErrors.value.filter(e => e.attemptIndex === attemptIndex)
}

const detailRawJson = computed(() => (detail.value ? formatRawJson(detail.value) : ''))
</script>

<template>
  <section class="view panel logs-view" aria-labelledby="logs-title" :aria-busy="loading">
    <header class="panel-head">
      <div class="panel-title">
        <span class="panel-icon"><ScrollText :size="18" aria-hidden="true" /></span>
        <div>
          <h2 id="logs-title">请求日志（上下游全链路）</h2>
          <p>左右分栏对照查看「下游客户端请求」与「上游账号实际执行 / 重试报错」，点击任意一行展开完整尝试轨迹与耗时瀑布。</p>
        </div>
      </div>
      <div class="panel-actions">
        <div class="nav-tabs logs-mode-tabs" role="tablist" aria-label="日志视角" :style="{ '--tab-count': 2, '--tab-index': mode === 'requests' ? 0 : 1 }">
          <span class="nav-thumb" aria-hidden="true" />
          <button type="button" role="tab" class="nav-tab" :class="{ active: mode === 'requests' }" :aria-selected="mode === 'requests'" @click="mode = 'requests'">上下游全链路</button>
          <button type="button" role="tab" class="nav-tab" :class="{ active: mode === 'upstream_errors' }" :aria-selected="mode === 'upstream_errors'" @click="mode = 'upstream_errors'">仅看上游异常</button>
        </div>
        <label class="logs-toggle-chip" title="每 10 秒自动静默刷新列表（打开详情弹窗时暂停）">
          <ZSwitch v-model="autoRefresh" />
          <span>自动刷新</span>
        </label>
        <ZButton :loading="loading" @click="loadLogs()"><template #icon><RefreshCw :size="15" /></template>刷新</ZButton>
      </div>
    </header>

    <div class="logs-filters">
      <ZSelect v-model="range" class="logs-sel" :options="rangeOptions" aria-label="时间范围" />
      <template v-if="mode === 'requests'">
        <ZSelect v-model="statusFilter" class="logs-sel" :options="statusOptions" aria-label="请求状态" />
        <ZSelect v-model="originFilter" class="logs-sel" :options="originOptions" aria-label="错误归属" />
        <ZInput v-model="accountSearch" class="logs-input" clearable placeholder="上游账号邮箱 / 名称" aria-label="筛选上游账号"><template #prefix><Search :size="14" /></template></ZInput>
        <ZInput v-model="keySearch" class="logs-input sm" clearable placeholder="下游 API Key" aria-label="筛选下游 Key" />
        <ZInput v-model="modelSearch" class="logs-input sm" clearable placeholder="模型名" aria-label="筛选模型" />
      </template>
      <template v-else>
        <ZInput v-model="opsSearch" class="logs-input wide" clearable placeholder="搜索错误码、账号、请求 ID 或报错内容" aria-label="搜索上游异常"><template #prefix><Search :size="14" /></template></ZInput>
        <ZInput v-model="modelSearch" class="logs-input sm" clearable placeholder="模型名" aria-label="筛选模型" />
      </template>
      <label v-if="probeKeyName" class="logs-toggle-chip" :title="`后端分页前自动排除哨兵检测计量 Key（${probeKeyName}）产生的探针测试日志，每页补满真实业务记录`">
        <ZSwitch v-model="hideProbeKey" />
        <span>排除测试 Key<small v-if="hideProbeKey && hiddenProbeCount > 0">（已排 {{ hiddenProbeCount }}）</small></span>
      </label>
      <span class="logs-count tabular">{{ totalApproximate ? '约' : '共' }} {{ total }} 条</span>
    </div>

    <!-- Mode 1: Split Downstream vs Upstream Request Logs -->
    <template v-if="mode === 'requests'">
      <div v-if="!visibleRequests.length" class="logs-empty" role="status">
        <SearchX :size="28" />
        <p v-if="loading">正在加载请求日志…</p>
        <p v-else-if="hideProbeKey && hiddenProbeCount > 0">当前筛选范围内共排除 {{ hiddenProbeCount }} 条测试 Key 探针日志，暂无真实业务记录；关闭「排除测试 Key」可查看探针日志。</p>
        <p v-else>当前筛选条件下暂无请求日志。</p>
      </div>
      <div v-else class="logs-table-wrap">
        <table class="logs-table">
          <thead>
            <tr>
              <th class="col-time">时间 / 结果</th>
              <th class="col-down"><span class="dir-tag is-down"><ArrowDownLeft :size="12" />下游部分（客户端 → 网关）</span></th>
              <th class="col-up"><span class="dir-tag is-up"><ArrowUpRight :size="12" />上游部分（网关 → 账号池）</span></th>
              <th class="col-cost">用量 / 耗时</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="item in visibleRequests"
              :key="item.id"
              class="log-row"
              :class="{ 'is-error': isErrorOutcome(item.logicalOutcome) }"
              @click="openDetail(item.id)"
            >
              <td class="col-time">
                <div class="log-cell-stack">
                  <time class="log-time tabular" :title="date(item.createdAt)">{{ shortTime(item.createdAt, item.createdAtDisplay) }}</time>
                  <div class="log-pill-row">
                    <span class="pill dot sm" :class="[outcomeBadge(item.logicalOutcome, item.recovered).tone, { pulse: outcomeBadge(item.logicalOutcome, item.recovered).pulse }]">{{ outcomeBadge(item.logicalOutcome, item.recovered).text }}</span>
                    <span v-if="originBadge(item.errorOrigin, item.logicalOutcome)" class="pill sm" :class="originBadge(item.errorOrigin, item.logicalOutcome)!.tone">{{ originBadge(item.errorOrigin, item.logicalOutcome)!.text }}</span>
                  </div>
                </div>
              </td>
              <td class="col-down">
                <div class="log-cell-stack">
                  <div class="log-line-main">
                    <span class="status-code tabular" :class="statusCodeTone(item.clientStatusCode)">{{ item.clientStatusCode ?? '—' }}</span>
                    <b class="log-primary" :title="item.clientApiKeyName || undefined">{{ item.clientApiKeyName || '未命名 Key' }}</b>
                    <span v-if="probeKeyName && item.clientApiKeyName === probeKeyName" class="mini-tag is-test">测试 Key</span>
                    <span v-if="shortTransport(item.clientTransport)" class="mini-tag">{{ shortTransport(item.clientTransport) }}</span>
                  </div>
                  <div class="log-line-sub">
                    <span class="mono">{{ item.requestedModel || item.model || '—' }}</span>
                    <span v-if="item.reasoningEffort" class="mini-tag">{{ item.reasoningEffort }}</span>
                    <span v-if="item.clientIp" class="muted tabular">{{ item.clientIp }}</span>
                    <span v-if="shortUa(item.userAgent)" class="muted" :title="item.userAgent || undefined">{{ shortUa(item.userAgent) }}</span>
                  </div>
                  <div v-if="item.errorMessage && isErrorOutcome(item.logicalOutcome)" class="log-err-line" :title="item.errorMessage">
                    {{ item.errorCode ? `[${item.errorCode}] ` : '' }}{{ item.errorMessage }}
                  </div>
                </div>
              </td>
              <td class="col-up">
                <div class="log-cell-stack">
                  <div class="log-line-main">
                    <span class="status-code tabular" :class="statusCodeTone(item.upstreamStatusCode)">{{ item.upstreamStatusCode ?? '—' }}</span>
                    <b class="log-primary" :title="item.accountEmail || item.accountName || undefined">
                      {{ item.accountEmail || item.accountName || (item.provider ? `${item.provider}（未命中账号）` : '未进入上游') }}
                    </b>
                    <span
                      v-if="item.accountPlanType"
                      class="pill sm plan-pill"
                      :class="planTierClass(item.accountPlanType)"
                      :style="planStyle(item.accountPlanType)"
                    >{{ planDisplayName(item.accountPlanType) }}</span>
                    <span v-if="shortAuth(item.authenticationKind)" class="mini-tag is-auth">{{ shortAuth(item.authenticationKind) }}</span>
                  </div>
                  <div class="log-line-sub">
                    <span class="mono">{{ item.upstreamModel || item.model || '—' }}</span>
                    <span v-if="shortTransport(item.upstreamTransport)" class="mini-tag">{{ shortTransport(item.upstreamTransport) }}</span>
                    <span v-if="item.recovered" class="mini-tag is-recovered">已自动换号恢复</span>
                    <span v-if="item.latencyDetails?.upstreamResponseMs != null" class="muted tabular">上游 {{ fmtMs(item.latencyDetails.upstreamResponseMs) }}</span>
                  </div>
                  <div v-if="item.upstreamErrorMessage" class="log-err-line" :title="item.upstreamErrorMessage">
                    {{ item.upstreamErrorMessage }}
                  </div>
                </div>
              </td>
              <td class="col-cost">
                <div class="log-cell-stack is-right tabular">
                  <div class="log-line-main is-right">
                    <b class="log-latency">{{ fmtMs(item.latencyMs) }}</b>
                    <span v-if="calcTps(item)" class="mini-tag is-tps">{{ calcTps(item) }}</span>
                  </div>
                  <div class="log-line-sub is-right">
                    <span v-if="item.firstTokenLatencyMs != null" class="muted">首字 {{ fmtMs(item.firstTokenLatencyMs) }}</span>
                    <span v-if="item.billing?.totalAmountDisplay" class="log-usd">{{ item.billing.totalAmountDisplay }}</span>
                  </div>
                  <div v-if="item.tokenDetails?.totalTokens" class="log-line-sub is-right muted">
                    <span>入 {{ fmtTokens(item.tokenDetails.inputTokens) }} · 出 {{ fmtTokens(item.tokenDetails.outputTokens) }}</span>
                    <span v-if="calcCacheRate(item)" class="log-cache">缓存 {{ calcCacheRate(item) }}</span>
                  </div>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>

    <!-- Mode 2: Upstream Operations Errors (includes intermediate retries that recovered) -->
    <template v-else>
      <div v-if="!visibleOpsErrors.length" class="logs-empty" role="status">
        <SearchX :size="28" />
        <p v-if="loading">正在加载上游异常日志…</p>
        <p v-else>当前时间范围内没有上游异常或换号重试记录。</p>
      </div>
      <div v-else class="logs-table-wrap">
        <table class="logs-table">
          <thead>
            <tr>
              <th class="col-time">发生时间 / 尝试</th>
              <th class="col-down"><span class="dir-tag is-down"><ArrowDownLeft :size="12" />下游来源（客户端）</span></th>
              <th class="col-up"><span class="dir-tag is-up"><ArrowUpRight :size="12" />上游故障现场（账号 / 错误详情）</span></th>
              <th class="col-cost">耗时 / 追踪</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="err in visibleOpsErrors"
              :key="err.id"
              class="log-row is-error"
              @click="err.requestId ? openDetail(err.requestId) : undefined"
            >
              <td class="col-time">
                <div class="log-cell-stack">
                  <time class="log-time tabular" :title="date(err.createdAt)">{{ shortTime(err.createdAt, err.createdAtDisplay) }}</time>
                  <div class="log-pill-row">
                    <span v-if="err.attemptIndex != null" class="pill sm tone-warning">第 #{{ err.attemptIndex }} 次尝试</span>
                    <span v-if="err.failureClass" class="pill sm tone-danger">{{ err.failureClass }}</span>
                  </div>
                </div>
              </td>
              <td class="col-down">
                <div class="log-cell-stack">
                  <div class="log-line-main">
                    <span class="status-code tabular" :class="statusCodeTone(err.clientStatusCode)">{{ err.clientStatusCode ?? '—' }}</span>
                    <b class="log-primary">{{ err.clientApiKeyName || '未命名 Key' }}</b>
                    <span v-if="shortTransport(err.clientTransport)" class="mini-tag">{{ shortTransport(err.clientTransport) }}</span>
                  </div>
                  <div class="log-line-sub">
                    <span class="mono">{{ err.requestedModel || err.model || '—' }}</span>
                    <span v-if="err.clientIp" class="muted tabular">{{ err.clientIp }}</span>
                    <span v-if="shortUa(err.userAgent)" class="muted">{{ shortUa(err.userAgent) }}</span>
                  </div>
                </div>
              </td>
              <td class="col-up">
                <div class="log-cell-stack">
                  <div class="log-line-main">
                    <span class="status-code tabular" :class="statusCodeTone(err.upstreamStatusCode)">{{ err.upstreamStatusCode ?? '—' }}</span>
                    <b class="log-primary">{{ err.accountEmail || err.accountName || err.provider || '未知账号' }}</b>
                    <span
                      v-if="err.accountPlanType"
                      class="pill sm plan-pill"
                      :class="planTierClass(err.accountPlanType)"
                      :style="planStyle(err.accountPlanType)"
                    >{{ planDisplayName(err.accountPlanType) }}</span>
                    <span v-if="err.providerErrorCode" class="mini-tag is-err-code mono">{{ err.providerErrorCode }}</span>
                  </div>
                  <div class="log-line-sub">
                    <span class="mono">{{ err.upstreamModel || err.model || '—' }}</span>
                    <span v-if="shortTransport(err.transport)" class="mini-tag">{{ shortTransport(err.transport) }}</span>
                    <span v-if="err.upstreamSendState" class="muted">发送状态：{{ err.upstreamSendState }}</span>
                  </div>
                  <div v-if="err.message || err.errorDetails" class="log-err-line" :title="err.errorDetails || err.message">
                    {{ err.message || err.errorDetails }}
                  </div>
                </div>
              </td>
              <td class="col-cost">
                <div class="log-cell-stack is-right tabular">
                  <b class="log-latency">{{ fmtMs(err.latencyMs) }}</b>
                  <ZButton v-if="err.requestId" size="small" variant="text" @click.stop="openDetail(err.requestId)">全链路详情</ZButton>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>

    <div v-if="total > 0" class="list-footer">
      <ZPagination v-model:current-page="page" v-model:page-size="pageSize" :total="total" :page-sizes="[20, 30, 50, 100]" />
    </div>

    <!-- Full Upstream + Downstream Trace Detail Dialog -->
    <ViewportDialog v-model="detailOpen" title="上下游全链路诊断详情" width="58rem">
      <div v-if="detailLoading" class="logs-empty"><p>正在读取请求上下游详情与尝试轨迹…</p></div>
      <div v-else-if="detailError" class="notice tone-danger" role="alert"><CircleAlert :size="16" /><span>{{ detailError }}</span></div>
      <div v-else-if="detail" class="log-detail">
        <div class="ld-banner">
          <div class="ld-banner-left">
            <span class="pill dot" :class="[outcomeBadge(detail.logicalOutcome, detail.recovered).tone, { pulse: outcomeBadge(detail.logicalOutcome, detail.recovered).pulse }]">{{ outcomeBadge(detail.logicalOutcome, detail.recovered).text }}</span>
            <span v-if="originBadge(detail.errorOrigin, detail.logicalOutcome)" class="pill" :class="originBadge(detail.errorOrigin, detail.logicalOutcome)!.tone">{{ originBadge(detail.errorOrigin, detail.logicalOutcome)!.text }}</span>
            <span class="ld-status-flow tabular">
              <span class="status-code" :class="statusCodeTone(detailClientStatus)">下游 {{ detailClientStatus ?? '—' }}</span>
              <span class="ld-flow-arrow" aria-hidden="true">→</span>
              <span class="status-code" :class="statusCodeTone(detail.upstreamStatusCode)">上游 {{ detail.upstreamStatusCode ?? '—' }}</span>
              <span v-if="detail.websocketCloseCode != null" class="status-code tone-warning">WS {{ detail.websocketCloseCode }}</span>
            </span>
            <span v-if="detail.attemptCount && detail.attemptCount > 1" class="pill tone-info">共 {{ detail.attemptCount }} 次上游尝试</span>
            <button type="button" class="ld-id-btn mono" title="点击复制请求 ID" @click="copyVal('reqId', detail.requestId || detail.id)">
              <span>{{ detail.requestId || detail.id }}</span>
              <Check v-if="copiedField === 'reqId'" :size="12" />
              <Copy v-else :size="12" />
            </button>
          </div>
          <div class="ld-banner-right tabular">
            <span v-if="calcTps(detail)" class="mini-tag is-tps">{{ calcTps(detail) }}</span>
            <b>{{ fmtMs(detail.latencyMs) }}</b>
            <span v-if="detail.billing?.totalAmountDisplay" class="log-usd">{{ detail.billing.totalAmountDisplay }}</span>
          </div>
        </div>

        <div class="ld-split">
          <!-- Downstream Card -->
          <section class="ld-card is-down">
            <header class="ld-card-head">
              <span class="dir-tag is-down"><ArrowDownLeft :size="13" />下游部分（客户端 → 网关）</span>
              <span class="status-code tabular" :class="statusCodeTone(detailClientStatus)">
                HTTP {{ detailClientStatus ?? '—' }}
              </span>
            </header>
            <dl class="ld-kv">
              <div><dt>发生时间</dt><dd class="tabular">{{ date(detail.createdAt) }}</dd></div>
              <div><dt>入口路径</dt><dd class="mono">{{ detail.route || '—' }} · {{ shortTransport(detail.clientTransport) || detail.protocol || '—' }}</dd></div>
              <div><dt>请求模型</dt><dd class="mono">{{ detail.requestedModel || detail.model || '—' }}<template v-if="detail.reasoningEffort"> ({{ detail.reasoningEffort }})</template></dd></div>
              <div><dt>路由分组</dt><dd>{{ detail.routingGroupNamesSnapshot?.length ? detail.routingGroupNamesSnapshot.join('、') : (detail.routingScope || '—') }}</dd></div>
              <div><dt>客户端 IP</dt><dd class="tabular">{{ detail.clientIp || '—' }}</dd></div>
              <div><dt>User-Agent</dt><dd class="ld-wrap">{{ detail.userAgent || '—' }}</dd></div>
              <div><dt>Token 用量</dt><dd class="tabular">
                输入 {{ fmtTokens(detail.tokenDetails?.inputTokens) }}
                <template v-if="detail.tokenDetails?.cachedInputTokens">（缓存 {{ fmtTokens(detail.tokenDetails.cachedInputTokens) }} / {{ calcCacheRate(detail) }}）</template>
                · 输出 {{ fmtTokens(detail.tokenDetails?.outputTokens) }}
                <template v-if="detail.tokenDetails?.reasoningOutputTokens">（思考 {{ fmtTokens(detail.tokenDetails.reasoningOutputTokens) }}）</template>
              </dd></div>
              <div v-if="detail.billing"><dt>费用明细</dt><dd class="tabular">
                合计 <b>{{ detail.billing.totalAmountDisplay }}</b>
                <span class="muted">（入 {{ detail.billing.inputAmountDisplay }} · 缓 {{ detail.billing.cacheReadAmountDisplay }} · 出 {{ detail.billing.outputAmountDisplay }}）</span>
              </dd></div>
            </dl>
            <div v-if="hasDownstreamErrorBox" class="ld-down-err">
              <div class="ld-box-head">
                <span class="ld-box-title">
                  <CircleAlert :size="14" />
                  <b>返回给下游的信息</b>
                </span>
                <div class="ld-box-tags">
                  <span class="status-code tabular" :class="statusCodeTone(detailClientStatus)">HTTP {{ detailClientStatus ?? '—' }}</span>
                  <span v-if="detail.errorKind" class="mini-tag mono">{{ detail.errorKind }}</span>
                  <span v-if="detail.errorCode" class="mini-tag is-err-code mono">{{ detail.errorCode }}</span>
                  <button type="button" class="ld-copy-mini" title="复制下游返回信息" @click="copyVal('downErr', downstreamCopyText)">
                    <Check v-if="copiedField === 'downErr'" :size="11" />
                    <Copy v-else :size="11" />
                    <span>{{ copiedField === 'downErr' ? '已复制' : '复制' }}</span>
                  </button>
                </div>
              </div>
              <p v-if="detailIsSseStreamError" class="ld-sse-hint">SSE 响应头已先返回 HTTP 200，后续中断/错误经流内事件透传给下游客户端。</p>
              <p v-if="detail.message" class="ld-box-msg">{{ detail.message }}</p>
              <p v-else class="ld-box-note">无网关摘要消息，请结合右侧上游原始错误判断。</p>
              <p class="ld-box-note">注：CPR 宿主不落库完整下游响应正文 JSON，此处展示网关记录的下游状态码、错误类型、错误码与返回消息。</p>
            </div>
          </section>

          <!-- Upstream Card -->
          <section class="ld-card is-up">
            <header class="ld-card-head">
              <span class="dir-tag is-up"><ArrowUpRight :size="13" />上游部分（网关 → 账号池）</span>
              <span class="ld-card-codes tabular">
                <span class="status-code" :class="statusCodeTone(detail.upstreamStatusCode)">HTTP {{ detail.upstreamStatusCode ?? '—' }}</span>
                <span v-if="detail.websocketCloseCode != null" class="status-code tone-warning">WS {{ detail.websocketCloseCode }}</span>
              </span>
            </header>
            <dl class="ld-kv">
              <div><dt>命中账号</dt><dd class="ld-wrap"><b>{{ detail.accountEmail || detail.accountName || '未命中账号' }}</b><template v-if="detail.accountName && detail.accountEmail && detail.accountName !== detail.accountEmail"> <span class="muted">({{ detail.accountName }})</span></template></dd></div>
              <div><dt>提供方 / 通道</dt><dd>{{ detail.provider || '—' }}<template v-if="shortAuth(detail.authenticationKind)"> · {{ shortAuth(detail.authenticationKind) }}</template><template v-if="detail.serviceTier"> · {{ detail.serviceTier }}</template></dd></div>
              <div><dt>上游模型</dt><dd class="mono">{{ detail.upstreamModel || detail.model || '—' }}</dd></div>
              <div><dt>上游传输</dt><dd>{{ shortTransport(detail.upstreamTransport) || '—' }}<template v-if="detail.httpVersion"> · {{ detail.httpVersion }}</template><template v-if="detail.websocketPool?.kind"> · WS池 {{ detail.websocketPool.kind }}</template></dd></div>
              <div v-if="detail.upstreamRequestId"><dt>上游请求 ID</dt><dd>
                <button type="button" class="ld-id-btn mono" title="点击复制上游请求 ID" @click="copyVal('upId', detail.upstreamRequestId)">
                  <span>{{ detail.upstreamRequestId }}</span>
                  <Check v-if="copiedField === 'upId'" :size="12" />
                  <Copy v-else :size="12" />
                </button>
              </dd></div>
              <div v-if="detail.latencyDetails?.capacityTotalSlots != null"><dt>当时并发</dt><dd class="tabular">{{ detail.latencyDetails.capacityUsedSlots ?? 0 }} / {{ detail.latencyDetails.capacityTotalSlots }}</dd></div>
              <div v-if="detail.retryAfterMs != null"><dt>Retry-After</dt><dd class="tabular">{{ fmtMs(detail.retryAfterMs) }}</dd></div>
              <div v-if="detail.upstreamConnectionExitReason || detail.continuationUnavailableReason">
                <dt>连接 / 续接</dt>
                <dd class="ld-wrap">{{ [detail.upstreamConnectionExitReason, detail.continuationUnavailableReason].filter(Boolean).join(' · ') }}</dd>
              </div>
            </dl>
            <div v-if="detail.upstreamError" class="ld-up-err">
              <div class="ld-box-head">
                <span class="ld-box-title">
                  <ShieldAlert :size="14" />
                  <b>上游原始错误</b>
                </span>
                <div class="ld-box-tags">
                  <span v-if="detail.upstreamStatusCode != null" class="status-code tabular" :class="statusCodeTone(detail.upstreamStatusCode)">HTTP {{ detail.upstreamStatusCode }}</span>
                  <span v-if="detail.websocketCloseCode != null" class="status-code tone-warning tabular">WS {{ detail.websocketCloseCode }}</span>
                  <span v-if="detail.upstreamError.code" class="mini-tag is-err-code mono">{{ detail.upstreamError.code }}</span>
                  <span v-if="detail.upstreamError.errorType && detail.upstreamError.errorType !== detail.upstreamError.code" class="mini-tag mono">{{ detail.upstreamError.errorType }}</span>
                  <button type="button" class="ld-copy-mini" title="复制上游原始错误" @click="copyVal('upErr', upstreamErrorCopyText)">
                    <Check v-if="copiedField === 'upErr'" :size="11" />
                    <Copy v-else :size="11" />
                    <span>{{ copiedField === 'upErr' ? '已复制' : '复制' }}</span>
                  </button>
                </div>
              </div>
              <p v-if="detail.upstreamError.message" class="ld-box-msg">{{ detail.upstreamError.message }}</p>
              <div v-if="detail.upstreamError.param || detail.upstreamError.lastEventType || detail.upstreamError.closeReason" class="ld-up-err-meta">
                <span v-if="detail.upstreamError.param"><b>参数位置：</b><code class="mono">{{ detail.upstreamError.param }}</code></span>
                <span v-if="detail.upstreamError.lastEventType"><b>最后事件：</b><code class="mono">{{ detail.upstreamError.lastEventType }}</code></span>
                <span v-if="detail.upstreamError.closeReason"><b>关闭原因：</b>{{ detail.upstreamError.closeReason }}</span>
              </div>
            </div>
          </section>
        </div>

        <!-- Upstream Raw Error Body / Local Cause Chain (from CPR ops_errors) -->
        <section v-if="detailOpsErrors.length" class="ld-section">
          <h4>上游原始报错正文与本地原因链（{{ detailOpsErrors.length }} 条）</h4>
          <div class="ld-ops-list">
            <article v-for="(oe, idx) in detailOpsErrors" :key="oe.id || idx" class="ld-ops-item">
              <div class="ld-ops-head">
                <span v-if="oe.attemptIndex != null" class="pill sm tone-warning">第 #{{ oe.attemptIndex }} 次尝试</span>
                <span class="status-code tabular" :class="statusCodeTone(oe.upstreamStatusCode)">上游 HTTP {{ oe.upstreamStatusCode ?? '—' }}</span>
                <span class="status-code tabular" :class="statusCodeTone(oe.clientStatusCode)">下游 HTTP {{ oe.clientStatusCode ?? '—' }}</span>
                <span v-if="oe.providerErrorCode" class="mini-tag is-err-code mono">{{ oe.providerErrorCode }}</span>
                <span v-if="oe.failureClass" class="mini-tag">{{ oe.failureClass }}</span>
                <span v-if="oe.accountEmail || oe.accountName" class="muted">{{ oe.accountEmail || oe.accountName }}</span>
                <span v-if="oe.upstreamRequestId" class="mono muted ld-ops-reqid" :title="oe.upstreamRequestId">{{ oe.upstreamRequestId }}</span>
                <button
                  type="button"
                  class="ld-copy-mini ld-ops-copy"
                  title="复制该条原始报错"
                  @click="copyVal(`ops-${idx}`, formatRawJson(oe.errorDetails || oe.message || ''))"
                >
                  <Check v-if="copiedField === `ops-${idx}`" :size="11" />
                  <Copy v-else :size="11" />
                  <span>{{ copiedField === `ops-${idx}` ? '已复制' : '复制原文' }}</span>
                </button>
              </div>
              <p v-if="oe.message" class="ld-ops-msg">{{ oe.message }}</p>
              <pre v-if="oe.errorDetails" class="ld-raw-pre mono">{{ formatRawJson(oe.errorDetails) }}</pre>
            </article>
          </div>
        </section>

        <!-- Latency Waterfall -->
        <section v-if="latencyWaterfall.length" class="ld-section">
          <h4>耗时阶段拆解</h4>
          <div class="ld-waterfall tabular">
            <div v-for="step in latencyWaterfall" :key="step.label" class="ld-wf-row">
              <span class="ld-wf-label">{{ step.label }}</span>
              <span class="ld-wf-track"><i :class="step.tone" :style="{ width: `${step.pct}%` }" /></span>
              <b class="ld-wf-val">{{ fmtMs(step.ms) }}</b>
            </div>
          </div>
        </section>

        <!-- Upstream Attempts Timeline -->
        <section v-if="detail.attempts?.length" class="ld-section">
          <h4>上游尝试轨迹（{{ detail.attempts.length }} 次）</h4>
          <div class="ld-attempts">
            <article v-for="a in detail.attempts" :key="a.id" class="ld-attempt">
              <div class="ld-attempt-head">
                <span class="pill sm tone-neutral">#{{ a.attemptIndex }}</span>
                <span class="pill dot sm" :class="attemptTone(a).tone">{{ attemptTone(a).text }}</span>
                <span v-if="a.statusCode != null" class="status-code tabular" :class="statusCodeTone(a.statusCode)">HTTP {{ a.statusCode }}</span>
                <b>{{ a.accountEmail || a.accountName || a.provider || '未知账号' }}</b>
                <span v-if="a.model" class="mono muted">{{ a.model }}</span>
                <span v-if="shortTransport(a.transport)" class="mini-tag">{{ shortTransport(a.transport) }}</span>
                <span v-if="a.downstreamCommitted === true" class="mini-tag is-committed">已交付下游</span>
                <span v-else-if="a.downstreamCommitted === false" class="mini-tag">未交付（可安全换号）</span>
                <b class="ld-attempt-lat tabular">{{ fmtMs(a.latencyMs) }}</b>
              </div>
              <div v-if="a.failureClass || a.providerErrorCode || a.sendState" class="ld-attempt-meta">
                <span v-if="a.failureClass" class="text-danger">分类：{{ a.failureClass }}</span>
                <span v-if="a.providerErrorCode" class="mono text-danger">错误码：{{ a.providerErrorCode }}</span>
                <span v-if="a.sendState" class="muted">发送状态：{{ a.sendState }}</span>
                <span v-if="a.firstTokenMs != null" class="muted tabular">首字 {{ fmtMs(a.firstTokenMs) }}</span>
              </div>
              <div v-if="detail.attempts.length > 1 && opsErrorsForAttempt(a.attemptIndex).length" class="ld-attempt-errs">
                <div v-for="(ae, aeIdx) in opsErrorsForAttempt(a.attemptIndex)" :key="ae.id || aeIdx" class="ld-attempt-err-item">
                  <p v-if="ae.message" class="ld-ops-msg">{{ ae.message }}</p>
                  <pre v-if="ae.errorDetails" class="ld-raw-pre sm mono">{{ formatRawJson(ae.errorDetails) }}</pre>
                </div>
              </div>
            </article>
          </div>
        </section>

        <!-- Full Detail Raw JSON Drawer -->
        <details class="ld-raw-details">
          <summary class="ld-raw-summary">
            <span>查看详情原始 JSON（含上下游字段与原始报错）</span>
            <button type="button" class="ld-copy-mini" @click.stop.prevent="copyVal('rawJson', detailRawJson)">
              <Check v-if="copiedField === 'rawJson'" :size="11" />
              <Copy v-else :size="11" />
              <span>{{ copiedField === 'rawJson' ? '已复制' : '复制 JSON' }}</span>
            </button>
          </summary>
          <pre class="ld-raw-pre mono">{{ detailRawJson }}</pre>
        </details>
      </div>
      <template #footer>
        <ZButton @click="detailOpen = false">关闭</ZButton>
      </template>
    </ViewportDialog>
  </section>
</template>

<style scoped>
.logs-view { display: flex; flex-direction: column; gap: 12px; }
.logs-mode-tabs { flex: none; }
.logs-mode-tabs .nav-tab { padding: 0 14px; }
.logs-toggle-chip {
  display: inline-flex; align-items: center; gap: 6px; height: 32px; padding: 0 10px;
  border-radius: var(--radius-control); border: 1px solid var(--separator);
  background: var(--surface-fill); color: var(--label-2); font-size: 12.5px; cursor: pointer;
  white-space: nowrap;
}
.logs-toggle-chip small { color: var(--label-3); }
.logs-filters {
  display: flex; align-items: center; flex-wrap: wrap; gap: 8px;
}
.logs-sel { width: 124px; flex: 0 0 auto; }
.logs-input { width: 190px; flex: 1 1 160px; max-width: 240px; }
.logs-input.sm { width: 145px; flex: 0 1 155px; max-width: 180px; }
.logs-input.wide { flex: 1 1 260px; max-width: 360px; }
.logs-count { margin-left: auto; font-size: 12px; color: var(--label-3); white-space: nowrap; }

.logs-empty {
  display: flex; flex-direction: column; align-items: center; gap: 8px;
  padding: 40px 16px; color: var(--label-3); font-size: 13px; text-align: center;
}

.logs-table-wrap { width: 100%; overflow-x: auto; border: 1px solid var(--separator); border-radius: var(--radius-md); }
.logs-table { width: 100%; border-collapse: collapse; font-size: 12.5px; }
.logs-table thead th {
  text-align: left; padding: 9px 10px; font-size: 12px; font-weight: 600;
  color: var(--label-2); background: var(--surface-fill); border-bottom: 1px solid var(--separator);
  white-space: nowrap;
}
.logs-table tbody td {
  padding: 9px 10px; border-bottom: 1px solid var(--separator); vertical-align: top;
}
.logs-table tbody tr:last-child td { border-bottom: 0; }
.log-row { cursor: pointer; transition: background-color var(--dur-hover) var(--ease-out); }
.log-row:hover td { background: color-mix(in srgb, var(--fill-1) 70%, transparent); }
.log-row.is-error td:first-child { box-shadow: inset 3px 0 0 var(--red); }

.col-time { width: 122px; white-space: nowrap; }
.col-down { min-width: 205px; border-left: 1px solid var(--separator); }
.col-up { min-width: 225px; border-left: 1px solid var(--separator); }
.col-cost { width: 148px; border-left: 1px solid var(--separator); text-align: right; white-space: nowrap; }

.dir-tag {
  display: inline-flex; align-items: center; gap: 4px; padding: 2px 8px; border-radius: 999px;
  font-size: 11.5px; font-weight: 600;
}
.dir-tag.is-down { background: var(--accent-tint); color: var(--accent-text); }
.dir-tag.is-up { background: color-mix(in srgb, var(--teal-text) 14%, transparent); color: var(--teal-text); }

.log-cell-stack { display: flex; flex-direction: column; gap: 4px; min-width: 0; }
.log-cell-stack.is-right { align-items: flex-end; }
.log-time { font-size: 12px; color: var(--label-2); }
.log-pill-row { display: flex; align-items: center; gap: 4px; flex-wrap: wrap; }
.log-line-main { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; min-width: 0; }
.log-line-main.is-right { justify-content: flex-end; }
.log-primary {
  font-weight: 600; color: var(--label); max-width: 240px;
  overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}
.log-line-sub {
  display: flex; align-items: center; gap: 6px; flex-wrap: wrap;
  font-size: 11.5px; color: var(--label-2);
}
.log-line-sub.is-right { justify-content: flex-end; }
.log-err-line {
  font-size: 11.5px; color: var(--red-text); line-height: 1.4;
  display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2;
  overflow: hidden; word-break: break-word;
}

.status-code {
  display: inline-flex; align-items: center; height: 19px; padding: 0 6px; border-radius: 5px;
  font-size: 11px; font-weight: 600; background: var(--fill-1); color: var(--label-2);
}
.status-code.tone-success { background: var(--green-tint); color: var(--green-text); }
.status-code.tone-warning { background: var(--orange-tint); color: var(--orange-text); }
.status-code.tone-danger { background: var(--red-tint); color: var(--red-text); }

.mini-tag {
  display: inline-flex; align-items: center; height: 18px; padding: 0 6px; border-radius: 5px;
  font-size: 10.5px; font-weight: 600; background: var(--fill-1); color: var(--label-2); white-space: nowrap;
}
.mini-tag.is-test { background: var(--orange-tint); color: var(--orange-text); }
.mini-tag.is-auth { background: var(--surface-fill); border: 1px solid var(--separator); color: var(--label-2); }
.mini-tag.is-recovered { background: var(--accent-tint); color: var(--accent-text); }
.mini-tag.is-tps { background: var(--green-tint); color: var(--green-text); }
.mini-tag.is-err-code { background: var(--red-tint); color: var(--red-text); }
.mini-tag.is-committed { background: var(--green-tint); color: var(--green-text); }

.log-latency { font-weight: 600; color: var(--label); }
.log-usd { font-weight: 600; color: var(--teal-text); }
.log-cache { color: var(--accent-text); font-weight: 500; }

/* Detail Dialog */
.log-detail { display: flex; flex-direction: column; gap: 14px; font-size: 12.5px; }
.ld-banner {
  display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap;
  padding: 10px 14px; border-radius: var(--radius-md); background: var(--surface-fill); border: 1px solid var(--separator);
}
.ld-banner-left, .ld-banner-right { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.ld-id-btn {
  display: inline-flex; align-items: center; gap: 5px; padding: 2px 8px; border-radius: 6px;
  border: 1px solid var(--separator); background: var(--surface); color: var(--label-2);
  font-size: 11.5px; cursor: pointer; max-width: 100%; overflow: hidden;
}
.ld-id-btn span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 260px; }
.ld-id-btn:hover { border-color: var(--accent); color: var(--accent-text); }

.ld-split { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
.ld-card {
  display: flex; flex-direction: column; gap: 10px; padding: 12px 14px;
  border-radius: var(--radius-md); border: 1px solid var(--separator); background: var(--surface);
}
.ld-card.is-down { box-shadow: inset 0 3px 0 var(--accent); }
.ld-card.is-up { box-shadow: inset 0 3px 0 var(--teal-text); }
.ld-card-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.ld-kv { display: flex; flex-direction: column; gap: 6px; margin: 0; }
.ld-kv > div { display: grid; grid-template-columns: 78px minmax(0, 1fr); gap: 8px; align-items: baseline; }
.ld-kv dt { font-size: 11.5px; color: var(--label-3); }
.ld-kv dd { margin: 0; color: var(--label); min-width: 0; }
.ld-wrap { overflow-wrap: anywhere; word-break: break-word; }
.ld-err { color: var(--red-text); overflow-wrap: anywhere; }

.ld-up-err {
  padding: 9px 11px; border-radius: var(--radius-sm);
  background: var(--red-tint); border: 1px solid color-mix(in srgb, var(--red) 30%, transparent);
  color: var(--red-text); display: flex; flex-direction: column; gap: 6px;
}
.ld-down-err {
  padding: 9px 11px; border-radius: var(--radius-sm);
  background: var(--surface-fill); border: 1px solid color-mix(in srgb, var(--accent) 30%, var(--separator));
  color: var(--label); display: flex; flex-direction: column; gap: 6px;
}
.ld-status-flow { display: inline-flex; align-items: center; gap: 4px; flex-wrap: wrap; }
.ld-flow-arrow { color: var(--label-3); font-size: 11px; }
.ld-card-codes { display: inline-flex; align-items: center; gap: 4px; flex-wrap: wrap; }
.ld-box-head {
  display: flex; align-items: center; justify-content: space-between; gap: 6px; flex-wrap: wrap;
}
.ld-box-title { display: inline-flex; align-items: center; gap: 5px; font-size: 12px; }
.ld-box-tags { display: inline-flex; align-items: center; gap: 4px; flex-wrap: wrap; }
.ld-box-msg { margin: 0; font-size: 12px; line-height: 1.5; overflow-wrap: anywhere; word-break: break-word; }
.ld-sse-hint {
  margin: 0; padding: 4px 8px; border-radius: 5px; font-size: 11.5px; line-height: 1.45;
  background: var(--orange-tint); color: var(--orange-text);
}
.ld-box-note { margin: 0; font-size: 11px; line-height: 1.45; color: var(--label-3); }
.ld-up-err-meta {
  display: flex; flex-direction: column; gap: 3px; font-size: 11.5px; line-height: 1.45;
  padding-top: 4px; border-top: 1px dashed color-mix(in srgb, var(--red) 28%, transparent);
  overflow-wrap: anywhere;
}
.ld-copy-mini {
  display: inline-flex; align-items: center; gap: 3px; height: 20px; padding: 0 7px; border-radius: 5px;
  border: 1px solid var(--separator); background: var(--surface); color: var(--label-2);
  font-size: 11px; cursor: pointer; white-space: nowrap;
}
.ld-copy-mini:hover { border-color: var(--accent); color: var(--accent-text); }

.ld-ops-list { display: flex; flex-direction: column; gap: 8px; }
.ld-ops-item {
  padding: 10px 12px; border-radius: var(--radius-md);
  background: var(--surface-fill); border: 1px solid var(--separator);
  display: flex; flex-direction: column; gap: 6px;
}
.ld-ops-head { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; font-size: 11.5px; }
.ld-ops-reqid { max-width: 180px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.ld-ops-copy { margin-left: auto; }
.ld-ops-msg { margin: 0; font-size: 12px; color: var(--red-text); line-height: 1.45; overflow-wrap: anywhere; }

.ld-raw-pre {
  margin: 0; padding: 9px 11px; border-radius: var(--radius-sm);
  background: var(--surface); border: 1px solid var(--separator);
  color: var(--label); font-size: 11.5px; line-height: 1.5;
  max-height: 240px; overflow: auto; white-space: pre-wrap; word-break: break-word;
}
.ld-raw-pre.sm { max-height: 160px; font-size: 11px; }
.ld-attempt-errs {
  display: flex; flex-direction: column; gap: 6px; padding-top: 6px;
  border-top: 1px dashed var(--separator);
}
.ld-attempt-err-item { display: flex; flex-direction: column; gap: 4px; }

.ld-raw-details {
  border: 1px solid var(--separator); border-radius: var(--radius-md);
  background: var(--surface-fill); padding: 8px 12px;
}
.ld-raw-summary {
  display: flex; align-items: center; justify-content: space-between; gap: 8px;
  font-size: 12px; font-weight: 600; color: var(--label-2); cursor: pointer; list-style: none;
}
.ld-raw-summary::-webkit-details-marker { display: none; }
.ld-raw-details[open] .ld-raw-summary { margin-bottom: 8px; }

.ld-section { display: flex; flex-direction: column; gap: 8px; }
.ld-section h4 { font-size: 13px; font-weight: 600; color: var(--label); }
.ld-waterfall {
  display: flex; flex-direction: column; gap: 6px; padding: 10px 12px;
  border-radius: var(--radius-md); background: var(--surface-fill); border: 1px solid var(--separator);
}
.ld-wf-row { display: grid; grid-template-columns: 84px minmax(0, 1fr) 68px; align-items: center; gap: 10px; font-size: 12px; }
.ld-wf-label { color: var(--label-2); }
.ld-wf-track { height: 7px; border-radius: 999px; background: var(--fill-2); overflow: hidden; }
.ld-wf-track i { display: block; height: 100%; border-radius: 999px; }
.ld-wf-track i.is-down { background: var(--accent); }
.ld-wf-track i.is-up { background: var(--teal-text); }
.ld-wf-track i.is-total { background: var(--green); }
.ld-wf-val { text-align: right; color: var(--label); }

.ld-attempts { display: flex; flex-direction: column; gap: 8px; }
.ld-attempt {
  padding: 10px 12px; border-radius: var(--radius-md);
  background: var(--surface-fill); border: 1px solid var(--separator);
  display: flex; flex-direction: column; gap: 6px;
}
.ld-attempt-head { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
.ld-attempt-lat { margin-left: auto; color: var(--label); }
.ld-attempt-meta { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; font-size: 11.5px; }

@media (max-width: 820px) {
  .ld-split { grid-template-columns: minmax(0, 1fr); }
}
</style>
