<script setup lang="ts">
import { computed, nextTick, ref, useId, watch } from 'vue'
import { ZButton } from '@codex-proxy/ui/button'
import { ZInput } from '@codex-proxy/ui/input'
import { ZSelect } from '@codex-proxy/ui/select'
import { ZSegmented } from '@codex-proxy/ui/segmented'
import { ZSwitch } from '@codex-proxy/ui/switch'
import {
  Activity, ArchiveRestore, ArrowDown, ArrowUp, BellRing, CalendarClock, Check, ChevronDown, ChevronLeft, CircleAlert, Clock, Copy, DatabaseBackup, Download, Fingerprint, FolderOpen,
  Info, KeyRound, ListChecks, MousePointerClick, Plus, RefreshCw, RotateCcw, Save, Send, ShieldAlert, SlidersHorizontal, Trash2, TriangleAlert, Undo2, Upload, UserX, Zap,
} from '@lucide/vue'
import PassiveHelp from './PassiveHelp.vue'
import { createRequestId } from '../request-id'
import { emptySchedule, matchesSchedule, normalizeSchedules, period, useNormalGroupList } from '../schedules'
import { api, date, statusLabels } from '../api'
import { copyText } from '../clipboard'
import { detectionMethodLabels, detectionMethodsOf, detectionModel, usesDetectionMethod } from '../types'
import type { PassiveRule, Account, Bank, Banks, Config, DetectionMethod, EncryptedReasoningMode, FastModeTier, ProbeCase, ProbeMatchMode, ProbeRole, SchedulePlan, ScheduleStates, SiwcStatus, ErrorTrigger, Group, TriggerCode, WeComState } from '../types'

const props = defineProps<{ config: Config; scheduleStates: ScheduleStates; revision: number; banks: Banks; keys: { id: string; name: string }[]; accounts: Account[]; accountsReady: boolean; groups: Group[]; selected: string[]; nextDue: number | null; scheduleError: string | null; busy: boolean; errorTrigger?: ErrorTrigger; wecomState?: WeComState; siwcStatus?: SiwcStatus | null; pending?: string }>()
const emit = defineEmits<{ save: [config: Config]; run:[id:string]; downgrade:[]; bank: [operation: 'check' | 'apply' | 'rollback' | 'builtin']; applyNaming: []; applyWeights: []; wecomState: [state: WeComState]; refreshSiwc: []; notice: [message: string]; error: [message: string] }>()

const uid = useId()
const id = (name: string) => `${uid}-${name}`

const sectionGroups = [
  { label: '检测进程', items: [
    { key: 'request', label: '检测请求', icon: SlidersHorizontal },
    { key: 'rules', label: '降智检测', icon: ShieldAlert },
    { key: 'probes', label: '题库与时间线', icon: ListChecks },
    { key: 'actions', label: '降智处理', icon: UserX },
  ] },
  { label: '触发方式', items: [
    { key: 'manual', label: '手动触发', icon: MousePointerClick },
    { key: 'passive', label: '被动检测', icon: Activity },
    { key: 'trigger', label: '日志触发', icon: BellRing },
    { key: 'schedule', label: '定时检测', icon: CalendarClock },
  ] },
  { label: '插件管理', items: [
    { key: 'siwc', label: 'SIWC 联动', icon: KeyRound },
    { key: 'wecom', label: '企微通知', icon: Send },
    { key: 'bank', label: '指纹库', icon: Fingerprint },
    { key: 'backup', label: '配置备份', icon: DatabaseBackup },
  ] },
]
const currentSection = defineModel<string>('section', { required: true })
const savebar = ref<HTMLElement>()
const panel = ref<HTMLElement>()
async function showSection(key: string) {
  editingId.value = null
  currentSection.value = key
  if (key === 'siwc') emit('refreshSiwc')
  await nextTick()
  panel.value?.focus({ preventScroll: true })
  if (panel.value && savebar.value) {
    const overlap = savebar.value.getBoundingClientRect().bottom + 12 - panel.value.getBoundingClientRect().top
    if (overlap > 0) window.scrollBy({ top: -overlap, behavior: 'instant' })
  }
}

const fingerprintOpen = defineModel<boolean>('fingerprintOpen', { required: true })
const generalOpen = defineModel<boolean>('generalOpen', { required: true })
async function showFingerprintModel(field = 'model') {
  fingerprintOpen.value = true
  await showSection('rules')
  const input = document.getElementById(id(field))
  input?.focus({ preventScroll: true })
  input?.scrollIntoView({ block: 'center', behavior: 'instant' })
}

function normalizeFilters(config: Config) {
  config.passive ??= {enabled:false, plans:[], groups:[], rules:['gpt-6.3-astra','gpt-6.2-astra','gpt-6.2-sol','gpt-6.1-sol'].map(model => {
    const target = model.endsWith('-astra') ? 0.98 : null
    return {model,safety:'auto',httpTopP:target,wsTopP:target}
  })}
  config.detectionMethod ??= 'fingerprint'
  config.probeModel = (config.probeModel ?? 'gpt-6.3-astra').trim() || 'gpt-6.3-astra'
  config.probeCases ??= []
  config.timeline ??= { tolerantErrors: 2, recoverRuns: 1, streakIgnoreHours: 0 }
  config.timeline.streakIgnoreHours = 0
  config.recovery ??= { enabled: false, observeHours: 24, minPassRounds: 1, observeTolerantErrors: 1, autoEnableOnRestore: true, autoRestoreGroup: true }
  config.probeJitterMaxMs ??= 1500
  config.naming ??= {
    enabled: false, format: '{状态码}-{档位码}-{套餐}-{邮箱}', normalCode: '0', recoveringCode: '1', degradedCode: '2',
    tiers: {
      team5x: { code: '0', label: 'team5x' }, team: { code: '0', label: 'team' },
      pro500: { code: '1', label: 'pro500' }, pro200: { code: '2', label: 'pro200' }, pro100: { code: '3', label: 'pro100' },
      pro: { code: '2', label: 'pro' }, plus: { code: '4', label: 'plus' },
      go: { code: '6', label: 'go' }, free: { code: '9', label: 'free' }, unknown: { code: '8', label: 'unknown' },
    },
  }
  config.naming.tiers.team5x ??= { code: '0', label: 'team5x' }
  config.naming.tiers.team ??= { code: '0', label: 'team' }
  config.naming.tiers.pro500 ??= { code: '1', label: 'pro500' }
  config.naming.tiers.pro200 ??= { code: '2', label: 'pro200' }
  config.naming.tiers.pro100 ??= { code: '3', label: 'pro100' }
  config.naming.tiers.pro ??= { code: '2', label: 'pro' }
  config.naming.tiers.plus ??= { code: '4', label: 'plus' }
  config.naming.tiers.go ??= { code: '6', label: 'go' }
  config.naming.tiers.free ??= { code: '9', label: 'free' }
  config.naming.tiers.unknown ??= { code: '8', label: 'unknown' }
  config.weights ??= {
    defaultWeight: 1,
    tiers: { team5x: 100, team: 100, pro500: 1, pro200: 1, pro100: 1, pro: 1, plus: 1, go: 1, free: 1, unknown: 1 },
  }
  config.weights.defaultWeight ??= 1
  config.weights.tiers ??= {}
  config.weights.tiers.team5x ??= 100
  config.weights.tiers.team ??= 100
  config.weights.tiers.pro500 ??= 1
  config.weights.tiers.pro200 ??= 1
  config.weights.tiers.pro100 ??= 1
  config.weights.tiers.pro ??= 1
  config.weights.tiers.plus ??= 1
  config.weights.tiers.go ??= 1
  config.weights.tiers.free ??= 1
  config.weights.tiers.unknown ??= 1
  config.fastMode ??= {
    enabled: false,
    defaultMode: 'default',
    tiers: { team5x: 'fast', team: 'fast', pro500: 'default', pro200: 'default', pro100: 'default', pro: 'default', plus: 'default', go: 'default', free: 'default', unknown: 'default' },
    accounts: {},
  }
  config.fastMode.enabled ??= false
  config.fastMode.defaultMode ??= 'default'
  config.fastMode.tiers ??= {}
  config.fastMode.tiers.team5x ??= 'fast'
  config.fastMode.tiers.team ??= 'fast'
  config.fastMode.tiers.pro500 ??= 'default'
  config.fastMode.tiers.pro200 ??= 'default'
  config.fastMode.tiers.pro100 ??= 'default'
  config.fastMode.tiers.pro ??= 'default'
  config.fastMode.tiers.plus ??= 'default'
  config.fastMode.tiers.go ??= 'default'
  config.fastMode.tiers.free ??= 'default'
  config.fastMode.tiers.unknown ??= 'default'
  config.fastMode.accounts ??= {}
  config.stripEncryptedReasoning ??= 'off'
  config.quotaEstimate ??= {
    enabled: true, expiryWarnDays: 7, estimateFromUsage: true, useLimit: true, countBy: 'verdict', todayUsageMode: 'real',
    planQuota: { plus: 70, team: 70, team5x: 350, pro: 1100, pro100: 550, pro200: 1100, pro500: 2800, go: 30 },
  }
  config.quotaEstimate.planQuota.team5x ??= 350
  config.quotaEstimate.useLimit ??= true
  config.quotaEstimate.countBy ??= 'verdict'
  config.quotaEstimate.todayUsageMode ??= 'real'
  config.wecom ??= {
    enabled: false,
    webhookUrl: '',
    notifyOnDegraded: true,
    notifyOnRecovering: false,
    notifyOnRestored: true,
    digestEnabled: false,
    digestKind: 'daily',
    digestTime: '08:30',
    digestIntervalMinutes: 360,
    digestTimezone: 'Asia/Shanghai',
    reportMode: 'standard',
    customTemplate: '',
    expiringDays: 7,
    upgradeStreakDays: 7,
    digestSchedules: [
      { id: 'morning', name: '早报 · 昨日总结', enabled: true, kind: 'daily', time: '08:30', intervalMinutes: 360, usageWindow: 'yesterday', reportMode: 'standard', customTemplate: '' },
      { id: 'evening', name: '晚报 · 今日播报', enabled: true, kind: 'daily', time: '19:30', intervalMinutes: 360, usageWindow: 'today', reportMode: 'standard', customTemplate: '' },
    ],
  }
  config.wecom.briefTemplate ??= ''
  config.wecom.standardTemplate ??= ''
  if (!config.wecom.digestSchedules?.length) {
    config.wecom.digestSchedules = [
      {
        id: 'morning',
        name: '早报 · 昨日总结',
        enabled: true,
        kind: config.wecom.digestKind || 'daily',
        time: config.wecom.digestTime || '08:30',
        intervalMinutes: config.wecom.digestIntervalMinutes || 360,
        usageWindow: 'yesterday',
        reportMode: config.wecom.reportMode || 'standard',
        customTemplate: '',
      },
      {
        id: 'evening',
        name: '晚报 · 今日播报',
        enabled: true,
        kind: 'daily',
        time: '19:30',
        intervalMinutes: 360,
        usageWindow: 'today',
        reportMode: config.wecom.reportMode || 'standard',
        customTemplate: '',
      },
    ]
  }
  config.triggerPlans ??= []
  config.triggerGroups ??= []
  config.skipDetectConfirm ??= false
  config.pendingGroupId ??= ''
  config.moveBeforeDetection ??= false
  config.autoRestore ??= false
  config.onlyMoveFromNormalGroups ??= false
  config.restoreOriginal ??= false
  config.manualRestoreOriginal ??= false
  config.siwcIntegration = Boolean(config.siwcIntegration)
  normalizeSchedules(config)
  useNormalGroupList(config)
}
const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value))
const aliasText = (config: Config) => Object.entries(config.aliases).map(([a, b]) => `${a}=${b}`).join('\n')
const splitCodes = (text: string) => text.split(/[,，\s]+/).filter(Boolean)
const parseCodes = (text: string) => splitCodes(text).map(code => /^\d+$/.test(code) ? Number(code) : code)
const uniqueCodes = (codes: TriggerCode[]) => [...new Set(codes)]
function parseAliases(text: string): Record<string, string> | null {
  const mapping: Record<string, string> = {}
  for (const line of text.split('\n').filter(l => l.trim())) {
    const i = line.indexOf('=')
    if (i < 1 || !line.slice(i + 1).trim()) return null
    mapping[line.slice(0, i).trim()] = line.slice(i + 1).trim()
  }
  return mapping
}

const cfg = ref<Config>(clone(props.config))
normalizeFilters(cfg.value)
const siwcBusy = ref('')
async function recheckSiwcPlugin() {
  siwcBusy.value = 'check'
  try {
    emit('refreshSiwc')
  } finally {
    setTimeout(() => { siwcBusy.value = '' }, 300)
  }
}
async function syncSiwcBindingFromSettings() {
  siwcBusy.value = 'sync'
  try {
    const res = await api.siwcSync()
    emit('refreshSiwc')
    emit('notice', `已为 CPR SIWC 双授权补全并同步 upstream 适配器绑定（当前接管 ${res.enabledAccountIds.length} 个账号，配置版本 r${res.configRevision}）。`)
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    siwcBusy.value = ''
  }
}
const passive = computed(() => cfg.value.passive!)
const safetyOptions = [
  {value:'auto',label:'自动（推荐）'},
  {value:'disabled',label:'关闭时复测'},
  {value:'missing',label:'缺少标记时复测'},
  {value:'disabled_or_missing',label:'关闭或缺少时复测'},
  {value:'off',label:'不检查'},
]
const sampleFields = [{key:'httpTopP',label:'HTTP top_p'},{key:'wsTopP',label:'WS top_p'}] as const
function setSample(rule:PassiveRule, key:'httpTopP'|'wsTopP', event:Event) {
  const input = event.target as HTMLInputElement
  rule[key] = input.value === '' ? null : input.valueAsNumber
}
async function addRule() {
  passive.value.rules.push({model:'',safety:'off',httpTopP:0.98,wsTopP:0.98})
  await nextTick()
  panel.value?.querySelector<HTMLInputElement>('.passive-rule:last-child input')?.focus()
}
const passiveError = computed(() => {
  const p = passive.value
  if (p.enabled && !p.rules.length) return '请添加至少一个检测模型。'
  const seen = new Set<string>()
  for (const rule of p.rules) {
    const id = rule.model.toLowerCase().replace(/^openai\//,'').replace(/:.*/,'').replace(/-fast$/,'')
    if (!id || /\s/.test(rule.model) || new TextEncoder().encode(rule.model).length>128) return '请填写有效的上游模型名。'
    if (seen.has(id)) return '模型重复，请合并 '+rule.model+' 的规则。'
    seen.add(id)
    if (rule.safety==='off' && rule.httpTopP==null && rule.wsTopP==null) return '请为 '+rule.model+' 设置至少一项检测内容。'
    if ([rule.httpTopP,rule.wsTopP].some(n=>n!=null && !(n>=0 && n<=1))) return 'top_p 须在 0–1 之间。'
  }
  if (p.enabled && !cfg.value.keyId) return '请先在「检测请求」中选择计量 Key。'
  return ''
})
const confirmBeforeDetect = computed({ get: () => !cfg.value.skipDetectConfirm, set: on => { cfg.value.skipDetectConfirm = !on } })
const editingId = ref<string|null>(null)
const editing = computed(() => cfg.value.schedules?.find(p => p.id === editingId.value))
const methodOptions = (Object.keys(detectionMethodLabels) as DetectionMethod[]).map(value => ({value, label: detectionMethodLabels[value]}))
const confirmationOptions = [{value: '', label: '不要求额外复检'}, ...methodOptions]
const selectedMethods = computed(() => detectionMethodsOf(cfg.value))
const methodHelp: Record<DetectionMethod, string> = {
  fingerprint: '发送数字挑战，按指纹库匹配结果判定。可在下方单独指定模型。',
  audio: '发送 10 ms 的 demo.wav。完整回复 NONE 或明确拒绝音频计为命中，AUDIO 或 audio_too_short 计为未命中。',
  top_p: '发送文本请求，不指定 top_p。上游返回 0.98 计为命中，1.0 计为未命中，其他值或缺失时证据不足。',
  probe: '按自定义题库（如糖果推理、tibo 探针）发问并校验回答，支持判定题与观察题。',
}
const matchModeOptions: { value: ProbeMatchMode; label: string }[] = [
  { value: 'number', label: '数字匹配（整数）' },
  { value: 'contains', label: '包含匹配' },
  { value: 'exact', label: '精确匹配' },
  { value: 'regex', label: '正则匹配' },
]
const probeRoleOptions: { value: ProbeRole; label: string }[] = [
  { value: 'verdict', label: '判定题（答错计降智）' },
  { value: 'observe', label: '观察题（仅记色条）' },
]
function addProbeCase() {
  const list = cfg.value.probeCases ??= []
  const idx = list.length + 1
  list.push({
    id: `probe-${Date.now().toString(36)}-${idx}`,
    name: `探针题目 ${idx}`,
    enabled: true,
    role: 'verdict',
    prompt: '',
    expected: '',
    matchMode: 'contains',
    model: '',
    reasoningEffort: '',
  })
}
function moveProbeCase(index: number, shift: number) {
  const list = cfg.value.probeCases
  if (!list) return
  const target = index + shift
  if (target < 0 || target >= list.length) return
  const [item] = list.splice(index, 1)
  list.splice(target, 0, item)
}
function removeProbeCase(index: number) {
  cfg.value.probeCases?.splice(index, 1)
}
const probeCasesError = computed(() => {
  const list = cfg.value.probeCases ?? []
  if (list.length > 32) return '题库最多配置 32 道题目。'
  const seen = new Set<string>()
  let enabledVerdict = 0
  for (const c of list) {
    if (!c.id || !/^[A-Za-z0-9._-]{1,64}$/.test(c.id) || seen.has(c.id)) return `题目 ID 无效或重复：${c.id || '空'}`
    seen.add(c.id)
    if (!c.name.trim() || c.name.trim().length > 64) return '题目名称须为 1–64 个字符。'
    if (!c.prompt.trim()) return `题目「${c.name}」的提示词不能为空。`
    if (!c.expected.trim()) return `题目「${c.name}」的期望答案不能为空。`
    if (c.matchMode === 'number' && !/^\d+$/.test(c.expected.trim())) return `题目「${c.name}」选择数字匹配时，期望答案须为纯整数。`
    if (c.matchMode === 'regex') {
      try { new RegExp(c.expected) } catch { return `题目「${c.name}」的正则表达式无效。` }
    }
    if (c.enabled && c.role === 'verdict') enabledVerdict++
  }
  if (usesDetectionMethod(cfg.value, 'probe') && enabledVerdict === 0) return '启用题库检测时，请至少启用一道「判定题」。'
  const tl = cfg.value.timeline
  if (tl) {
    if (!Number.isInteger(tl.tolerantErrors) || tl.tolerantErrors < 0 || tl.tolerantErrors > 10) return '偶发错误容忍次数须为 0–10 的整数。'
    if (!Number.isInteger(tl.recoverRuns) || tl.recoverRuns < 1 || tl.recoverRuns > 10) return '恢复正常所需连续轮数须为 1–10 的整数。'
    if (!Number.isInteger(tl.streakIgnoreHours) || tl.streakIgnoreHours < 0 || tl.streakIgnoreHours > 168) return '短降智忽略时长须为 0–168 小时。'
  }
  const qe = cfg.value.quotaEstimate
  if (qe) {
    if (!Number.isInteger(qe.expiryWarnDays) || qe.expiryWarnDays < 1 || qe.expiryWarnDays > 365) return '快到期提醒天数须为 1–365 天。'
    for (const [k, v] of Object.entries(qe.planQuota)) {
      if (!Number.isFinite(v) || v <= 0 || v > 1_000_000) return `套餐 ${k} 的 7 天额度须在 0–1000000 美元之间。`
    }
  }
  return ''
})
const wecomError = computed(() => {
  const w = cfg.value.wecom
  if (!w) return ''
  const url = (w.webhookUrl || '').trim()
  if (w.enabled && !url) return '开启企业微信通知前，请先填写 Webhook 地址。'
  if (url && !/^https:\/\/\S+/.test(url)) return 'Webhook 地址须为有效的 HTTPS URL。'
  if (!Number.isInteger(w.expiringDays) || w.expiringDays < 1 || w.expiringDays > 365) return '到期提醒天数须为 1–365 天。'
  if (!Number.isInteger(w.upgradeStreakDays) || w.upgradeStreakDays < 1 || w.upgradeStreakDays > 365) return '可升级连续正常天数须为 1–365 天。'
  if ([...(w.briefTemplate || '')].length > 3500) return '精简日报模板不能超过 3500 字符。'
  if ([...(w.standardTemplate || '')].length > 3500) return '标准汇总模板不能超过 3500 字符。'
  if ([...(w.customTemplate || '')].length > 3500) return '自定义模板不能超过 3500 字符。'
  const slots = w.digestSchedules ?? []
  if (slots.length > 12) return '企微定时日报最多配置 12 条计划。'
  for (const s of slots) {
    if (!s.name.trim()) return '企微定时日报名称不能为空。'
    if (s.kind === 'daily' && !/^([01]\d|2[0-3]):[0-5]\d$/.test(s.time || '')) return `定时日报「${s.name}」的时刻须为 HH:MM。`
    if (s.kind === 'interval' && (!Number.isInteger(s.intervalMinutes) || s.intervalMinutes < 15 || s.intervalMinutes > 43200)) return `定时日报「${s.name}」的间隔须为 15–43200 分钟。`
    if (w.enabled && w.digestEnabled && s.enabled && s.reportMode === 'custom' && !(s.customTemplate || '').trim() && !w.customTemplate.trim()) {
      return `定时日报「${s.name}」选择了自定义模板，请先填写模板内容。`
    }
  }
  return ''
})
const wecomReportModes = [
  { value: 'brief', label: '精简日报' },
  { value: 'standard', label: '标准运营汇总' },
  { value: 'custom', label: '自定义模板' },
]
const wecomUsageWindowOptions = [
  { value: 'yesterday', label: '昨日全天使用量' },
  { value: 'today', label: '今日截至当前使用量' },
]
const wecomTemplateVars = [
  { key: 'slot_name', label: '计划名称' },
  { key: 'now_date', label: '日期' },
  { key: 'now_time', label: '时间' },
  { key: 'usage_window_label', label: '用量周期' },
  { key: 'usage_usd', label: '真实消费' },
  { key: 'usage_requests', label: '真实请求' },
  { key: 'usage_tokens', label: '真实Token' },
  { key: 'usage_cache_rate', label: '真实缓存率' },
  { key: 'usage_test_usd', label: '测试消费' },
  { key: 'usage_test_requests', label: '测试请求' },
  { key: 'usage_test_tokens', label: '测试Token' },
  { key: 'usage_all_usd', label: '全部消费' },
  { key: 'yesterday_usd', label: '昨日真实' },
  { key: 'today_usd', label: '今日真实' },
  { key: 'paid_total', label: '付费总数' },
  { key: 'normal_rate', label: '正常率' },
  { key: 'normal_total', label: '正常数' },
  { key: 'degraded_total', label: '降智数' },
  { key: 'recovering_total', label: '观察中' },
  { key: 'pro_total', label: 'Pro总数' },
  { key: 'pro_normal', label: '正常Pro' },
  { key: 'pro_degraded', label: '降智Pro' },
  { key: 'plus_total', label: 'Plus总数' },
  { key: 'plus_normal', label: '正常Plus' },
  { key: 'plus_degraded', label: '降智Plus' },
  { key: 'quota_max_unlimited', label: '不限总额' },
  { key: 'quota_max_limited', label: '限额总额' },
  { key: 'quota_remaining_unlimited', label: '剩余(不限)' },
  { key: 'quota_remaining_limited', label: '剩余(按限制)' },
  { key: 'expiring_count', label: '快到期数' },
  { key: 'renew_on_count', label: '续订数' },
  { key: 'renew_off_count', label: '不续数' },
  { key: 'upgrade_plus_count', label: '可升级Plus' },
  { key: 'total_output_usd', label: '累计产额' },
]
const wecomPreviewText = ref('')
const wecomVars = ref<Record<string, string> | null>(null)
const wecomPresets = ref<{ brief: string; standard: string } | null>(null)
const wecomPreviewSlotId = ref('')
const wecomEditMode = ref<'brief' | 'standard' | 'custom'>('brief')
const wecomTplField = ref<HTMLTextAreaElement>()
const wecomCopyNotice = ref('')
const wecomBusy = ref('')
const showWebhook = ref(false)
const activeWeComSlot = computed(() => {
  const slots = cfg.value.wecom?.digestSchedules ?? []
  return slots.find(s => s.id === wecomPreviewSlotId.value) ?? slots.find(s => s.enabled) ?? slots[0] ?? null
})
watch(() => activeWeComSlot.value?.reportMode, (mode) => {
  if (mode === 'brief' || mode === 'standard' || mode === 'custom') {
    wecomEditMode.value = mode
  }
}, { immediate: true })
function effectiveWeComTemplate(mode: 'brief' | 'standard' | 'custom'): string {
  const w = cfg.value.wecom
  const presets = wecomPresets.value
  if (!w) return ''
  if (mode === 'brief') return (w.briefTemplate || '').trim() ? (w.briefTemplate || '') : (presets?.brief || '')
  if (mode === 'standard') return (w.standardTemplate || '').trim() ? (w.standardTemplate || '') : (presets?.standard || '')
  return w.customTemplate || ''
}
const activeWeComTemplateText = computed({
  get: () => effectiveWeComTemplate(wecomEditMode.value),
  set: (val: string) => {
    const w = cfg.value.wecom
    if (!w) return
    if (wecomEditMode.value === 'brief') {
      w.briefTemplate = val === (wecomPresets.value?.brief || '') ? '' : val
    } else if (wecomEditMode.value === 'standard') {
      w.standardTemplate = val === (wecomPresets.value?.standard || '') ? '' : val
    } else {
      w.customTemplate = val
    }
  },
})
const wecomRenderedPreview = computed(() => {
  const vars = wecomVars.value
  const presets = wecomPresets.value
  const w = cfg.value.wecom
  const slot = activeWeComSlot.value
  if (!vars || !presets || !w || !slot) return wecomPreviewText.value
  const isYest = slot.usageWindow === 'yesterday'
  const merged: Record<string, string> = {
    ...vars,
    slot_name: slot.name || '定时汇总',
    expiring_days: String(w.expiringDays ?? 7),
    upgrade_days: String(w.upgradeStreakDays ?? 7),
    usage_window_label: isYest ? (vars.yesterday_label || '昨日全天') : (vars.today_label || '今日截至当前'),
    usage_usd: isYest ? (vars.yesterday_usd || '—') : (vars.today_usd || '—'),
    usage_tokens: isYest ? (vars.yesterday_tokens || '—') : (vars.today_tokens || '—'),
    usage_requests: isYest ? (vars.yesterday_requests || '—') : (vars.today_requests || '—'),
    usage_cache_rate: isYest ? (vars.yesterday_cache_rate || '—') : (vars.today_cache_rate || '—'),
    usage_test_usd: isYest ? (vars.yesterday_test_usd || '—') : (vars.today_test_usd || '—'),
    usage_test_tokens: isYest ? (vars.yesterday_test_tokens || '—') : (vars.today_test_tokens || '—'),
    usage_test_requests: isYest ? (vars.yesterday_test_requests || '—') : (vars.today_test_requests || '—'),
    usage_all_usd: isYest ? (vars.yesterday_all_usd || '—') : (vars.today_all_usd || '—'),
    usage_all_tokens: isYest ? (vars.yesterday_all_tokens || '—') : (vars.today_all_tokens || '—'),
    usage_all_requests: isYest ? (vars.yesterday_all_requests || '—') : (vars.today_all_requests || '—'),
  }
  const mode = wecomEditMode.value
  const tpl = mode === 'brief'
    ? ((w.briefTemplate || '').trim() || presets.brief)
    : mode === 'custom'
      ? (w.customTemplate.trim() || (w.standardTemplate || '').trim() || presets.standard)
      : ((w.standardTemplate || '').trim() || presets.standard)
  return tpl.replace(/\{\{(\w+)\}\}/g, (m, k) => merged[k] ?? m)
})
async function loadWeComPreview(forceRefresh = false) {
  if (wecomBusy.value) return
  wecomBusy.value = 'preview'
  try {
    const slotId = activeWeComSlot.value?.id
    const r = await api.wecomPreview(cfg.value.wecom, { slotId, forceRefresh })
    wecomPreviewText.value = r.markdown
    wecomVars.value = r.vars
    wecomPresets.value = r.presets
    emit('wecomState', r.state)
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    wecomBusy.value = ''
  }
}
watch(currentSection, section => {
  if (section === 'wecom' && !wecomVars.value && !wecomBusy.value) {
    loadWeComPreview(false)
  }
})
function addWeComSlot() {
  const w = cfg.value.wecom
  if (!w) return
  const list = w.digestSchedules ??= []
  if (list.length >= 12) return
  const id = `slot-${Date.now().toString(36)}`
  list.push({
    id,
    name: `定时日报 ${list.length + 1}`,
    enabled: true,
    kind: 'daily',
    time: '12:00',
    intervalMinutes: 360,
    usageWindow: 'today',
    reportMode: 'standard',
    customTemplate: '',
  })
  wecomPreviewSlotId.value = id
}
function removeWeComSlot(id: string) {
  const w = cfg.value.wecom
  if (!w?.digestSchedules || w.digestSchedules.length <= 1) return
  w.digestSchedules = w.digestSchedules.filter(s => s.id !== id)
  if (wecomPreviewSlotId.value === id) wecomPreviewSlotId.value = w.digestSchedules[0]?.id || ''
}
async function sendWeCom(kind: 'test' | 'digest', slotId?: string) {
  if (wecomBusy.value) return
  const url = (cfg.value.wecom?.webhookUrl || '').trim()
  if (!url) {
    emit('error', '请先填写企业微信机器人 Webhook 地址。')
    return
  }
  const targetSlot = slotId || activeWeComSlot.value?.id
  wecomBusy.value = slotId ? `digest:${slotId}` : kind
  try {
    const r = await api.wecomTest(cfg.value.wecom, kind, targetSlot)
    wecomPreviewText.value = r.markdown
    emit('wecomState', r.state)
    emit('notice', kind === 'digest' ? '已向企业微信发送当前汇总播报。' : '企微测试通知发送成功，请查收群消息。')
  } catch (e) {
    emit('error', (e as Error).message)
  } finally {
    wecomBusy.value = ''
  }
}
async function loadWeComPreset(mode: 'brief' | 'standard') {
  if (!wecomPresets.value) await loadWeComPreview(false)
  if (!wecomPresets.value || !cfg.value.wecom) return
  if (wecomEditMode.value === 'brief') {
    cfg.value.wecom.briefTemplate = ''
  } else if (wecomEditMode.value === 'standard') {
    cfg.value.wecom.standardTemplate = ''
  } else {
    cfg.value.wecom.customTemplate = wecomPresets.value[mode]
  }
}
function resetActiveWeComTemplate() {
  const w = cfg.value.wecom
  if (!w) return
  if (wecomEditMode.value === 'brief') w.briefTemplate = ''
  else if (wecomEditMode.value === 'standard') w.standardTemplate = ''
  else w.customTemplate = wecomPresets.value?.standard || ''
}
function insertWeComVar(key: string) {
  const token = `{{${key}}}`
  const el = wecomTplField.value
  const cur = activeWeComTemplateText.value
  if (el && typeof el.selectionStart === 'number') {
    const start = el.selectionStart
    const end = el.selectionEnd ?? start
    activeWeComTemplateText.value = cur.slice(0, start) + token + cur.slice(end)
    requestAnimationFrame(() => {
      el.focus()
      el.setSelectionRange(start + token.length, start + token.length)
    })
  } else {
    activeWeComTemplateText.value = cur + token
  }
}
async function copyWeComAiPrompt() {
  if (!wecomPresets.value) await loadWeComPreview(false)
  const modeLabel = wecomEditMode.value === 'brief' ? '精简日报' : wecomEditMode.value === 'standard' ? '标准汇总' : '自定义模板'
  const currentTpl = activeWeComTemplateText.value || wecomPresets.value?.brief || ''
  const vars = wecomVars.value || {}
  const varLines = wecomTemplateVars.map(v => {
    const sample = vars[v.key]
    return `- \`{{${v.key}}}\`：${v.label}${sample ? `（当前示例：${sample}）` : ''}`
  }).join('\n')
  const prompt = [
    `请帮我优化下面这份「CPR 哨兵」企业微信机器人 Markdown 日报模板（当前编辑：${modeLabel}）。`,
    '',
    '## 约束说明',
    '- 仅使用企业微信群机器人支持的 Markdown 语法：标题（`###`）、引用（`>`）、加粗（`**文本**`）、行内代码、链接，以及 `<font color="info">绿</font>` / `<font color="warning">橙红</font>` / `<font color="comment">灰</font>`。',
    '- 总长度需控制在 3500 字符以内。',
    '- `{{usage_usd}} / {{usage_requests}} / {{usage_tokens}} / {{usage_cache_rate}}` 默认均为**真实业务用量（已扣除检测计量 Key 测试消耗）**；如需附带测试消耗可使用 `{{usage_test_usd}} / {{usage_test_requests}} / {{usage_test_tokens}}`。',
    '- 请只返回可直接粘贴回插件模板框的最终 Markdown 模板正文（保留 `{{变量名}}` 占位符）。',
    '',
    '## 当前模板',
    '```markdown',
    currentTpl,
    '```',
    '',
    '## 可用变量清单',
    varLines,
  ].join('\n')
  const ok = await copyText(prompt)
  if (ok) {
    wecomCopyNotice.value = '已复制模板与全部变量清单，可直接发给 AI 修改后再粘贴回下方输入框。'
    setTimeout(() => { wecomCopyNotice.value = '' }, 4000)
  } else {
    emit('error', '复制失败，请手动选中下方模板内容复制。')
  }
}

const recoveryNamingError = computed(() => {
  const rec = cfg.value.recovery
  if (rec) {
    if (!Number.isInteger(rec.observeHours) || rec.observeHours < 1 || rec.observeHours > 720) return '复活持续正常时长须为 1–720 小时。'
    if (!Number.isInteger(rec.observeTolerantErrors) || rec.observeTolerantErrors < 0 || rec.observeTolerantErrors > 5) return '观察期偶发容错次数须为 0–5。'
  }
  const n = cfg.value.naming
  if (n) {
    if (n.enabled && !n.format.trim()) return '启用自动改名时，命名模板不能为空。'
    if (!n.normalCode.trim() || !n.recoveringCode.trim() || !n.degradedCode.trim()) return '正常 / 观察 / 降智三个状态码均不能为空。'
  }
  const w = cfg.value.weights
  if (w) {
    if (!Number.isInteger(w.defaultWeight) || w.defaultWeight < 1 || w.defaultWeight > 100) return '默认权重须为 1–100 的整数。'
    for (const [k, v] of Object.entries(w.tiers)) {
      if (!Number.isInteger(v) || v < 1 || v > 100) return `套餐 ${k} 的权重须为 1–100 的整数。`
    }
  }
  return ''
})
const weightTierKeys = ['team5x', 'team', 'pro500', 'pro200', 'pro100', 'plus', 'go', 'free'] as const
const fastModeSelectOptions: { value: FastModeTier; label: string }[] = [
  { value: 'default', label: '跟随客户端' },
  { value: 'fast', label: '强制 Fast (priority)' },
  { value: 'ultrafast', label: '强制 Ultrafast' },
  { value: 'disabled', label: '强制关闭 Fast' },
]
const encryptedReasoningOptions: { value: EncryptedReasoningMode; label: string }[] = [
  { value: 'off', label: '关闭（原样透传）' },
  { value: 'cross_upstream', label: '仅跨上游 / 换号自动剥离（推荐）' },
  { value: 'always', label: '始终剥离 reasoning 加密块' },
]
function applyFastModePreset(kind: 'team_fast' | 'team_ultrafast' | 'all_default') {
  if (!cfg.value.fastMode) return
  const base: Record<string, FastModeTier> = {
    team5x: 'default', team: 'default', pro500: 'default', pro200: 'default', pro100: 'default', pro: 'default', plus: 'default', go: 'default', free: 'default', unknown: 'default',
  }
  if (kind === 'team_fast') {
    cfg.value.fastMode.enabled = true
    base.team5x = 'fast'
    base.team = 'fast'
  } else if (kind === 'team_ultrafast') {
    cfg.value.fastMode.enabled = true
    base.team5x = 'ultrafast'
    base.team = 'ultrafast'
  }
  cfg.value.fastMode.defaultMode = 'default'
  cfg.value.fastMode.tiers = base
}
function clearFastAccountOverrides() {
  if (cfg.value.fastMode) cfg.value.fastMode.accounts = {}
}
const fastAccountOverrideCount = computed(() => Object.keys(cfg.value.fastMode?.accounts ?? {}).length)
const planQuotaKeys = ['plus', 'team', 'team5x', 'pro', 'pro100', 'pro200', 'pro500', 'go'] as const
const planQuotaLabels: Record<(typeof planQuotaKeys)[number], string> = {
  plus: 'plus',
  team: 'team (1x)',
  team5x: 'team5x (5x)',
  pro: 'pro',
  pro100: 'pro100',
  pro200: 'pro200',
  pro500: 'pro500',
  go: 'go',
}
const namingTierKeys = ['team5x', 'team', 'pro500', 'pro200', 'pro100', 'pro', 'plus', 'go', 'free', 'unknown'] as const
const namingTierNames: Record<(typeof namingTierKeys)[number], string> = {
  team5x: 'Team 5x',
  team: 'Team 1x',
  pro500: 'Pro 500',
  pro200: 'Pro 200',
  pro100: 'Pro 100',
  pro: 'Pro',
  plus: 'Plus',
  go: 'Go',
  free: 'Free',
  unknown: '未知',
}
function previewNaming(state: 'normal' | 'recovering' | 'degraded', tierKey: 'team5x' | 'plus' = 'plus'): string {
  const n = cfg.value.naming
  if (!n) return ''
  const code = state === 'normal' ? n.normalCode : state === 'recovering' ? n.recoveringCode : n.degradedCode
  const label = state === 'normal' ? '正常' : state === 'recovering' ? '观察' : '降智'
  const tier = n.tiers[tierKey] ?? (tierKey === 'team5x' ? { code: '0', label: 'team5x' } : { code: '4', label: 'plus' })
  return (n.format || '')
    .replaceAll('{状态码}', code.trim())
    .replaceAll('{通道码}', code.trim())
    .replaceAll('{状态}', label)
    .replaceAll('{档位码}', tier.code)
    .replaceAll('{套餐}', tier.label)
    .replaceAll('{邮箱}', 'alice@example.com')
    .replaceAll('{邮箱前缀}', 'alice')
}
const confirmationMethod = computed({
  get: () => cfg.value.confirmationMethod ?? '',
  set: (value: DetectionMethod | '') => { cfg.value.confirmationMethod = value || undefined },
})
function setMethods(methods: DetectionMethod[]) {
  cfg.value.detectionMethod = methods[0]
  cfg.value.detectionMethods = methods.length > 1 ? methods : undefined
}
function toggleMethod(method: DetectionMethod) {
  const methods = selectedMethods.value
  if (!methods.includes(method)) setMethods([...methods, method])
  else if (methods.length > 1) setMethods(methods.filter(item => item !== method))
}
function moveMethod(index: number, shift: number) {
  const methods = [...selectedMethods.value]
  const target = index + shift
  if (target < 0 || target >= methods.length) return
  const [method] = methods.splice(index, 1)
  methods.splice(target, 0, method)
  setMethods(methods)
}
const aliases = ref(aliasText(cfg.value))
const pendingDelete = ref('')
const confirmDowngrade = ref(false)
function editPlan(p:SchedulePlan) {
  editingId.value=p.id
  pendingDelete.value=''
}
function newPlan(from?:SchedulePlan) {
  const list=cfg.value.schedules ??= []
  const plan:SchedulePlan=from ? clone(from) : {
    id:'',name:`定时计划 ${list.length+1}`,priority:0,
    schedule:emptySchedule()
  }
  plan.id=createRequestId()
  if (from) plan.name=from.name.slice(0,59)+' 副本'
  else {
    plan.schedule.timezone=Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
  }
  plan.schedule.enabled=false
  list.push(plan)
  editPlan(plan)
}
function removePlan(id:string) {
  cfg.value.schedules=cfg.value.schedules?.filter(p=>p.id!==id)
  pendingDelete.value=''
}
const scopeLabel = (p:SchedulePlan) => p.schedule.scope==='ids' ? '固定账户' :
  p.schedule.filter.groups.map(id=>groupOptions.value.find(g=>g.value===id)?.label ?? id).join('、') || '全部分组'
const preview = computed(() => props.accounts.filter(a=>editing.value && matchesSchedule(a,editing.value.schedule)))
const storage = (bank:Bank) => {
  if (!bank.storedBytes) return bank.chunks ? '旧版存储' : '内置库 · 不占用在线存储'
  const capacity=props.banks.capacityBytes || 16777216
  return `${(bank.storedBytes/1048576).toFixed(2)} / ${capacity/1048576} MiB · ${(bank.storedBytes*100/capacity).toFixed(1)}%`
}
const codesText = ref(cfg.value.triggerErrorCodes.join(', '))
const models = ref<string[]>([])
const loadingModels = ref(false)
watch(() => cfg.value.keyId, () => { models.value = [] })
const configFile = ref<HTMLInputElement>()
const importing = ref(false)
const fileNotice = ref('')
const rulesNotice = ref('')
const exportedJson = ref('')
const exportedField = ref<HTMLTextAreaElement>()
const showModels = ref(false)
watch(codesText, text => { cfg.value.triggerErrorCodes = parseCodes(text) }, { flush: 'sync' })

// Dirty tracking: compare what save() would send with the saved config,
// using sorted keys so key order from imports does not matter.
const stable = (value: unknown) => JSON.stringify(value, (_key, v) => v && typeof v === 'object' && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)) : v)
function snapshot(config: Config, aliasMap: Record<string, string>) {
  const c = clone(config)
  normalizeFilters(c)
  c.aliases = aliasMap
  c.triggerErrorCodes = uniqueCodes(c.triggerErrorCodes)
  // Order of these lists carries no meaning; ignore it for change detection.
  for (const list of [c.degradedModels, c.triggerPlans, c.triggerGroups, c.passive!.plans, c.passive!.groups, c.schedule.filter.plans, c.schedule.filter.groups]) list.sort()
  c.normalGroupIds!.sort()
  return stable(c)
}
const savedSnapshot = computed(() => snapshot(props.config, props.config.aliases))
const dirty = computed(() => {
  const mapping = parseAliases(aliases.value)
  return !mapping || snapshot(cfg.value, mapping) !== savedSnapshot.value
})

type NumberKey = 'challengesPerRound' | 'maxOutputTokens' | 'timeoutSeconds' | 'maxConcurrency' | 'probeJitterMaxMs' | 'lowConfidencePercent' | 'degradedPercent' | 'confirmationRounds' | 'lowConfidenceRetries' | 'failureRetries' | 'retryDelaySeconds' | 'retentionPerAccount' | 'triggerCooldownMinutes' | 'updateIntervalHours'
interface NumberField { key: NumberKey; label: string; min: number; max?: number; step?: number; help: string; detail?: string }
function number(event:Event,key:NumberKey) {
  cfg.value[key]=Number((event.target as HTMLInputElement).value)
}
const fingerprintNumbers: NumberField[] = [
  { key: 'challengesPerRound', label: '每轮挑战数', min: 1, max: 3, step: 1, help: '默认 1。设为 3 时每轮 3 个回答，才有 lm-detector 校准置信度；1–2 只给排名。',
    detail: 'lm-detector 只为每轮 3 个有效回答校准置信度。挑战数小于 3 时，只按最高候选是否在降级名单内并连续确认轮数判定，概率阈值与低置信度复测不生效。挑战数为 3 时每轮请求量与 Key 用量约为 3 倍；失败重试按单个挑战计。' },
  { key: 'maxOutputTokens', label: '输出 token 上限', min: 512, max: 16384, help: '范围 512–16384。' },
  { key: 'lowConfidencePercent', label: '低置信度复测阈值（%）', min: 0, max: 100, step: 0.1, help: '最高候选概率低于此值时自动复测。' },
  { key: 'degradedPercent', label: '降智判定阈值（%）', min: 0, max: 100, step: 0.1, help: '符合判定规则且概率达到此值时计为命中。' },
  { key: 'lowConfidenceRetries', label: '低置信度额外复测次数', min: 0, max: 5, help: '低置信度时最多追加的复测次数（0–5）。' },
]
const requestNumbers: NumberField[] = [
  { key: 'timeoutSeconds', label: '单次请求超时（秒）', min: 0, step: 1, help: '默认 120 秒，0 表示仅受宿主调用预算限制。',
    detail: '执行时会提前预留校验和保存时间；页面即时执行预算为 170 秒，后台维护预算为 180 秒，默认 120 秒请求可完整等待，更长请求仍受本次剩余预算约束。预算内收到的部分正文通过样本校验后可接纳；仅推理内容不能作为样本。' },
  { key: 'triggerCooldownMinutes', label: '检测冷却时间（分钟）', min: 0, max: 1440, step: 1, help: '被动检测与日志触发按账户共用，手动和定时不受限制。默认 30，设为 0 关闭冷却。' },
  { key: 'maxConcurrency', label: '并行检测数（0 = 不限排队）', min: 0, max: 100, step: 1, help: '0 表示不限排队（最多 100 路全并发，同 sub2），也可自定义 1–100；推荐设为 0 或 50–100。',
    detail: '智能自适应：本波同时探测 ≤ 16 个账号时保持流式执行（保留实时字节进度与超时抢救）；> 16 个账号并发时自动切换 CPR 缓冲执行接口（host.model.execute），突破 16 路流句柄限制，最高 100 路一次性并发发出，彻底告别分批排队。' },
  { key: 'probeJitterMaxMs', label: '随机错峰延迟（毫秒）', min: 0, max: 30000, step: 100, help: '默认 1500ms（0–30000）；设为 0 关闭错峰延迟立刻全发，高并发时可留 300–1500ms 防同毫秒扎堆。' },
]
const ruleNumbers: NumberField[] = [
  { key: 'confirmationRounds', label: '连续确认轮数', min: 1, max: 5, help: '每种方法独立计算连续命中轮数（1–5）。' },
  { key: 'failureRetries', label: '失败后重试（次）', min: 0, max: 99, step: 1, help: '每轮采样失败后额外重试 0–99 次，默认 4；0 表示只请求一次。认证、权限、参数拒绝也计入。' },
  { key: 'retentionPerAccount', label: '每账号保留检测记录数', min: 1, max: 100, help: '每个账户保留最近 1–100 条。检测期间调低上限后，下次提交或后台维护时清理旧记录。' },
  { key: 'retryDelaySeconds', label: '复测与失败重试间隔（秒）', min: 0, max: 3600, help: '最短间隔为 0–3600 秒。设为 0 时，时间预算充足即可连续执行。' },
]

const keyOptions = computed(() => props.keys.map(k => ({ value: k.id, label: k.name })))
const modelOptions = computed(() => models.value.map(m => ({ value: m, label: m })))
const effortOptions = ['', 'none', 'minimal', 'low', 'medium', 'high', 'xhigh'].map(s => ({ value: s, label: s || '不传递' }))
const groupChoices = computed(() => props.groups.map(g => ({ value: g.id, label: g.name })))
const pendingOptions = computed(() => [{ value: '', label: '未选择' }, ...groupChoices.value])
const targetOptions = computed(() => [{ value: '', label: '未选择（选择后即可一键移入隔离）' }, ...groupChoices.value])
const quotaCountByOptions = [{ value: 'verdict', label: '按检测状态 / 时间线' }, { value: 'group', label: '按分组（正常组 / 隔离组）' }]
const todayUsageModeOptions = [
  { value: 'real', label: '真实用量（排除检测计量 Key）' },
  { value: 'all', label: '全部用量（含测试）' },
  { value: 'test', label: '仅测试用量（检测计量 Key）' },
]
const normalSelection = computed({
  get: () => cfg.value.normalGroupIds ?? [],
  set: (ids: string[]) => { cfg.value.normalGroupIds = ids },
})
// A selected group that was deleted in the host still needs a tag so it can be removed.
const normalOptions = computed(() => [...groupChoices.value, ...normalSelection.value
  .filter(id => !props.groups.some(g => g.id === id))
  .map(id => ({ value: id, label: `已删除的分组 ${id}` }))])
const ruleOptions = [{ value: 'degraded_model', label: '出现降级模型' }, { value: 'target_mismatch', label: '与目标模型不匹配' }]
const targetModel = computed(() => {
  const model = cfg.value.requestModel.trim()
  return parseAliases(aliases.value)?.[model] || model
})
const targetInBank = computed(() => props.banks.active.models.some(m => m.id === targetModel.value))
const groupOptions = computed(() => [{ value: '__ungrouped__', label: '未分组' }, ...groupChoices.value])
const planOptions = computed(() => Array.from(new Set(props.accounts.map(a => a.planType || 'unknown'))).sort().map(p => ({ value: p, label: p })))
const statusOptions = [{ value: '', label: '全部已启用状态' }, ...Object.entries(statusLabels).map(([value, label]) => ({ value, label }))]
const kindOptions = [{ value: 'interval', label: '固定间隔' }, { value: 'daily', label: '每日时刻' }]
const scopeOptions = [{ value: 'filter', label: '动态匹配筛选条件' }, { value: 'ids', label: '固定账户列表' }]
const rejectedOptions = [{ value: 'continue', label: '保留账户调度，下次继续自动检测' }, { value: 'disable', label: '停止该账户调度' }]

// Degraded-model chips grouped by family; selections missing from the
// active bank stay visible so they can be removed before saving.
const familyNames: Record<string, string> = { gpt: 'GPT', claude: 'Claude', gemini: 'Gemini', grok: 'Grok', deepseek: 'DeepSeek', qwen: 'Qwen' }
const modelFamilies = computed(() => {
  const families = new Map<string, { value: string; label: string }[]>()
  for (const m of props.banks.active.models) {
    const family = m.family || 'other'
    if (!families.has(family)) families.set(family, [])
    families.get(family)!.push({ value: m.id, label: m.label })
  }
  const known = new Set(props.banks.active.models.map(m => m.id))
  const missing = cfg.value.degradedModels.filter(m => !known.has(m))
  return [
    ...[...families].map(([family, list]) => ({ family, name: familyNames[family] || family, models: list, missing: false })),
    ...(missing.length ? [{ family: '__missing__', name: '不在当前库', models: missing.map(m => ({ value: m, label: m })), missing: true }] : []),
  ]
})
const toggleModel = (model: string, checked: boolean) => {
  cfg.value.degradedModels = checked ? [...cfg.value.degradedModels, model] : cfg.value.degradedModels.filter(x => x !== model)
}

watch(() => cfg.value.moveBeforeDetection, enabled => {
  if (!enabled) cfg.value.autoRestore = false
})
const restoreOptions = [{ value: 'normal', label: '移回正常分组' }, { value: 'original', label: '移回原分组' }]
function restoreTarget(field: 'restoreOriginal' | 'manualRestoreOriginal') {
  return computed({
    get: () => cfg.value[field] ? 'original' : 'normal',
    set: (value: string) => { cfg.value[field] = value === 'original' },
  })
}
const autoTarget = restoreTarget('restoreOriginal')
const manualTarget = restoreTarget('manualRestoreOriginal')
const restoreError = computed(() => {
  const c = cfg.value
  const normal = c.normalGroupIds ?? []
  if (c.autoMoveGroup && c.onlyMoveFromNormalGroups) {
    if (!normal.length) return '开启「仅自动迁移正常分组内的账号」前请先选择正常分组'
    if (c.targetGroupId && normal.includes(c.targetGroupId)) return '正常分组须与降智隔离分组不同'
  }
  if (!c.moveBeforeDetection) return ''
  if (!c.pendingGroupId) return '请选择待测试分组'
  if (!c.autoRestore || c.restoreOriginal) return ''
  if (!normal.length) return '请选择未降智后移回的正常分组'
  if (normal.some(g => [c.pendingGroupId, c.targetGroupId].includes(g))) return '正常分组须与待测试、降智目标分组不同'
  return ''
})
const invalidCodes = computed(() => splitCodes(codesText.value).filter(code => /^\d+$/.test(code)
  ? Number(code) < 100 || Number(code) > 599
  : !/^[a-zA-Z][a-zA-Z0-9_.-]{0,95}$/.test(code)))
const triggerState = computed(() => {
  const t = props.errorTrigger
  if (!t) return null
  const labels = t.codes
  return t.enabled && labels.length ? { tone: 'tone-success', text: `监听中 · ${labels.join(', ')}` } : { tone: 'tone-neutral', text: '未开启' }
})

const bankMeta = computed(() => [
  { label: '检测器 SHA-256', value: props.banks.active.commit, mono: true },
  { label: 'SHA-256', value: props.banks.active.hash, mono: true },
  { label: '建库时间', value: date(props.banks.active.builtAt), mono: false },
  { label: '候选模型', value: `${props.banks.active.models.length} 个`, mono: false },
  { label: '最近检查', value: date(props.banks.update.checkedAt), mono: false },
  { label: 'lm-detector 提交', value: props.banks.engineCommit, mono: true },
])

function useDefaults() {
  Object.assign(cfg.value, { lowConfidencePercent: 20, degradedPercent: 90, confirmationRounds: 1, lowConfidenceRetries: 1, failureRetries: 4, requestRejectedAction: 'continue', retryDelaySeconds: 10, retentionDays: 3, retentionPerAccount: 10 })
  codesText.value = 'server_is_overloaded'
  rulesNotice.value = '已填入默认规则，失败重试 4 次、请求拒绝后保留调度、监听过载错误码。保存后生效。'
}
function exportConfig() {
  const data = { format: 'cpr-sentinel-config', version: 1, pluginId: 'personal.cpr-sentinel', config: props.config }
  const pretty = JSON.stringify(data, null, 2) + '\n'
  exportedJson.value = new Blob([pretty]).size > 250000 ? JSON.stringify(data) : pretty
  // RS embeds this page with sandbox="allow-scripts", which blocks downloads.
  // Always expose the JSON so backup also works inside that isolated frame.
  if (window.top === window) {
    const url = URL.createObjectURL(new Blob([exportedJson.value], { type: 'application/json' }))
    const link = document.createElement('a'); link.href = url; link.download = 'cpr-sentinel-config.json'; link.click()
    setTimeout(() => URL.revokeObjectURL(url), 1000)
  }
  fileNotice.value = '已导出当前已保存的参数；可复制下方 JSON 并保存为 cpr-sentinel-config.json。'
}
async function copyConfig() {
  const ok = await copyText(exportedJson.value)
  if (ok) {
    fileNotice.value = '配置已复制，请保存为 cpr-sentinel-config.json。'
  } else {
    exportedField.value?.select()
    fileNotice.value = '请复制已选中的 JSON，并保存为 cpr-sentinel-config.json。'
  }
}
async function importConfig(event: Event) {
  const input = event.target as HTMLInputElement, file = input.files?.[0]
  if (!file) return
  importing.value = true; fileNotice.value = ''
  try {
    if (file.size > 250000) throw new Error('配置文件不能超过250KB')
    const data = JSON.parse(await file.text())
    if (!data || typeof data !== 'object' || Array.isArray(data)) throw new Error('配置文件须为JSON对象')
    const wrapped = Object.hasOwn(data, 'format')
    const validWrapped =
      data.version === 1 &&
      ((data.format === 'cpr-sentinel-config' && data.pluginId === 'personal.cpr-sentinel') ||
        (data.format === 'modeltrace-health-config' && data.pluginId === 'personal.modeltrace-health'))
    if (wrapped && !validWrapped) throw new Error('配置文件类型或版本不受支持')
    const result = await api.previewConfig(wrapped ? data.config : data)
    cfg.value = result.config
    normalizeFilters(cfg.value)
    aliases.value = aliasText(cfg.value)
    codesText.value = cfg.value.triggerErrorCodes.join(', ')
    fileNotice.value = '配置已载入表单，请核对计量 Key、目标分组和定时范围，再保存。'
  } catch (e) { emit('error', (e as Error).message) }
  finally { importing.value = false; input.value = '' }
}
async function fetchModels() {
  loadingModels.value = true
  const key = cfg.value.keyId
  try {
    const result = await api.models(key)
    if (key === cfg.value.keyId) models.value = result.models
  } catch (e) {
    if (key === cfg.value.keyId) emit('error', (e as Error).message)
  } finally { loadingModels.value = false }
}
function save() {
  if (passiveError.value) {
    showSection('passive')
    emit('error',passiveError.value)
    return
  }
  if (restoreError.value) { showSection('actions'); emit('error', restoreError.value); return }
  if (recoveryNamingError.value) { showSection('actions'); emit('error', recoveryNamingError.value); return }
  if (wecomError.value) { showSection('wecom'); emit('error', wecomError.value); return }
  if (probeCasesError.value) { showSection('probes'); emit('error', probeCasesError.value); return }
  if (invalidCodes.value.length) { showSection('trigger'); emit('error', `无效触发错误码 · ${invalidCodes.value.join('、')}`); return }
  cfg.value.requestModel = cfg.value.requestModel.trim()
  cfg.value.probeModel = (cfg.value.probeModel ?? '').trim()
  if (!cfg.value.probeModel || /\s/.test(cfg.value.probeModel) || new TextEncoder().encode(cfg.value.probeModel).length > 128) {
    showSection('request')
    emit('error', '请填写有效的探针默认模型（不含空格，最长 128 字节）。')
    return
  }
  if (!cfg.value.requestModel || new TextEncoder().encode(cfg.value.requestModel).length > 128) {
    showFingerprintModel()
    emit('error', '请填写指纹检测模型，最长 128 字节。')
    return
  }
  const mapping = parseAliases(aliases.value)
  if (!mapping) { showFingerprintModel('aliases'); emit('error', '模型别名每行须为 请求名称=指纹库模型ID'); return }
  cfg.value.aliases = mapping
  cfg.value.triggerErrorCodes = uniqueCodes(cfg.value.triggerErrorCodes)
  const next = clone(cfg.value)
  if (next.moveBeforeDetection) next.reviewTestGroup = false
  emit('save', next)
}
</script>

<template>
  <form class="settings" @submit.prevent="save">
    <header ref="savebar" class="savebar" :class="{ floating: dirty }">
      <div class="savebar-text">
        <h2>检测参数</h2>
        <p>保存后对新任务生效。</p>
      </div>
      <div class="savebar-actions">
        <span class="save-state" aria-live="polite"><Transition name="ui-fade" mode="out-in"><span v-if="dirty" key="dirty" class="pill dot tone-warning">有未保存的修改</span><span v-else key="saved" class="saved"><Check :size="14" aria-hidden="true" />已保存</span></Transition></span>
        <ZButton type="primary" :loading="pending==='save'" :disabled="busy || importing" @click="save"><template #icon><Save :size="15" /></template>保存全部参数</ZButton>
      </div>
    </header>

    <nav class="section-nav" aria-label="参数分区">
      <div v-for="group in sectionGroups" :key="group.label" class="nav-group" role="group" :aria-label="group.label">
        <h3>{{ group.label }}</h3>
        <button v-for="item in group.items" :key="item.key" type="button" :class="item.key"
          :aria-controls="id('panel')"
          :aria-current="currentSection === item.key ? 'location' : undefined"
          @click="showSection(item.key)">
          <span class="panel-icon"><component :is="item.icon" :size="15" aria-hidden="true" /></span>{{ item.label }}
        </button>
      </div>
    </nav>
    <div :id="id('panel')" class="section-list">
    <div v-if="cfg.reviewTestGroup" class="notice review-actions tone-warning block" role="status">
      <TriangleAlert :size="15" />
      <span>待测试分组和未降智自动移回已改为四种触发方式共用。升级时已关闭这两项。请核对保留的分组，按需开启并保存。</span>
      <ZButton v-if="currentSection !== 'actions'" size="small" @click="showSection('actions')">核对待测试分组</ZButton>
      <ZButton v-else size="small" @click="cfg.reviewTestGroup=false">已核对分组</ZButton>
    </div>
    <div v-if="cfg.reviewScheduleActions" class="notice review-actions tone-warning block" role="status">
      <TriangleAlert :size="15" />
      <span>旧计划已改用全局检测参数。确认降智后自动移组当前{{ cfg.autoMoveGroup ? '开启' : '关闭' }}。请核对降智目标和正常分组。</span>
      <ZButton v-if="currentSection !== 'actions'" size="small" @click="showSection('actions')">核对降智处理</ZButton>
      <ZButton v-else size="small" @click="cfg.reviewScheduleActions=false">已核对，保存后不再提示</ZButton>
    </div>
    <div v-if="cfg.triggerPaused" class="notice tone-warning block">
      <TriangleAlert :size="15" /><span>旧版配置迁移后，日志触发和被动复测已暂停，规则仍保留。请核对主动检测方法、账户处理与计划。</span>
      <ZButton size="small" @click="cfg.triggerPaused=false">保存后恢复触发</ZButton>
    </div>
    <section v-if="currentSection==='schedule' && !editing" ref="panel" class="panel schedule" tabindex="-1" :aria-labelledby="id('schedule')">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><CalendarClock :size="17" /></span><div><h3 :id="id('schedule')">定时检测</h3>
          <p>已启用 {{ cfg.schedules?.filter(p=>p.schedule.enabled).length }} 个计划 · 下次执行 {{ date(nextDue) }}</p>
        </div></div>
        <ZButton type="primary" @click="newPlan()">新建计划</ZButton>
      </div>
      <p class="help">同一账户已有排队、检测或处理中的任务时跳过本次计划。多个计划同时命中时，优先级数字大的先执行，同级按列表顺序执行。定时检测不受被动和日志冷却限制。</p>
      <div v-if="!cfg.schedules?.length" class="plan-empty">
        <CalendarClock :size="28" /><strong>还没有定时计划</strong>
        <p>可为正常组设置每小时巡检，为降智组设置每日复测。</p>
      </div>
      <article v-for="p in cfg.schedules" :key="p.id" class="plan-card" :aria-label="p.name">
        <div class="plan-line">
          <strong>{{ p.name }}</strong>
          <span class="pill tone-neutral">优先级 {{ p.priority }}</span>
          <ZSwitch v-model="p.schedule.enabled" :label="p.schedule.enabled?'已启用':'已停用'" />
        </div>
        <div class="plan-line">
          <span>{{ scopeLabel(p) }}</span><span>{{ period(p) }}</span>
          <span class="pill tone-primary">{{ selectedMethods.map(m => detectionMethodLabels[m]).join(' → ') }}</span>
        </div>
        <div class="plan-line help">
          <span v-if="accountsReady">当前匹配 {{ accounts.filter(a=>matchesSchedule(a,p.schedule)).length }} 个账户</span>
          <span v-else>待获取账户列表后显示匹配数</span>
          <span>上次执行 {{ date(scheduleStates[p.id]?.lastRunAt) }}</span>
          <span>下次执行 {{ date(scheduleStates[p.id]?.nextDue) }}</span>
        </div>
        <div v-if="scheduleStates[p.id]?.lastRunAt" class="help">
          上次匹配 {{ scheduleStates[p.id].matched }} · 提交 {{ scheduleStates[p.id].submitted }} · 已有任务 {{ scheduleStates[p.id].busy }} · 重叠跳过 {{ scheduleStates[p.id].overlap }}
        </div>
        <div v-if="scheduleStates[p.id]?.error" class="notice tone-danger block">{{ scheduleStates[p.id].error }}</div>
        <div class="plan-line">
          <ZButton size="small" :disabled="!accountsReady || dirty || busy || !cfg.keyId" :loading="pending===`run:${p.id}`" @click="emit('run',p.id)">立即执行</ZButton>
          <ZButton size="small" @click="editPlan(p)">编辑</ZButton>
          <ZButton size="small" @click="newPlan(p)">复制</ZButton>
          <ZButton v-if="pendingDelete!==p.id" size="small" @click="pendingDelete=p.id">删除</ZButton>
          <template v-else>
            <span class="text-danger" role="status">已提交的任务会继续执行。</span>
            <ZButton size="small" type="danger" variant="plain" @click="removePlan(p.id)">确认删除</ZButton>
            <ZButton size="small" @click="pendingDelete=''">取消</ZButton>
          </template>
        </div>
      </article>
      <p v-if="dirty" class="help">保存全部参数后可立即执行。立即执行不会改变下次定时时间。</p>
    </section>

    <div v-if="editing" class="panel schedule plan-toolbar">
      <div class="plan-line">
        <ZButton size="small" variant="text" @click="editingId=null"><template #icon><ChevronLeft :size="15" /></template>返回计划列表</ZButton>
        <strong>{{ editing.name || '未命名计划' }}</strong>
      </div>
    </div>
    <section v-if="editing" class="panel schedule">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><Clock :size="17" /></span><h3>时间与范围</h3></div>
        <ZSwitch v-model="editing.schedule.enabled" label="开启定时检测" />
      </div>
      <div class="grid">
        <div class="field"><span class="field-label">计划名称</span><ZInput v-model="editing.name" aria-label="计划名称" /></div>
        <div class="field"><label class="field-label" :for="id('priority')">优先级</label><input :id="id('priority')" v-model.number="editing.priority" type="number" min="0" max="4294967295" class="control" /></div>
      </div>
      <div class="subhead">执行周期</div>
      <div class="grid">
        <div class="field"><span class="field-label">定时方式</span><ZSelect v-model="editing.schedule.kind" :options="kindOptions" aria-label="定时方式" /></div>
        <div v-if="editing.schedule.kind === 'interval'" class="field"><label class="field-label" :for="id('interval')">间隔（分钟）</label><input :id="id('interval')" v-model.number="editing.schedule.intervalMinutes" class="control" type="number" min="1" max="43200"></div>
        <div v-else class="field"><label class="field-label" :for="id('time')">每日时间</label><input :id="id('time')" v-model="editing.schedule.time" class="control" type="time" required></div>
        <div class="field"><span class="field-label">时区（IANA）</span><ZInput v-model="editing.schedule.timezone" placeholder="Asia/Shanghai" aria-label="时区" /></div>
      </div>
      <div class="subhead">检测范围</div>
      <div class="grid">
        <div class="field"><span class="field-label">账户范围</span><ZSelect v-model="editing.schedule.scope" :options="scopeOptions" aria-label="定时账户范围" /></div>
        <template v-if="editing.schedule.scope === 'filter'">
          <div class="field"><span class="field-label">订阅类型</span><ZSelect v-model="editing.schedule.filter.plans" multiple clearable collapse-tags :disabled="!accountsReady" :options="planOptions" placeholder="全部订阅" aria-label="定时订阅筛选" /></div>
          <div class="field"><span class="field-label">账户状态</span><ZSelect v-model="editing.schedule.filter.status" :options="statusOptions" aria-label="定时状态筛选" /></div>
          <div class="field"><span class="field-label">分组</span><ZSelect v-model="editing.schedule.filter.groups" multiple clearable collapse-tags :options="groupOptions" placeholder="全部分组" aria-label="定时分组筛选" /></div>
          <div class="field"><span class="field-label">账户关键词</span><ZInput v-model="editing.schedule.filter.keyword" placeholder="名称、邮箱或ID" aria-label="定时关键词" /></div>
        </template>
        <div v-else class="field span-all">
          <div class="field-row">
            <label class="field-label" :for="id('ids')">固定账户列表</label>
            <span class="pill tone-neutral">已保存 {{ editing.schedule.accountIds.length }} 个账户</span>
            <ZButton size="small" :disabled="!accountsReady || !selected.length" @click="editing.schedule.accountIds = [...selected]">使用账户页所选（{{ selected.length }}）</ZButton>
          </div>
          <textarea :id="id('ids')" class="control mono" :value="editing.schedule.accountIds.join('\n')" rows="3" placeholder="每行一个账户ID" spellcheck="false" @input="editing.schedule.accountIds = ($event.target as HTMLTextAreaElement).value.split(/\s+/).filter(Boolean)" />
        </div>
      </div>
      <details v-if="accountsReady" class="plan-preview disclosure">
        <summary>预览匹配账户（{{ preview.length }}）</summary>
        <div v-for="a in preview" :key="a.id">{{ a.email || a.name }} · {{ a.id }}</div>
      </details>
      <span class="help">动态范围在每次执行时重新匹配，每次最多提交 500 个已启用的 OpenAI 账户。</span>
      <span v-if="accountsReady && preview.length>500" class="notice tone-warning block">匹配超过 500 个账户，请缩小范围。</span>
    </section>

    <section v-if="currentSection === 'manual'" ref="panel" class="panel manual" tabindex="-1" :aria-labelledby="id('manual')">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><MousePointerClick :size="17" /></span><div><h3 :id="id('manual')">手动触发</h3><p>在账户页点击「检测」或「检测所选」时生效。</p></div></div>
      </div>
      <div class="field">
        <ZSwitch v-model="confirmBeforeDetect" label="手动检测前弹出确认窗口" />
        <span class="help">关闭后直接加入检测队列。计量 Key、检测方法和移组设置均沿用「检测进程」。</span>
      </div>
    </section>

    <!-- 1. Request -->
    <section v-if="currentSection === 'request'" ref="panel" class="panel request" tabindex="-1" :aria-labelledby="id('request')">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><SlidersHorizontal :size="17" /></span><div><h3 :id="id('request')">检测请求</h3><p>四种方法共用以下设置。指纹模型和采样参数可在「降智检测」中单独设置。</p></div></div>
        <ZButton size="small" @click="showFingerprintModel()">设置指纹模型</ZButton>
      </div>
      <div class="grid">
        <div class="field"><span class="field-label">计量 Key</span><ZSelect v-model="cfg.keyId" :options="keyOptions" placeholder="选择已有 Key" aria-label="计量Key" /></div>
        <div class="field">
          <label class="field-label" :for="id('probe-model')">探针默认模型</label>
          <ZInput :id="id('probe-model')" v-model="cfg.probeModel" placeholder="gpt-6.3-astra" aria-label="探针默认模型" />
          <span class="help">音频、主动 top_p 与未单独指定模型的题库题目默认使用此模型。</span>
        </div>
        <div v-for="f in requestNumbers" :key="f.key" class="field">
          <label class="field-label" :for="id(f.key)">{{ f.label }}</label>
          <input :id="id(f.key)" class="control" type="number" :min="f.min" :max="f.max" :step="f.step" :value="cfg[f.key]" :aria-describedby="id(`${f.key}-help`)" @input="number($event, f.key)">
          <span :id="id(`${f.key}-help`)" class="help" :class="{ detail: f.detail }" :title="f.detail">{{ f.help }}<Info v-if="f.detail" :size="12" class="help-icon" /></span>
        </div>
      </div>
    </section>

    <!-- 2. Verdict rules -->
    <section v-if="currentSection === 'rules'" ref="panel" class="panel rules" tabindex="-1" :aria-labelledby="id('rules')">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><ShieldAlert :size="17" /></span><div><h3 :id="id('rules')">降智检测</h3><p>勾选至少一种初检方法。修改参数不会改变勾选状态。</p></div></div>
        <div class="panel-actions"><ZButton :disabled="busy" title="阈值 20% / 90%，确认 1 轮，复测 1 次，失败重试 4 次，保留账户调度，间隔 10 秒，监听过载错误码" @click="useDefaults"><template #icon><RotateCcw :size="14" /></template>使用默认规则</ZButton></div>
      </div>
      <div v-if="rulesNotice" class="notice tone-info block" role="status"><Info :size="15" /><span>{{ rulesNotice }}</span></div>

      <div class="field rule-field detection-method-field">
        <span :id="id('method')" class="field-label">检测方法</span>
        <div class="method-options" role="group" :aria-labelledby="id('method')">
          <label v-for="option in methodOptions" :key="option.value" class="method-option" :class="{ selected: selectedMethods.includes(option.value) }">
            <span class="field-row">
              <input type="checkbox" :aria-label="option.label" :aria-describedby="id(option.value + '-help')"
                :checked="selectedMethods.includes(option.value)" :disabled="selectedMethods.length === 1 && selectedMethods[0] === option.value"
                @change="toggleMethod(option.value)">
              {{ option.label }}
              <span v-if="cfg.confirmationMethod === option.value" class="pill sm tone-primary">复检</span>
            </span>
            <span class="method-model">{{ option.value === 'fingerprint' ? '指纹模型' : '默认模型' }} <b class="mono">{{ detectionModel(cfg, option.value) || '待填写' }}</b></span>
            <span :id="id(option.value + '-help')" class="help">{{ methodHelp[option.value] }}</span>
          </label>
        </div>
      </div>

      <div class="grid method-flow">
        <div class="field">
          <span :id="id('method-order')" class="field-label">检测顺序</span>
          <ol class="method-order" :aria-labelledby="id('method-order')">
            <li v-for="(method, index) in selectedMethods" :key="method">
              <span>{{ index + 1 }}. {{ detectionMethodLabels[method] }}</span>
              <template v-if="selectedMethods.length > 1">
                <ZButton size="small" :disabled="index === 0" :aria-label="'上移' + detectionMethodLabels[method]" @click="moveMethod(index, -1)"><ArrowUp :size="14" /></ZButton>
                <ZButton size="small" :disabled="index === selectedMethods.length - 1" :aria-label="'下移' + detectionMethodLabels[method]" @click="moveMethod(index, 1)"><ArrowDown :size="14" /></ZButton>
              </template>
            </li>
          </ol>
        </div>
        <div class="field">
          <span class="field-label">确认降智前的复检方法</span>
          <ZSelect v-model="confirmationMethod" :options="confirmationOptions" aria-label="确认降智前的复检方法" />
          <span class="help">任一初检方法达到连续确认轮数后，如指定了复检，复检也命中才确认降智。复检方法无需勾选为初检。</span>
        </div>
      </div>

      <details class="disclosure rule-fold" :open="fingerprintOpen" @toggle="fingerprintOpen = ($event.target as HTMLDetailsElement).open">
        <summary><strong>指纹检测参数</strong><span class="help">{{ cfg.requestModel.trim() || '待填写模型' }} · 每轮 {{ cfg.challengesPerRound }} 个挑战</span></summary>
        <div class="grid fingerprint-fields">
          <div class="field">
            <label class="field-label" :for="id('model')">指纹检测模型</label>
            <ZInput :id="id('model')" v-model="cfg.requestModel" placeholder="gpt-6.1-sol" aria-label="指纹检测模型" />
            <span class="help">手动输入模型名或从目录选择。指纹初检和复检均使用此模型。</span>
          </div>
          <div class="field">
            <span class="field-label">从模型目录选择</span>
            <div class="inline-control">
              <ZSelect :model-value="models.includes(cfg.requestModel) ? cfg.requestModel : undefined"
                :options="modelOptions" :disabled="!models.length" @update:model-value="value => { if (value) cfg.requestModel = value }"
                placeholder="读取后选择模型" aria-label="模型目录" />
              <ZButton :disabled="!cfg.keyId" :loading="loadingModels" @click="fetchModels"><template #icon><RefreshCw :size="14" /></template>读取目录</ZButton>
            </div>
            <span v-if="!cfg.keyId" class="help">请先在「检测请求」选择计量 Key。</span>
          </div>
          <div class="field">
            <label class="field-label" :for="id('temperature')">temperature</label>
            <input :id="id('temperature')" class="control" :value="cfg.temperature ?? ''" type="number" min="0" max="2" step="0.1" placeholder="模型默认" :aria-describedby="id('temperature-help')" @input="cfg.temperature = ($event.target as HTMLInputElement).value === '' ? null : Number(($event.target as HTMLInputElement).value)">
            <span :id="id('temperature-help')" class="help">0–2，留空使用模型默认值。</span>
          </div>
          <div class="field"><span class="field-label">推理强度</span><ZSelect v-model="cfg.reasoningEffort" :options="effortOptions" aria-label="推理强度" /></div>
          <div v-for="f in fingerprintNumbers" :key="f.key" class="field">
            <label class="field-label" :for="id(f.key)">{{ f.label }}</label>
            <input :id="id(f.key)" class="control" type="number" :min="f.min" :max="f.max" :step="f.step" :value="cfg[f.key]" :aria-describedby="id(`${f.key}-help`)" @input="number($event, f.key)">
            <span :id="id(`${f.key}-help`)" class="help" :class="{ detail: f.detail }" :title="f.detail">{{ f.help }}<Info v-if="f.detail" :size="12" class="help-icon" /></span>
          </div>
          <div class="field span-all">
            <label class="field-label" :for="id('aliases')">模型别名</label>
            <textarea :id="id('aliases')" v-model="aliases" class="control mono" rows="2" placeholder="my-luna=gpt-5.6-luna" spellcheck="false" :aria-describedby="id('aliases-help')" />
            <span :id="id('aliases-help')" class="help">每行填写一条 <code>请求名称=指纹库模型ID</code>。别名仅用于判定，不会修改发给上游的模型名。</span>
          </div>
        </div>
        <div class="field rule-field">
          <span :id="id('rule')" class="field-label">降智判定规则</span>
          <ZSegmented v-model="cfg.degradeRule" :options="ruleOptions" :aria-labelledby="id('rule')" aria-label="降智判定规则" />
          <span v-if="cfg.degradeRule === 'degraded_model'" class="help">最高候选在下方名单内时计为命中。指纹检测模型本身在名单内时不判定。</span>
          <span v-else class="help">最高候选与目标模型 <b class="mono">{{ targetModel }}</b> 不一致即视为降智（目标模型为请求模型经别名映射后的结果，需在当前指纹库内）。
            <b v-if="!targetInBank" class="text-danger">当前目标模型不在指纹库中，请在别名中映射到库内模型。</b></span>
        </div>

        <div v-if="cfg.degradeRule === 'degraded_model'" class="models" role="group" :aria-labelledby="id('models')">
          <div class="models-head">
            <span :id="id('models')" class="field-label">降级模型名单</span>
            <span class="pill" :class="cfg.degradedModels.length ? 'tone-primary' : 'tone-danger'">已选 {{ cfg.degradedModels.length }} / {{ banks.active.models.length }}</span>
            <span class="help">点选即可加入或移出名单，至少选择 1 个。</span>
          </div>
          <div v-for="fam in modelFamilies" :key="fam.family" class="family">
            <span class="family-name" :class="{ 'text-warning': fam.missing }">{{ fam.name }}</span>
            <div class="chips">
              <label v-for="m in fam.models" :key="m.value" class="chip" :class="{ on: cfg.degradedModels.includes(m.value), missing: fam.missing }" :title="fam.missing ? '当前指纹库不存在此模型，保存前请移出' : m.value">
                <input type="checkbox" class="visually-hidden" :checked="cfg.degradedModels.includes(m.value)" @change="toggleModel(m.value, ($event.target as HTMLInputElement).checked)">
                <span class="tick"><Check v-if="cfg.degradedModels.includes(m.value)" :size="10" :stroke-width="3.5" /></span>{{ m.label }}
              </label>
            </div>
          </div>
        </div>
      </details>
      <details class="disclosure rule-fold" :open="generalOpen" @toggle="generalOpen = ($event.target as HTMLDetailsElement).open">
        <summary><strong>通用设置</strong><span class="help">连续确认 {{ cfg.confirmationRounds }} 轮 · 失败重试 {{ cfg.failureRetries }} 次</span></summary>
        <div class="grid">
          <div v-for="f in ruleNumbers" :key="f.key" class="field">
            <label class="field-label" :for="id(f.key)">{{ f.label }}</label>
            <input :id="id(f.key)" class="control" type="number" :min="f.min" :max="f.max" :step="f.step" :value="cfg[f.key]" :aria-describedby="id(`${f.key}-help`)" @input="number($event, f.key)">
            <span :id="id(`${f.key}-help`)" class="help">{{ f.help }}</span>
          </div>
          <div class="field span-all">
            <span class="field-label">请求被拒绝后的处理</span>
            <ZSelect v-model="cfg.requestRejectedAction" :options="rejectedOptions" aria-label="请求被拒绝后的处理" />
            <span class="help">认证、Key 权限或模型参数被拒绝且失败重试耗尽后生效。保留调度时，已启用的定时或日志触发可在下次继续检测；停止调度后需在宿主手动恢复。此项独立于确认降智后的处理。</span>
          </div>
        </div>
      </details>
    </section>

    <!-- 2b. Question bank & tolerant timeline -->
    <section v-if="currentSection === 'probes'" ref="panel" class="panel probes" tabindex="-1" :aria-labelledby="id('probes')">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><ListChecks :size="17" /></span><div><h3 :id="id('probes')">题库与时间线</h3><p>维护自定义探针题目（如糖果推理、tibo 探针）和容错时间线规则。</p></div></div>
        <ZButton size="small" type="primary" :disabled="(cfg.probeCases?.length ?? 0) >= 32" @click="addProbeCase"><template #icon><Plus :size="14" /></template>新增题目</ZButton>
      </div>

      <div v-if="cfg.timeline" class="timeline-box">
        <div class="subhead">时间线容错规则（状态时长与连续正常）</div>
        <div class="grid">
          <div class="field">
            <label class="field-label" :for="id('tl-tol')">容忍偶发异常次数</label>
            <input :id="id('tl-tol')" v-model.number="cfg.timeline.tolerantErrors" class="control" type="number" min="0" max="10" step="1">
            <span class="help">默认 2。正常期间偶发 1–2 次异常但后续答对，自动忽略为概率错误，不打断「连续正常」。</span>
          </div>
          <div class="field">
            <label class="field-label" :for="id('tl-rec')">恢复正常连续轮数</label>
            <input :id="id('tl-rec')" v-model.number="cfg.timeline.recoverRuns" class="control" type="number" min="1" max="10" step="1">
            <span class="help">默认 1。切入降智段后，连续几轮正常切回正常段。</span>
          </div>
        </div>
      </div>

      <div class="subhead">自定义题库（{{ cfg.probeCases?.length ?? 0 }} / 32）</div>
      <div v-if="!(cfg.probeCases?.length)" class="help">暂无题目，点击右上角「新增题目」添加。</div>
      <div v-else class="probe-list">
        <article v-for="(item, index) in cfg.probeCases" :key="item.id" class="probe-card" :class="{ disabled: !item.enabled }">
          <div class="probe-card-head">
            <ZSwitch v-model="item.enabled" :label="item.enabled ? '已启用' : '已停用'" />
            <span class="pill sm" :class="item.role === 'verdict' ? 'tone-primary' : 'tone-neutral'">{{ item.role === 'verdict' ? '判定题' : '观察题' }}</span>
            <span class="mono probe-id">{{ item.id }}</span>
            <div class="probe-card-actions">
              <ZButton size="small" :disabled="index === 0" aria-label="上移题目" @click="moveProbeCase(index, -1)"><ArrowUp :size="14" /></ZButton>
              <ZButton size="small" :disabled="index === (cfg.probeCases?.length ?? 0) - 1" aria-label="下移题目" @click="moveProbeCase(index, 1)"><ArrowDown :size="14" /></ZButton>
              <ZButton size="small" variant="text" class="row-delete" aria-label="删除题目" @click="removeProbeCase(index)"><Trash2 :size="14" /></ZButton>
            </div>
          </div>
          <div class="grid">
            <div class="field"><span class="field-label">题目名称</span><ZInput v-model="item.name" placeholder="例如：tibo探针 / 糖果推理" /></div>
            <div class="field"><span class="field-label">题目角色</span><ZSelect v-model="item.role" :options="probeRoleOptions" /></div>
            <div class="field"><span class="field-label">匹配模式</span><ZSelect v-model="item.matchMode" :options="matchModeOptions" /></div>
            <div class="field"><span class="field-label">期望答案</span><ZInput v-model="item.expected" placeholder="例如：21 或关键词/正则" /></div>
            <div class="field"><span class="field-label">覆盖模型（可选）</span><ZInput v-model="item.model" :placeholder="`留空用默认 ${cfg.probeModel || 'gpt-6.3-astra'}`" /></div>
            <div class="field"><span class="field-label">推理强度（可选）</span><ZSelect v-model="item.reasoningEffort" :options="effortOptions" /></div>
            <div class="field span-all">
              <span class="field-label">提问内容（Prompt）</span>
              <textarea v-model="item.prompt" class="control" rows="3" placeholder="输入发送给模型的题目文本" />
            </div>
          </div>
        </article>
      </div>

      <div v-if="cfg.quotaEstimate" class="timeline-box quota-box">
        <div class="subhead">额度统计条与到期提醒</div>
        <div class="grid">
          <div class="field">
            <span class="field-label">顶部付费账号与 7 天额度统计条</span>
            <div class="switch-cell"><ZSwitch v-model="cfg.quotaEstimate.enabled" label="在账户页顶部显示统计条" /></div>
          </div>
          <div class="field">
            <span class="field-label">按实际消费反推总额</span>
            <div class="switch-cell"><ZSwitch v-model="cfg.quotaEstimate.estimateFromUsage" label="已用 ≥ 3% 时按费用 ÷ 比例估算（3% 前用套餐默认值）" /></div>
          </div>
          <div class="field">
            <span class="field-label">按限制计算可用额度</span>
            <div class="switch-cell"><ZSwitch v-model="cfg.quotaEstimate.useLimit" label="区分不限 / 按限制（按各号 7d 上限 % 折算，停用、限流、超额计 0）" /></div>
          </div>
          <div class="field">
            <span class="field-label">正常 / 降智统计划分方式</span>
            <ZSelect v-model="cfg.quotaEstimate.countBy" :options="quotaCountByOptions" aria-label="正常与降智划分方式" />
          </div>
          <div class="field">
            <span class="field-label">顶部今日使用默认口径</span>
            <ZSelect v-model="cfg.quotaEstimate.todayUsageMode" :options="todayUsageModeOptions" aria-label="顶部今日使用默认口径" />
          </div>
          <div class="field">
            <label class="field-label" :for="id('exp-warn')">快到期提醒天数</label>
            <input :id="id('exp-warn')" v-model.number="cfg.quotaEstimate.expiryWarnDays" class="control" type="number" min="1" max="365" step="1">
            <span class="help">距离订阅到期不足该天数时高亮提醒（默认 7 天）。</span>
          </div>
        </div>
        <div class="subhead">各套餐默认 7 天上限（USD）</div>
        <div class="quota-tier-grid">
          <div v-for="tier in planQuotaKeys" :key="tier" class="field">
            <label class="field-label mono" :for="id(`pq-${tier}`)">{{ planQuotaLabels[tier] }}</label>
            <input :id="id(`pq-${tier}`)" v-model.number="cfg.quotaEstimate.planQuota[tier]" class="control" type="number" min="1" max="1000000" step="1">
          </div>
        </div>
      </div>
    </section>

    <!-- Shared account actions -->
    <section v-if="currentSection === 'actions'" ref="panel" class="panel actions" tabindex="-1" :aria-labelledby="id('actions')">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><UserX :size="17" /></span><div><h3 :id="id('actions')">降智处理</h3><p>手动、被动、日志和定时检测共用以下设置。</p></div></div>
      </div>
      <div class="action-section span-all" role="group" :aria-labelledby="id('destinations')">
        <h4 :id="id('destinations')"><FolderOpen :size="16" />分组设置</h4>
        <div class="action-box destinations">
          <div class="field">
            <span class="field-label">待测试分组</span>
            <ZSelect v-model="cfg.pendingGroupId" :options="pendingOptions" placeholder="选择已有分组" aria-label="待测试分组" />
            <span class="help">检测前移入，请核对计量 Key 权限</span>
          </div>
          <div class="field">
            <span class="field-label">降智隔离分组</span>
            <ZSelect v-model="cfg.targetGroupId" :options="targetOptions" placeholder="选择已有分组" aria-label="降智隔离分组" />
            <span class="help">手动「移隔离」和自动降智移组共用</span>
          </div>
          <div class="field">
            <span class="field-label">正常分组</span>
            <ZSelect v-model="normalSelection" multiple clearable :options="normalOptions" placeholder="选择一个或多个分组" aria-label="正常分组" />
            <span class="help">移回正常时加入全部所选分组</span>
          </div>
        </div>
        <p class="help">移组会替换账户的全部分组。首次移入待测试组或降智组前会保存原分组，复测时保留这份记录。</p>
        <span v-if="restoreError" class="help text-danger field-error" role="status"><CircleAlert :size="12" aria-hidden="true" />{{ restoreError }}</span>
      </div>

      <div class="action-section" role="group" :aria-labelledby="id('before')">
        <h4 :id="id('before')"><Activity :size="16" />检测前与未降智时</h4>
        <div class="action-box">
          <div class="action-row">
            <ZSwitch v-model="cfg.moveBeforeDetection" label="检测前移入待测试分组" />
            <span class="help">移组成功后才发送请求。失败、取消或证据不足时，账户留在待测试组。</span>
          </div>
          <div class="action-row">
            <ZSwitch v-model="cfg.autoRestore" :disabled="!cfg.moveBeforeDetection" label="未降智时自动移回" />
            <span class="help">{{ cfg.moveBeforeDetection ? '仅在明确判定未降智且账户仍在待测试组时执行。' : '需先开启检测前移组。' }}</span>
          </div>
        </div>
      </div>

      <div class="action-section" role="group" :aria-labelledby="id('degraded')">
        <h4 :id="id('degraded')"><ShieldAlert :size="16" class="text-danger" />确认降智后</h4>
        <div class="action-box">
          <div class="action-row">
            <ZSwitch v-model="cfg.autoMoveGroup" label="确认降智后移入指定分组" />
            <span class="help">关闭后仍可手动移入降智目标分组。</span>
          </div>
          <div class="action-row">
            <ZSwitch v-model="cfg.onlyMoveFromNormalGroups" :disabled="!cfg.autoMoveGroup" label="仅自动迁移「正常分组」内的账号" />
            <span class="help">{{ cfg.autoMoveGroup ? '开启后，仅当前处于正常分组的账号测出降智时才自动移入隔离；其他分组只记录状态不乱动。' : '需先开启「确认降智后移入指定分组」。' }}</span>
          </div>
          <div class="action-row">
            <ZSwitch v-model="cfg.autoDisable" label="确认降智后自动关闭该账户调度" />
            <span class="help" :class="{ 'text-warning': cfg.autoDisable }">关闭调度后，定时计划会跳过该账户，需在宿主中手动恢复调度。</span>
          </div>
        </div>
      </div>

      <div class="action-section span-all" role="group" :aria-labelledby="id('return-targets')">
        <h4 :id="id('return-targets')"><Undo2 :size="16" />移回目标</h4>
        <div class="action-box">
          <div class="action-row target-row">
            <span class="field-label" :id="id('restore')">自动移回目标</span>
            <ZSegmented v-model="autoTarget" :disabled="!cfg.autoRestore" :options="restoreOptions" :aria-labelledby="id('restore')" />
            <span class="help">{{ cfg.autoRestore ? '用于未降智时自动移回。' : '开启「未降智时自动移回」后可设置。' }}</span>
          </div>
          <div class="action-row target-row">
            <span class="field-label" :id="id('manual-target')">手动移回目标</span>
            <ZSegmented v-model="manualTarget" :options="restoreOptions" :aria-labelledby="id('manual-target')" />
            <span class="help">账户列表中的「{{ cfg.manualRestoreOriginal ? '移回原分组' : '移回正常' }}」适用于单个和批量操作。</span>
          </div>
        </div>
        <p v-if="cfg.manualRestoreOriginal || (cfg.autoRestore && cfg.restoreOriginal)" class="help">按账户恢复原分组，包括未分组。无历史原分组信息时会报错，账户分组保持不变。</p>
        <p v-if="!cfg.manualRestoreOriginal && !normalSelection.length" class="help">尚未选择正常分组，单个账户的「移回正常」按钮将隐藏。</p>
      </div>

      <div v-if="cfg.recovery" class="action-section span-all" role="group" :aria-labelledby="id('recovery')">
        <h4 :id="id('recovery')"><Clock :size="16" />复活观察期（降智自动回归正常）</h4>
        <div class="action-box">
          <div class="action-row">
            <ZSwitch v-model="cfg.recovery.enabled" label="启用复活观察期" />
            <span class="help">降智号首次测出正常后先进入「复活观察中」，持续正常满设定时长后才正式回归正常。</span>
          </div>
          <div class="grid">
            <div class="field">
              <label class="field-label" :for="id('rec-hours')">持续正常时长（小时）</label>
              <input :id="id('rec-hours')" v-model.number="cfg.recovery.observeHours" class="control" type="number" min="1" max="720" step="1">
              <span class="help">默认 24 小时（1 天）；按持续正常时长判断转正，不设额外轮数门槛。</span>
            </div>
            <div class="field">
              <label class="field-label" :for="id('rec-blips')">观察期偶发容错（次）</label>
              <input :id="id('rec-blips')" v-model.number="cfg.recovery.observeTolerantErrors" class="control" type="number" min="0" max="5" step="1">
              <span class="help">允许的概率误判次数（默认 1），超出则打回降智隔离重新计时。</span>
            </div>
          </div>
          <div class="action-row">
            <ZSwitch v-model="cfg.recovery.autoEnableOnRestore" label="正式回归正常时自动重新启用调度" />
            <ZSwitch v-model="cfg.recovery.autoRestoreGroup" label="正式回归正常时自动移回原分组 / 正常分组" />
          </div>
        </div>
      </div>

      <div v-if="cfg.naming" class="action-section span-all" role="group" :aria-labelledby="id('naming')">
        <h4 :id="id('naming')"><SlidersHorizontal :size="16" />三态自动改名</h4>
        <div class="action-box">
          <div class="action-row">
            <ZSwitch v-model="cfg.naming.enabled" label="状态切换时自动更新 CPR 账户名称" />
            <ZButton size="small" :disabled="busy || dirty" :loading="pending==='apply-naming'" :title="dirty ? '请先保存全部参数后再执行批量改名' : '按当前已保存的命名规则批量更新全部 OpenAI 账户名称'" @click="emit('applyNaming')">立即按规则批量改名</ZButton>
          </div>
          <div class="grid">
            <div class="field span-all">
              <label class="field-label" :for="id('naming-fmt')">命名模板</label>
              <ZInput :id="id('naming-fmt')" v-model="cfg.naming.format" placeholder="{状态码}-{档位码}-{套餐}-{邮箱}" />
              <span class="help">可用占位符：<code>{状态码}</code> <code>{状态}</code> <code>{档位码}</code> <code>{套餐}</code> <code>{邮箱}</code> <code>{邮箱前缀}</code></span>
            </div>
            <div class="field"><label class="field-label" :for="id('code-n')">正常状态码</label><ZInput :id="id('code-n')" v-model="cfg.naming.normalCode" placeholder="0" /></div>
            <div class="field"><label class="field-label" :for="id('code-r')">观察状态码</label><ZInput :id="id('code-r')" v-model="cfg.naming.recoveringCode" placeholder="1" /></div>
            <div class="field"><label class="field-label" :for="id('code-d')">降智状态码</label><ZInput :id="id('code-d')" v-model="cfg.naming.degradedCode" placeholder="2" /></div>
          </div>
          <div class="subhead">各套餐档位码与名称映射</div>
          <div class="naming-tier-grid">
            <div v-for="tk in namingTierKeys" :key="tk" class="naming-tier-item">
              <span class="naming-tier-name">{{ namingTierNames[tk] }}</span>
              <input v-if="cfg.naming.tiers[tk]" v-model="cfg.naming.tiers[tk]!.code" class="control mono nt-code" maxlength="16" :aria-label="`${namingTierNames[tk]} 档位码`" placeholder="码">
              <input v-if="cfg.naming.tiers[tk]" v-model="cfg.naming.tiers[tk]!.label" class="control mono nt-label" maxlength="32" :aria-label="`${namingTierNames[tk]} 套餐名`" placeholder="套餐名">
            </div>
          </div>
          <div class="naming-preview mono">
            <span>Team 正常：<b>{{ previewNaming('normal', 'team5x') }}</b></span>
            <span>Plus 正常：<b>{{ previewNaming('normal', 'plus') }}</b></span>
            <span>观察：<b>{{ previewNaming('recovering', 'plus') }}</b></span>
            <span>降智：<b>{{ previewNaming('degraded', 'plus') }}</b></span>
          </div>
        </div>
      </div>

      <div v-if="cfg.weights" class="action-section span-all" role="group" :aria-labelledby="id('weights')">
        <h4 :id="id('weights')"><SlidersHorizontal :size="16" />套餐调度权重（CPR 优先级）</h4>
        <div class="action-box">
          <div class="action-row">
            <span class="help">CPR 严格优先调度权重最高档位（1–100，默认 1；推荐 Team 设 100 优先消耗，其他保持 1）。</span>
            <ZButton size="small" :disabled="busy || dirty" :loading="pending==='apply-weights'" :title="dirty ? '请先保存全部参数后再执行批量改权重' : '按当前已保存的权重规则批量更新全部 OpenAI 账户权重'" @click="emit('applyWeights')">立即按规则批量改权重</ZButton>
          </div>
          <div class="quota-tier-grid">
            <div v-for="tk in weightTierKeys" :key="tk" class="field">
              <label class="field-label" :for="id(`wt-${tk}`)">{{ namingTierNames[tk] }}</label>
              <input :id="id(`wt-${tk}`)" v-model.number="cfg.weights.tiers[tk]" class="control mono" type="number" min="1" max="100" step="1">
            </div>
            <div class="field">
              <label class="field-label" :for="id('wt-default')">其他默认</label>
              <input :id="id('wt-default')" v-model.number="cfg.weights.defaultWeight" class="control mono" type="number" min="1" max="100" step="1">
            </div>
          </div>
        </div>
      </div>

      <div v-if="cfg.fastMode" class="action-section span-all" role="group" :aria-labelledby="id('fast-mode')">
        <h4 :id="id('fast-mode')"><Zap :size="16" />Fast / Ultrafast 加速策略（按套餐 / 单号）</h4>
        <div class="action-box">
          <div class="action-row">
            <ZSwitch v-model="cfg.fastMode.enabled" label="开启按套餐 / 单号自动注入 service_tier" />
            <div class="region-presets">
              <button type="button" class="region-preset-btn" @click="applyFastModePreset('team_fast')">仅 Team 开 Fast</button>
              <button type="button" class="region-preset-btn" @click="applyFastModePreset('team_ultrafast')">仅 Team 开 Ultrafast</button>
              <button type="button" class="region-preset-btn" @click="applyFastModePreset('all_default')">全部跟随默认</button>
            </div>
          </div>
          <p class="help">
            在 CPR 选定上游账号后的 <code>attempt</code> 阶段自动改写 OpenAI 请求体 <code>service_tier</code>（保留原字段顺序），<b>所有用户照常走「正常」分组、无需改 Key 分组权限</b>。也可在主页点单号「设置」覆盖单个账号。
          </p>
          <div class="quota-tier-grid">
            <div v-for="tk in weightTierKeys" :key="tk" class="field">
              <label class="field-label" :for="id(`fm-${tk}`)">{{ namingTierNames[tk] }}</label>
              <ZSelect :id="id(`fm-${tk}`)" v-model="cfg.fastMode.tiers[tk]" :disabled="!cfg.fastMode.enabled" :options="fastModeSelectOptions" :aria-label="`${namingTierNames[tk]} Fast 加速模式`" @update:model-value="tk === 'pro200' && $event && (cfg.fastMode!.tiers.pro = $event)" />
            </div>
            <div class="field">
              <label class="field-label" :for="id('fm-default')">其他默认</label>
              <ZSelect :id="id('fm-default')" v-model="cfg.fastMode.defaultMode" :disabled="!cfg.fastMode.enabled" :options="fastModeSelectOptions" aria-label="其他套餐默认 Fast 加速模式" />
            </div>
          </div>
          <div v-if="fastAccountOverrideCount > 0" class="action-row">
            <span class="help">当前有 <b>{{ fastAccountOverrideCount }}</b> 个账号设置了单号覆盖（优先级高于套餐规则）。</span>
            <ZButton size="small" :disabled="busy" @click="clearFastAccountOverrides">清空全部单号覆盖</ZButton>
          </div>
        </div>
      </div>

      <div class="action-section span-all" role="group" :aria-labelledby="id('enc-reasoning')">
        <h4 :id="id('enc-reasoning')"><ShieldAlert :size="16" />跨上游加密推理（<code>encrypted_content</code>）兼容处理</h4>
        <div class="action-box">
          <div class="action-row">
            <div class="field" style="flex: 1 1 280px; max-width: 420px;">
              <label class="field-label" :for="id('enc-reasoning-mode')">剥离策略</label>
              <ZSelect :id="id('enc-reasoning-mode')" v-model="cfg.stripEncryptedReasoning" :options="encryptedReasoningOptions" aria-label="跨上游加密推理剥离策略" />
            </div>
          </div>
          <p class="help">
            当多轮对话上一轮来自外部中转 / 其他渠道，下一轮切到本 CPR 账号时，OpenAI 会因无法解密 <code>gAAA...</code> 思考密文而报 <code>HTTP 400 invalid_encrypted_content</code>。
            开启「<b>仅跨上游 / 换号自动剥离</b>」后，本 CPR <b>同账号正常续聊原字节透传零影响</b>，仅在检测到外部上游或换号时自动移除 <code>input[]</code> 中未被引用的 <code>type: "reasoning"</code> 加密块，<b>绝不改动用户/助手消息、工具调用及 <code>compaction</code> 压缩块</b>。
          </p>
        </div>
      </div>
    </section>

    <section v-if="currentSection === 'passive'" ref="panel" class="panel passive" tabindex="-1" :aria-labelledby="id('passive')">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><Activity :size="17" /></span><div>
          <h3 :id="id('passive')">被动检测</h3>
        </div></div>
        <div class="passive-actions">
          <PassiveHelp :cooldown="cfg.triggerCooldownMinutes" />
          <ZSwitch v-model="passive.enabled" label="启用被动检测" />
        </div>
      </div>
      <div class="grid">
        <div class="field"><span class="field-label">订阅类型</span><ZSelect v-model="passive.plans" multiple clearable collapse-tags :disabled="!accountsReady" :options="planOptions" placeholder="全部订阅" aria-label="被动检测订阅筛选" /></div>
        <div class="field"><span class="field-label">分组</span><ZSelect v-model="passive.groups" multiple clearable collapse-tags :options="groupOptions" placeholder="全部分组" aria-label="被动检测分组筛选" /></div>
      </div>
      <div class="plan-line">
        <strong>检测内容</strong>
        <ZButton size="small" :disabled="!cfg.keyId" :loading="loadingModels" @click="fetchModels">获取模型列表</ZButton>
        <ZButton size="small" :disabled="passive.rules.length >= 128" @click="addRule">添加模型</ZButton>
      </div>
      <p class="help rule-notes">每行一个模型。HTTP 和 WS 分开设置。例如，WS 填 0.98 时，返回的 top_p 接近 0.98 就复测。留空时不靠该值触发。</p>
      <datalist :id="id('passive-models')"><option v-for="m in models" :key="m" :value="m" /></datalist>
      <div class="passive-rules">
        <div v-for="(rule,i) in passive.rules" :key="i" class="passive-rule">
          <label class="field">
            <span class="field-label">上游模型</span>
            <input v-model.trim="rule.model" class="control" :list="id('passive-models')" :aria-label="'上游模型 '+(i+1)" placeholder="输入或选择模型" maxlength="128" required>
          </label>
          <div class="field">
            <span class="field-label">HTTP 安全缓冲</span>
            <ZSelect v-model="rule.safety" :options="safetyOptions" :aria-label="'HTTP 安全缓冲 '+(i+1)" />
          </div>
          <label v-for="field in sampleFields" :key="field.key" class="field">
            <span class="field-label">{{ field.label }}</span>
            <input class="control" type="number" :aria-label="field.label+' '+(i+1)" :value="rule[field.key]" min="0" max="1" step="any" placeholder="不检查" @input="setSample(rule,field.key,$event)">
          </label>
          <ZButton size="small" variant="text" :aria-label="'删除模型规则 '+(i+1)" @click="passive.rules.splice(i,1)">删除</ZButton>
        </div>
      </div>
      <p v-if="passiveError" role="alert" class="help text-danger">{{ passiveError }}</p>
    </section>

    <!-- 4. Request log trigger -->
    <section v-if="currentSection === 'trigger'" ref="panel" class="panel trigger" tabindex="-1" :aria-labelledby="id('trigger')">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><BellRing :size="17" /></span><div><h3 :id="id('trigger')">请求日志触发</h3><p>请求出现下方错误码时，自动为符合条件的账户安排检测。</p></div></div>
        <div v-if="triggerState" class="panel-actions"><span class="pill dot" :class="triggerState.tone">{{ triggerState.text }}</span></div>
      </div>
      <div class="grid">
        <div class="field">
          <label class="field-label" :for="id('codes')">触发错误码</label>
          <input :id="id('codes')" v-model="codesText" class="control" placeholder="例如 503, server_is_overloaded" :aria-describedby="id('codes-help')" :aria-invalid="invalidCodes.length > 0 || undefined">
          <span v-if="invalidCodes.length" :id="id('codes-help')" class="help text-danger field-error"><CircleAlert :size="12" aria-hidden="true" />无效错误码 · {{ invalidCodes.join('、') }}</span>
          <span v-else :id="id('codes-help')" class="help">可混填 100–599 的 HTTP 状态码和上游错误码，用逗号或空格分隔，最多 32 个。留空仅关闭错误码触发。</span>
        </div>
        <div v-if="errorTrigger" class="field span-all">
          <span class="field-label">运行状态</span>
          <dl class="stats">
            <div><dt>最近检查</dt><dd class="tabular">{{ date(errorTrigger.checkedAt) }}</dd></div>
            <div><dt>最近命中</dt><dd v-if="errorTrigger.matchedAt" :title="`${errorTrigger.matchedAccount || '未知账户'} · ${errorTrigger.matchedCode} · ${date(errorTrigger.matchedAt)}`">{{ errorTrigger.matchedAccount || '未知账户' }} · <b>{{ errorTrigger.matchedCode }}</b> · <span class="tabular">{{ date(errorTrigger.matchedAt) }}</span></dd><dd v-else class="muted">暂无</dd></div>
            <div><dt>累计触发</dt><dd class="tabular">{{ errorTrigger.matchedTotal }} 次</dd></div>
          </dl>
        </div>
        <div class="field"><span class="field-label">订阅类型</span><ZSelect v-model="cfg.triggerPlans" multiple clearable collapse-tags :disabled="!accountsReady" :options="planOptions" placeholder="全部订阅" aria-label="日志触发订阅筛选" /></div>
        <div class="field"><span class="field-label">分组</span><ZSelect v-model="cfg.triggerGroups" multiple clearable collapse-tags :options="groupOptions" placeholder="全部分组" aria-label="日志触发分组筛选" /></div>
        <p class="help">每项可多选，留空表示不限。两项都设置时，账户须同时符合订阅类型和分组条件。</p>
      </div>
      <div v-if="errorTrigger?.error" class="notice tone-danger block"><CircleAlert :size="15" /><span>最近错误：{{ errorTrigger.error }}</span></div>
    </section>

    <!-- 6. Fingerprint bank -->
    <section v-if="currentSection === 'bank'" ref="panel" class="panel bank" tabindex="-1" :aria-labelledby="id('bank')">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><Fingerprint :size="17" /></span><div><h3 :id="id('bank')">lm-detector 指纹库</h3><p>来源 <span class="mono source">https://lm.ikale.io/data/</span>（lm-detector 参考库与检测器）；下载经兼容性与离线评分校验后应用，进行中的检测继续使用原版本。</p></div></div>
        <div class="panel-actions"><ZButton :loading="pending==='bank:check'" :disabled="busy" @click="emit('bank', 'check')"><template #icon><RefreshCw :size="14" /></template>检查更新</ZButton></div>
      </div>
      <dl class="meta-grid">
        <div v-for="item in bankMeta" :key="item.label" class="meta-item"><dt>{{ item.label }}</dt><dd :class="{ mono: item.mono, tabular: !item.mono }" :title="item.value">{{ item.value }}</dd></div>
      </dl>
      <div class="plan-line help">
        <span>当前库 {{ storage(banks.active) }}</span>
        <span v-if="banks.previous">上一版本 {{ storage(banks.previous) }}</span>
      </div>
      <div v-if="banks.update.error" class="notice tone-danger block" role="alert"><CircleAlert :size="15" /><span>{{ banks.update.error }}</span></div>
      <div v-if="banks.update.available" class="update">
        <div class="update-text">
          <b>发现新指纹库 · <span class="mono">{{ banks.update.available.commit.slice(0, 12) }}</span></b>
          <span v-if="banks.update.available.storedBytes">预计存储 {{ storage(banks.update.available) }}</span>
          <span v-if="Math.max(banks.update.available.rawBytes || 0, banks.update.available.storedBytes || 0) > 0.9 * 16777216">原始数据或编码后体积已超过 16 MiB 上限的 90%，后续更新可能需要升级插件。</span>
          <span>新增：{{ banks.update.added.join('、') || '无' }}</span>
          <span>移除：{{ banks.update.removed.join('、') || '无' }}</span>
        </div>
        <ZButton type="primary" :loading="pending==='bank:apply'" :disabled="busy" @click="emit('bank', 'apply')"><template #icon><Download :size="14" /></template>下载并应用</ZButton>
      </div>
      <div class="bank-row">
        <div class="button-row">
          <ZButton :disabled="!banks.previous || busy" :loading="pending==='bank:rollback'" @click="emit('bank', 'rollback')"><template #icon><Undo2 :size="14" /></template>回退上一版本</ZButton>
          <ZButton :disabled="banks.active.hash === banks.builtin.hash || busy" :loading="pending==='bank:builtin'" @click="emit('bank', 'builtin')"><template #icon><ArchiveRestore :size="14" /></template>恢复内置库</ZButton>
        </div>
        <button type="button" class="link-toggle" :aria-expanded="showModels" @click="showModels = !showModels">{{ showModels ? '收起模型列表' : `查看当前全部模型（${banks.active.models.length}）` }}<ChevronDown :size="14" :class="{ flipped: showModels }" aria-hidden="true" /></button>
      </div>
      <div v-if="showModels" class="chips model-list"><span v-for="m in banks.active.models" :key="m.id" class="chip static" :title="m.id">{{ m.label }}</span></div>
      <div class="subhead">自动更新</div>
      <div class="grid">
        <div class="field">
          <span class="field-label">自动检查更新</span>
          <div class="switch-cell"><ZSwitch v-model="cfg.autoCheckUpdates" label="后台定期检查（手动应用）" /></div>
        </div>
        <div class="field"><label class="field-label" :for="id('updateIntervalHours')">检查间隔（小时）</label><input :id="id('updateIntervalHours')" class="control" type="number" min="1" max="720" :value="cfg.updateIntervalHours" @input="number($event, 'updateIntervalHours')"></div>
        <div class="field">
          <span class="field-label">HTTPS 镜像前缀（可选）</span>
          <ZInput v-model="cfg.mirrorPrefix" placeholder="https://your-mirror.example" aria-label="GitHub镜像前缀" :aria-describedby="id('mirror-help')" />
          <span :id="id('mirror-help')" class="help">留空时依次使用 lm.ikale.io 与 jsdmirror 镜像；填写后实际地址为 镜像前缀/https://lm.ikale.io/data/…，保存后生效。</span>
        </div>
      </div>
      <details class="plan-preview disclosure danger-zone">
        <summary>准备降级至 2.2.1</summary>
        <p>此操作会清空所有定时计划和在线指纹库，切回 2.2.1 内置库。保留首个旧版支持的方法，仅启用 top_p 时改用指纹检测。复检与被动检测配置将清除。仅在降级插件前使用，请先导出配置。</p>
        <label class="confirm-check"><input type="checkbox" v-model="confirmDowngrade"> 我已备份，确认清理计划与在线库</label>
        <ZButton type="danger" variant="plain" :disabled="dirty || busy || !confirmDowngrade" :loading="pending==='downgrade'" @click="emit('downgrade')">清理并准备降级</ZButton>
      </details>
    </section>

    <!-- 6b. WeCom webhook & scheduled notifications -->
    <section v-if="currentSection === 'wecom' && cfg.wecom" ref="panel" class="panel wecom" tabindex="-1" :aria-labelledby="id('wecom')">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><Send :size="17" /></span><div><h3 :id="id('wecom')">企业微信通知</h3><p>支持账号降智/复活实时告警，以及按每日时刻或固定间隔定时推送号池与额度汇总。</p></div></div>
        <div class="panel-actions">
          <ZButton size="small" :disabled="busy || !!wecomBusy" :loading="wecomBusy==='test'" @click="sendWeCom('test')"><template #icon><Send :size="14" /></template>发送测试</ZButton>
          <ZButton size="small" type="primary" :disabled="busy || !!wecomBusy" :loading="wecomBusy==='digest'" @click="sendWeCom('digest')">立即发一次汇总</ZButton>
        </div>
      </div>

      <dl v-if="wecomState" class="stats wecom-stats">
        <div><dt>下次定时</dt><dd class="tabular">{{ cfg.wecom.enabled && cfg.wecom.digestEnabled ? date(wecomState.nextDigestDue) : '未开启' }}</dd></div>
        <div><dt>上次汇总</dt><dd class="tabular">{{ date(wecomState.lastDigestAt) }}</dd></div>
        <div><dt>上次告警</dt><dd class="tabular">{{ date(wecomState.lastEventAt) }}</dd></div>
        <div><dt>累计推送</dt><dd class="tabular">{{ wecomState.sentTotal }} 次</dd></div>
        <div v-if="wecomState.lastError" class="span-all"><dt>最近错误</dt><dd class="text-danger">{{ wecomState.lastError }}</dd></div>
      </dl>

      <div class="grid">
        <div class="field span-all">
          <ZSwitch v-model="cfg.wecom.enabled" label="启用企业微信机器人通知" />
          <span class="help">通过 CPR 宿主受管 HTTPS 发送至群机器人 Webhook，自动沿用宿主代理设置。</span>
        </div>
        <div class="field span-all">
          <label class="field-label" :for="id('wecom-url')">群机器人 Webhook 地址</label>
          <div class="inline-control">
            <input :id="id('wecom-url')" v-model="cfg.wecom.webhookUrl" class="control mono" :type="showWebhook ? 'text' : 'password'" placeholder="https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=..." autocomplete="off" spellcheck="false">
            <ZButton size="small" @click="showWebhook = !showWebhook">{{ showWebhook ? '隐藏' : '显示' }}</ZButton>
          </div>
          <span class="help">支持企业微信官方 Webhook 或自建 HTTPS 反代地址。测试发送与立即汇总可直接用当前输入测试，保存后对后台任务生效。</span>
        </div>
      </div>

      <div class="subhead">实时事件告警</div>
      <div class="action-box">
        <div class="action-row">
          <ZSwitch v-model="cfg.wecom.notifyOnDegraded" label="账号确认降智时立即通知" />
          <span class="help">首次确认降智或观察期内复发打回降智时推送。</span>
        </div>
        <div class="action-row">
          <ZSwitch v-model="cfg.wecom.notifyOnRecovering" label="账号进入复活观察期时通知" />
          <span class="help">降智号首次复测正常、开始观察期时推送。</span>
        </div>
        <div class="action-row">
          <ZSwitch v-model="cfg.wecom.notifyOnRestored" label="账号满观察期正式回归正常时通知" />
          <span class="help">通过观察期自动恢复正常状态时推送。</span>
        </div>
      </div>

      <div class="subhead-row">
        <div class="subhead">定时日报计划（{{ cfg.wecom.digestSchedules?.length ?? 0 }} / 12）</div>
        <ZButton size="small" :disabled="(cfg.wecom.digestSchedules?.length ?? 0) >= 12" @click="addWeComSlot"><template #icon><Plus :size="13" /></template>新增定时日报</ZButton>
      </div>
      <div class="grid">
        <div class="field span-all">
          <ZSwitch v-model="cfg.wecom.digestEnabled" label="开启定时日报播报" />
          <span class="help">可配多条独立时刻，例如 08:30 发昨日全天使用量 + 当前号池，19:30 发今日截至当前使用量 + 当前号池。</span>
        </div>
        <div class="field">
          <span class="field-label">时区（IANA）</span>
          <ZInput v-model="cfg.wecom.digestTimezone" placeholder="Asia/Shanghai" aria-label="企微定时时区" />
        </div>
        <div class="field">
          <label class="field-label" :for="id('wecom-exp')">到期提醒天数</label>
          <input :id="id('wecom-exp')" v-model.number="cfg.wecom.expiringDays" class="control" type="number" min="1" max="365" step="1">
        </div>
        <div class="field">
          <label class="field-label" :for="id('wecom-upg')">可升级连续正常天数</label>
          <input :id="id('wecom-upg')" v-model.number="cfg.wecom.upgradeStreakDays" class="control" type="number" min="1" max="365" step="1">
        </div>
      </div>

      <div class="wecom-slots">
        <article
          v-for="slot in cfg.wecom.digestSchedules"
          :key="slot.id"
          class="wecom-slot"
          :class="{ disabled: !slot.enabled, active: activeWeComSlot?.id === slot.id }"
        >
          <div class="wecom-slot-head">
            <ZSwitch v-model="slot.enabled" :label="slot.enabled ? '已启用' : '已停用'" />
            <ZInput v-model="slot.name" class="wecom-slot-name" placeholder="计划名称" aria-label="定时日报名称" />
            <div class="wecom-slot-actions">
              <ZButton size="small" :type="activeWeComSlot?.id === slot.id ? 'primary' : 'default'" @click="wecomPreviewSlotId = slot.id">预览</ZButton>
              <ZButton size="small" :disabled="busy || !!wecomBusy" :loading="wecomBusy===`digest:${slot.id}`" @click="sendWeCom('digest', slot.id)">立即发</ZButton>
              <ZButton size="small" variant="text" :disabled="(cfg.wecom.digestSchedules?.length ?? 0) <= 1" title="删除此条定时日报" @click="removeWeComSlot(slot.id)"><Trash2 :size="14" /></ZButton>
            </div>
          </div>
          <div class="grid wecom-slot-grid">
            <div class="field">
              <span class="field-label">使用量统计范围</span>
              <ZSelect v-model="slot.usageWindow" :options="wecomUsageWindowOptions" aria-label="使用量统计范围" />
            </div>
            <div class="field">
              <span class="field-label">推送周期</span>
              <ZSelect v-model="slot.kind" :options="kindOptions" aria-label="推送周期" />
            </div>
            <div v-if="slot.kind === 'daily'" class="field">
              <label class="field-label" :for="id(`slot-time-${slot.id}`)">每日时刻</label>
              <input :id="id(`slot-time-${slot.id}`)" v-model="slot.time" class="control" type="time" required>
            </div>
            <div v-else class="field">
              <label class="field-label" :for="id(`slot-int-${slot.id}`)">间隔（分钟）</label>
              <input :id="id(`slot-int-${slot.id}`)" v-model.number="slot.intervalMinutes" class="control" type="number" min="15" max="43200" step="1">
            </div>
            <div class="field">
              <span class="field-label">模板风格</span>
              <ZSelect v-model="slot.reportMode" :options="wecomReportModes" aria-label="模板风格" />
            </div>
          </div>
        </article>
      </div>

      <div class="field span-all wecom-custom-box">
        <div class="wecom-tpl-bar">
          <div class="wecom-tpl-tabs" role="tablist" aria-label="日报模板编辑切换">
            <button
              type="button"
              role="tab"
              class="wecom-tpl-tab"
              :class="{ active: wecomEditMode === 'brief' }"
              :aria-selected="wecomEditMode === 'brief'"
              @click="wecomEditMode = 'brief'"
            >
              精简日报<span v-if="(cfg.wecom.briefTemplate || '').trim()" class="wecom-mod-dot" title="已自定义修改" />
            </button>
            <button
              type="button"
              role="tab"
              class="wecom-tpl-tab"
              :class="{ active: wecomEditMode === 'standard' }"
              :aria-selected="wecomEditMode === 'standard'"
              @click="wecomEditMode = 'standard'"
            >
              标准汇总<span v-if="(cfg.wecom.standardTemplate || '').trim()" class="wecom-mod-dot" title="已自定义修改" />
            </button>
            <button
              type="button"
              role="tab"
              class="wecom-tpl-tab"
              :class="{ active: wecomEditMode === 'custom' }"
              :aria-selected="wecomEditMode === 'custom'"
              @click="wecomEditMode = 'custom'"
            >
              自定义模板
            </button>
          </div>
          <div class="wecom-tpl-actions">
            <ZButton size="small" @click="copyWeComAiPrompt"><template #icon><Copy :size="13" /></template>复制给 AI 改</ZButton>
            <template v-if="wecomEditMode === 'custom'">
              <ZButton size="small" @click="loadWeComPreset('brief')">载入精简</ZButton>
              <ZButton size="small" @click="loadWeComPreset('standard')">载入标准</ZButton>
            </template>
            <ZButton
              v-else
              size="small"
              :disabled="wecomEditMode === 'brief' ? !(cfg.wecom.briefTemplate || '').trim() : !(cfg.wecom.standardTemplate || '').trim()"
              @click="resetActiveWeComTemplate"
            >恢复默认</ZButton>
          </div>
        </div>
        <span class="help">所有模板均可直接编辑并即时预览；用量变量默认采用<strong>真实业务值</strong>（已排除检测计量 Key 测试流量），也可插入测试/全部用量变量。点击「复制给 AI 改」可一键带出当前模板与全量变量清单。</span>
        <p v-if="wecomCopyNotice" class="wecom-copy-ok">{{ wecomCopyNotice }}</p>
        <div class="wecom-vars">
          <button v-for="v in wecomTemplateVars" :key="v.key" type="button" class="wecom-var-chip" :title="`点击插入 {{${v.key}}}${wecomVars?.[v.key] ? ' · 当前：' + wecomVars[v.key] : ''}`" @click="insertWeComVar(v.key)">{{ v.label }}</button>
        </div>
        <textarea :id="id('wecom-tpl')" ref="wecomTplField" v-model="activeWeComTemplateText" class="control mono" rows="8" placeholder="输入企业微信 Markdown 模板，点击上方标签插入变量" spellcheck="false" />
      </div>

      <div class="subhead">实时预览<span v-if="activeWeComSlot" class="subhead-tag"> · {{ activeWeComSlot.name }} · {{ wecomEditMode === 'brief' ? '精简日报' : wecomEditMode === 'custom' ? '自定义模板' : '标准汇总' }}</span></div>
      <div class="wecom-preview-box">
        <div class="field-row">
          <span class="help">切换计划、用量范围或模板时本地即时渲染；点击右侧按钮重新拉取最新号池与消费数据。</span>
          <ZButton size="small" :loading="wecomBusy==='preview'" :disabled="!!wecomBusy" @click="loadWeComPreview(true)"><template #icon><RefreshCw :size="13" /></template>刷新实时预览</ZButton>
        </div>
        <pre v-if="wecomRenderedPreview" class="wecom-preview-pre" :class="{ loading: wecomBusy === 'preview' }">{{ wecomRenderedPreview }}</pre>
        <p v-else class="help">{{ wecomBusy === 'preview' ? '正在拉取号池与使用量快照…' : '点击「刷新实时预览」查看将要发送给企业微信的 Markdown 内容。' }}</p>
      </div>
    </section>

    <!-- 6.5 SIWC Dual-Auth Plugin Integration -->
    <section v-if="currentSection === 'siwc'" ref="panel" class="panel siwc-panel" tabindex="-1" :aria-labelledby="id('siwc')">
      <div class="panel-head">
        <div class="panel-title">
          <span class="panel-icon"><KeyRound :size="17" /></span>
          <div>
            <h3 :id="id('siwc')">SIWC 双授权联动</h3>
            <p>可选联动独立插件 <code>CPR SIWC 双授权</code>（<code>personal.cpr-siwc</code>）：在哨兵主列表直接查看 SIWC 状态并完成单号授权、验证与通道切换，底层全部透传给 SIWC 插件执行。</p>
          </div>
        </div>
        <div class="panel-actions">
          <ZButton size="small" :loading="siwcBusy === 'check'" :disabled="busy || !!siwcBusy" @click="recheckSiwcPlugin">
            <template #icon><RefreshCw :size="14" /></template>重新检测插件
          </ZButton>
        </div>
      </div>

      <div class="action-box siwc-detect-box">
        <div class="action-row siwc-detect-row">
          <div class="siwc-detect-info">
            <span class="pill dot" :class="siwcStatus?.detected ? 'tone-success' : 'tone-neutral'">
              {{ siwcStatus?.detected ? `已检测到 ${siwcStatus.pluginName || 'CPR SIWC 双授权'}${siwcStatus.version ? ' v' + siwcStatus.version : ''}` : '未检测到 CPR SIWC 双授权插件' }}
            </span>
            <span v-if="siwcStatus?.detected && siwcStatus.summary" class="help tabular">
              当前已绑定 {{ siwcStatus.summary.bound }} 个 · 已启用 SIWC 推理 {{ siwcStatus.summary.enabled }} 个 · 403 不可用 {{ siwcStatus.summary.ineligible }} 个
            </span>
            <span v-else-if="!siwcStatus?.detected" class="help">
              请先在 CPR「插件管理」安装并启用 <code>personal.cpr-siwc</code>，然后点击右上角「重新检测插件」。未安装时哨兵主页面完全不显示 SIWC 相关入口。
            </span>
          </div>
          <ZButton
            v-if="siwcStatus?.detected && !siwcStatus.hasUpstreamBinding"
            size="small"
            type="primary"
            :loading="siwcBusy === 'sync'"
            :disabled="busy || !!siwcBusy"
            @click="syncSiwcBindingFromSettings"
          >
            <template #icon><Zap :size="13" /></template>补全 upstream 绑定
          </ZButton>
        </div>

        <div class="action-row">
          <ZSwitch
            v-model="cfg.siwcIntegration"
            :disabled="busy || (!siwcStatus?.detected && !cfg.siwcIntegration)"
            label="在 CPR 哨兵中启用 SIWC 双授权联动"
          />
          <span class="help">
            默认关闭。需检测到 <code>personal.cpr-siwc</code> 运行中后才可开启；开启并保存配置后，主列表将显示每个账号的 <b>SIWC</b> 通道徽章、通道筛选器与行内授权入口。哨兵本身不存储 SIWC 密钥也不接管推理流，升级哨兵不会中断 SIWC 线上连接。
          </span>
        </div>
      </div>

      <div v-if="siwcStatus?.error" class="notice tone-danger block" role="alert">
        <CircleAlert :size="15" />
        <span>检测 SIWC 插件状态时出错：{{ siwcStatus.error }}</span>
      </div>
    </section>

    <!-- 7. Backup -->
    <section v-if="currentSection === 'backup'" ref="panel" class="panel backup" tabindex="-1" :aria-labelledby="id('backup')">
      <div class="panel-head">
        <div class="panel-title"><span class="panel-icon"><DatabaseBackup :size="17" /></span><div><h3 :id="id('backup')">配置备份</h3><p>导出已保存参数（不含 API 密钥或账号凭据），重装或迁移后导入；导入后需核对并保存才生效。</p></div></div>
        <div class="panel-actions">
          <input ref="configFile" type="file" accept=".json,application/json" aria-label="配置文件" hidden @change="importConfig">
          <ZButton :disabled="busy || importing" @click="exportConfig"><template #icon><Download :size="14" /></template>导出配置</ZButton>
          <ZButton :disabled="busy" :loading="importing" @click="configFile?.click()"><template #icon><Upload :size="14" /></template>导入配置</ZButton>
        </div>
      </div>
      <div v-if="fileNotice" class="notice tone-info block" role="status"><Info :size="15" /><span>{{ fileNotice }}</span></div>
      <div v-if="exportedJson" class="export">
        <div class="button-row">
          <ZButton :disabled="busy" @click="copyConfig"><template #icon><Copy :size="14" /></template>复制配置 JSON</ZButton>
          <ZButton variant="text" @click="exportedJson = ''">收起备份</ZButton>
        </div>
        <textarea ref="exportedField" class="control mono json" :value="exportedJson" readonly rows="8" aria-label="导出的配置JSON" spellcheck="false" />
      </div>
      <span v-else-if="!fileNotice" class="help">参数保存在宿主中，更新同一插件实例会自动沿用。</span>
    </section>
    </div>
  </form>
</template>

<style scoped>

.manual { --icon-color: #007aa6; }
/* ---------- Layout: save bar on top, source list on the left ---------- */
.settings {
  display: grid; grid-template-columns: 196px minmax(0, 1fr); gap: 16px 24px;
  align-items: start; min-width: 0; max-width: 1400px; margin: auto;
}

/* Save bar: control-layer material that follows the scroll under the toolbar. */
.savebar {
  grid-column: 1/-1; position: sticky; top: var(--sticky-top); z-index: 20;
  display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 10px 16px;
  padding: 12px 14px 12px 20px; border-radius: var(--radius-card);
  background: var(--material-raised); -webkit-backdrop-filter: var(--blur-material); backdrop-filter: var(--blur-material);
  box-shadow: var(--shadow-card);
  transition: box-shadow var(--dur-pop) var(--ease-out);
}
.savebar.floating { box-shadow: var(--shadow-raised); }
.savebar-text { flex: 1 1 260px; min-width: 0; }
.savebar h2 { font: var(--text-headline); color: var(--label); }
.savebar p { margin-top: 2px; font-size: var(--text-footnote); line-height: 1.5; }
.savebar-actions { display: flex; align-items: center; gap: 12px; margin-left: auto; }
.save-state { display: inline-flex; min-width: 7.5em; justify-content: flex-end; }
.saved { display: inline-flex; align-items: center; gap: 4px; font-size: var(--text-footnote); color: var(--label-3); }
.saved svg { color: var(--green); }

/* Source list, in the manner of a settings window sidebar. */
.section-nav { position: sticky; top: calc(var(--sticky-top) + 88px); display: grid; gap: 2px; max-height: calc(100dvh - var(--sticky-top) - 104px); overflow: auto; padding: 2px; }
.nav-group { display: grid; gap: 2px; }
.nav-group + .nav-group { margin-top: 12px; padding-top: 10px; border-top: 1px solid var(--separator); }
.nav-group h3 { margin: 0 0 4px 10px; color: var(--label-2); font-size: 13px; font-weight: 600; }
.section-nav button {
  display: flex; align-items: center; gap: 10px; min-height: 36px; padding: 6px 10px; border: none;
  background: transparent; border-radius: var(--radius-control); font-size: 14px; font-weight: 500;
  color: var(--label); cursor: pointer; white-space: nowrap; text-align: left;
  transition: background-color var(--dur-hover) var(--ease-out), color var(--dur-hover) var(--ease-out), transform var(--dur-press) var(--ease-out);
}
.section-nav .panel-icon { width: 24px; height: 24px; border-radius: 7px; box-shadow: inset 0 0 0 .5px rgb(0 0 0 / 10%); }
.section-nav button:hover { background: var(--fill-1); }
.section-nav button:active { background: var(--fill-2); transform: scale(var(--press-scale)); }
.section-nav button[aria-current],
.section-nav button[aria-current]:hover { background: var(--accent); color: var(--on-accent); font-weight: 600; }
.section-nav button[aria-current] .panel-icon { box-shadow: 0 0 0 1.5px rgb(255 255 255 / 75%); }
.section-nav button:focus-visible { outline-offset: 0; }
.section-list { min-width: 0; }
.section-list .panel { scroll-margin-top: calc(var(--sticky-top) + 96px); animation: panel-in var(--dur-spring) var(--spring-smooth); }
.section-list .panel:focus { outline: none; }
.section-list .panel:focus-visible { outline: 3px solid var(--focus-ring); outline-offset: 2px; }
@keyframes panel-in { from { opacity: 0; transform: translateY(var(--shift-sm)); } }

/* Squircle icons give each section its own colour, as in a settings window. */
.request { --icon-color: #0a7cf0; }
.rules { --icon-color: #8e5bd8; }
.probes { --icon-color: #0e9f6e; }
.actions { --icon-color: #e5484d; }
.passive { --icon-color: #087f8c; }
.passive-actions { display:flex; align-items:center; gap:14px; flex-wrap:wrap; }
.passive > .plan-line { margin: 20px 0 12px; }
@media(min-width:600px) { .passive > .grid { grid-template-columns:repeat(2,minmax(0,1fr)); } }
.passive-rules { container-type: inline-size; }
.passive-rule { display:grid; grid-template-columns:minmax(0,1.45fr) minmax(0,1.25fr) repeat(2,minmax(0,.78fr)) auto; gap:8px; align-items:end; padding:5px 0; }
.passive-rule > button { align-self:end; margin-bottom:3px; }
.passive-rule:not(:first-child) .field-label { display:none; }
.passive-rule .field { min-width:0; }
.passive-rule .field-label { font-size:12px; }
@container (max-width: 670px) {
  .passive-rule { grid-template-columns:repeat(2,minmax(0,1fr)) auto; gap:8px; padding:10px 0; border-bottom:1px solid var(--separator); }
  .passive-rule .field:nth-child(2) { grid-column:2 / -1; }
  .passive-rule:not(:first-child) .field-label { display:block; }
}
@container (max-width: 300px) {
  .passive-rule { grid-template-columns:repeat(2,minmax(0,1fr)); }
  .passive-rule .field:nth-child(2) { grid-column:1 / -1; }
  .passive-rule .field:first-child { grid-area:1 / 1 / 2 / -1; padding-right:56px; }
  .passive-rule > button { grid-area:1 / 2; justify-self:end; }
}
.rule-notes { margin-bottom:8px; }
.trigger { --icon-color: #f08a12; }
.schedule { --icon-color: #1f9d6d; }
.wecom { --icon-color: #07c160; }
.bank { --icon-color: #5b63d3; }
.backup { --icon-color: #7c8692; }
.panel-icon { background: var(--icon-color); color: white; border-radius: 8px; }

@media(max-width: 1050px) {
  .settings { grid-template-columns: minmax(0,1fr); gap: 12px; }
  .section-nav { position: static; grid-template-columns: repeat(3, minmax(0,1fr)); gap: 10px; max-height: none; overflow: visible; align-items: start; }
  .nav-group + .nav-group { margin: 0; padding: 0; border: none; }
  .nav-group { gap: 4px; }
  .section-nav button { padding: 6px 12px 6px 8px; gap: 8px; font-size: 13px; background: var(--surface); box-shadow: var(--shadow-card); }
  .section-nav button:hover { background: color-mix(in srgb, var(--label) 4%, var(--surface)); }
  .section-nav button[aria-current],
  .section-nav button[aria-current]:hover { background: var(--accent); color: var(--on-accent); }
}
@media(max-width: 600px) {
  .section-nav { gap: 6px; }
  .nav-group h3 { text-align: center; margin: 0 0 2px; }
  .section-nav button { justify-content: center; gap: 4px; padding: 6px 0; font-size: 12px; text-align: center; }
  .section-nav .panel-icon { width: 18px; height: 18px; border-radius: 5px; }
  .section-list .panel { scroll-margin-top: 120px; }
}

/* ---------- Schedule plans ---------- */
.plan-card, .plan-empty { border-radius: var(--radius-card); margin: 16px 0; padding: 16px 18px; display: grid; gap: 10px; font-size: 13px; }
.plan-card { box-shadow: inset 0 0 0 1px var(--separator); transition: box-shadow var(--dur-hover) var(--ease-out); }
.plan-card:hover { box-shadow: inset 0 0 0 1px var(--separator-strong); }
.plan-card:has(:focus-visible) { box-shadow: inset 0 0 0 1px var(--separator-strong); }
.plan-empty { justify-items: center; gap: 6px; padding: 40px 16px; background: var(--surface-fill); text-align: center; color: var(--label-3); }
.plan-empty strong { font: var(--text-headline); color: var(--label); }
.plan-toolbar { margin-bottom: 12px; display: grid; gap: 14px; }
.plan-line { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; overflow-wrap: anywhere; }
.plan-line strong { font-size: 15px; font-weight: 600; flex: auto; }
.plan-preview { margin: 18px 0; padding: 12px 14px; border-radius: var(--radius-md); background: var(--surface-fill); font-size: 13px; line-height: 1.9; overflow: auto; max-height: 260px; overflow-wrap: anywhere; }
.plan-preview summary { font-weight: 600; color: var(--label); }
.plan-preview summary:hover { color: var(--accent-text); }
.plan-preview p { margin-top: 8px; line-height: 1.6; }
.confirm-check { display: flex; align-items: center; gap: 8px; margin: 10px 0; cursor: pointer; }
.confirm-check input { width: 16px; height: 16px; margin: 0; accent-color: var(--red); }
.danger-zone { box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--red) 25%, transparent); background: color-mix(in srgb, var(--red) 4%, var(--surface)); }
/* ---------- Fields ---------- */
.grid { display: grid; grid-template-columns: minmax(0, 1fr); gap: 18px 20px; }
.span-all { grid-column: 1 / -1; }
.field-row { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 12px; }
.inline-control { display: flex; gap: 8px; min-width: 0; }
.inline-control > :first-child { flex: 1; min-width: 0; }
.help-icon { display: inline-block; margin-left: 4px; vertical-align: -2px; }
.help.detail { cursor: help; }
.field-error { display: inline-flex; align-items: center; gap: 4px; animation: field-nudge .3s var(--ease-out) 1; }
.subhead {
  margin: 24px 0 14px; padding-top: 20px; border-top: 1px solid var(--separator);
  font-size: 13px; font-weight: 600; color: var(--label);
}
.notice.block { margin-top: 16px; }
.notice.block:first-child, .panel-head + .notice.block { margin-top: 0; margin-bottom: 16px; }
.button-row { display: flex; flex-wrap: wrap; gap: 8px; }

/* Native inputs share the library text-field look: hairline, accent focus ring. */
.control {
  width: 100%; min-width: 0; height: var(--z-control-height); padding: 0 12px;
  border: 0; border-radius: var(--radius-control); outline: 0;
  background: var(--z-input-bg); color: var(--label);
  box-shadow: var(--z-input-shadow);
  font-size: var(--z-font-size); font-weight: 500;
  transition: box-shadow var(--dur-hover) var(--ease-out), background-color var(--dur-hover) var(--ease-out);
}
.control:hover:not(:focus) { box-shadow: var(--z-input-hover-shadow); }
.control:focus { box-shadow: var(--z-input-active-shadow); }
.control[aria-invalid=true] { box-shadow: inset 0 0 0 1px var(--red); }
.control[aria-invalid=true]:focus { box-shadow: var(--z-input-error-active-shadow); }
.control:disabled, .control[readonly] { background: var(--surface-fill); }
.control::placeholder { font-weight: 400; color: var(--label-3); opacity: .85; }
.control[type=number] { appearance: textfield; -moz-appearance: textfield; font-variant-numeric: tabular-nums; }
.control[type=number]::-webkit-inner-spin-button, .control[type=number]::-webkit-outer-spin-button { margin: 0; appearance: none; -webkit-appearance: none; }
textarea.control { height: auto; padding: 9px 12px; line-height: 1.6; resize: vertical; font-weight: 400; }
textarea.control.mono { font-size: 12px; }
html[data-theme='dark'] .control { color-scheme: dark; }
.switch-cell { display: flex; align-items: center; min-height: var(--z-control-height); }

/* ---------- Degraded-model chips (toggle buttons) ---------- */
.models { margin-bottom: 20px; padding: 14px 16px 16px; border-radius: var(--radius-md); background: var(--surface-fill); display: grid; gap: 12px; }
.models-head { display: flex; align-items: center; flex-wrap: wrap; gap: 6px 10px; }
.models-head .help { flex: 1 1 200px; }
.family { display: grid; grid-template-columns: 76px minmax(0, 1fr); gap: 6px 12px; align-items: start; }
.family-name { font-size: var(--text-footnote); font-weight: 600; line-height: 30px; color: var(--label-3); }
.chips { display: flex; flex-wrap: wrap; gap: 6px; }
.chip {
  display: inline-flex; align-items: center; gap: 7px; height: 30px; padding: 0 12px 0 8px;
  border-radius: var(--radius-pill); background: var(--surface); color: var(--label-2);
  box-shadow: inset 0 0 0 1px var(--separator-strong);
  font-size: var(--text-footnote); font-weight: 500; line-height: 1; white-space: nowrap;
  cursor: pointer; user-select: none;
  transition: background-color var(--dur-hover) var(--ease-out), box-shadow var(--dur-hover) var(--ease-out), color var(--dur-hover) var(--ease-out), transform var(--dur-press) var(--ease-out);
}
.chip:hover { box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--label) 32%, transparent); color: var(--label); }
.chip:active { transform: scale(var(--press-scale)); }
.chip.on { background: var(--accent-tint); color: var(--accent-text); box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 45%, transparent); font-weight: 600; }
.chip.missing { box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--orange) 60%, transparent); color: var(--orange-text); background: var(--orange-tint); }
.chip:has(input:focus-visible) { outline: 3px solid var(--focus-ring); outline-offset: 1px; }
.chip.static { padding: 0 11px; cursor: default; }
.chip.static:hover { box-shadow: inset 0 0 0 1px var(--separator-strong); color: var(--label-2); }
.chip.static:active { transform: none; }
.tick {
  display: grid; place-items: center; width: 16px; height: 16px; flex: none; border-radius: 50%;
  box-shadow: inset 0 0 0 1.5px var(--separator-strong); color: var(--on-accent);
  transition: background-color var(--dur-hover) var(--ease-out), box-shadow var(--dur-hover) var(--ease-out);
}
.tick svg { animation: tick-in var(--dur-spring) var(--spring-snappy); }
@keyframes tick-in { from { opacity: 0; transform: scale(calc(var(--pop-scale) - .27)); } }
.chip.on .tick { background: var(--accent); box-shadow: none; }
.chip.missing .tick { box-shadow: inset 0 0 0 1.5px currentColor; }
.chip.missing.on .tick { background: currentColor; }
.chip.missing.on .tick svg { color: var(--surface); }
.visually-hidden { position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; border: 0; }

/* ---------- Action options: grouped rows ---------- */
/* Scannable groups, with the control at the trailing edge of each row. */
.panel.actions { display: grid; grid-template-columns: minmax(0, 1fr); gap: 20px; }
.actions .panel-head { grid-column: 1 / -1; margin: 0; }
.action-section { min-width: 0; }
@media (min-width: 1024px) {
  .panel.actions { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .action-section:not(.span-all) { display: flex; flex-direction: column; }
  .action-section:not(.span-all) .action-box { flex: 1; display: flex; flex-direction: column; }
  .action-row { align-content: start; }
}
.action-section h4 { display: flex; align-items: center; gap: 8px; margin: 0 0 8px 4px; font-weight: 600; }
.action-section h4 svg:not(.text-danger) { color: var(--label-2); }
.action-section > .help { margin: 6px 4px 0; }
.action-box { padding-inline: 16px; border-radius: var(--radius-md); background: var(--surface-fill); }
.destinations { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 210px), 1fr)); gap: 16px; padding-block: 16px; }
.action-row { display: grid; align-items: center; gap: 4px 16px; padding: 10px 0; font-size: var(--text-control); }
.action-row + .action-row { border-top: 1px solid var(--separator); }
.action-row :deep(label) { flex-direction: row-reverse; justify-content: space-between; min-height: 32px; }
.siwc-detect-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap; }
.siwc-detect-info { display: flex; flex-direction: column; gap: 5px; min-width: 0; flex: 1; }
.siwc-detect-info .pill { align-self: flex-start; }
.action-row :deep(label > span:last-child) { white-space: normal; line-height: 1.5; }
.action-row .help { padding-right: 52px; }
.target-row { display: flex; flex-wrap: wrap; gap: 8px 16px; justify-content: space-between; }
.target-row .help { flex: 1 0 100%; padding: 0; }
@media (min-width: 1024px) {
  .target-row .help { flex: 1; order: 1; }
  .target-row :deep([role=radiogroup]) { order: 2; }
}
.target-row :deep([role=radiogroup]) { background: var(--fill-2); }
@media (pointer: coarse) { .action-row :deep(label) { min-height: 44px; } }
@media (max-width: 599px) {
  .action-box { padding-inline: 12px; }
  .action-row .help { padding: 0; }
  .target-row :deep([role=radiogroup]) { width: 100%; }
}
.rule-fold { margin-top: 16px; }
.rule-fold > summary { gap: 12px; min-height: 48px; padding: 12px 16px; background: var(--surface-fill); border-radius: var(--radius-md); }
.rule-fold > summary strong { font-weight: 600; }
.rule-fold > summary .help { margin-left: auto; text-align: right; overflow-wrap: anywhere; }
.rule-fold[open] > summary { margin-bottom: 16px; }
@media (max-width: 599px) {
  .rule-fold > summary { flex-wrap: wrap; row-gap: 2px; }
  .rule-fold > summary .help { flex-basis: 100%; margin-left: 22px; text-align: left; }
}
.rule-field { margin-bottom: 16px; }
.detection-method-field { gap: 8px; margin-bottom: 20px; }
.method-options { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
.method-option {
  display: flex; flex-direction: column; gap: 8px; padding: 14px; min-width: 0;
  border-radius: var(--radius-md); border: 1px solid var(--separator-strong); overflow-wrap: anywhere;
}
.method-option.selected { border-color: var(--accent); background: var(--accent-tint); }
.method-option .field-row { gap: 8px; min-height: 24px; font-weight: 500; }
.method-option input { margin: 0; width: 16px; height: 16px; accent-color: var(--accent); cursor: inherit; }
.method-option .pill { margin-left: auto; }
.method-option:has(input:enabled) { cursor: pointer; }
.method-option:has(input:focus-visible) { outline: 3px solid var(--focus-ring); outline-offset: 2px; }
@media (hover: hover) {
  .method-option:has(input:enabled):hover { border-color: var(--accent); box-shadow: inset 0 0 0 1px var(--accent); }
  .rule-fold > summary:hover { background: var(--fill-2); }
}
.method-option:has(input:enabled):active, .rule-fold > summary:active { background: var(--accent-tint-strong); }
.method-model { font-size: 12px; color: var(--label-2); }
.method-model b { color: var(--label); font-weight: 500; }
.fingerprint-fields { margin-bottom: 20px; }
.fingerprint-fields .field, .method-flow .field { min-width: 0; }
@media (min-width: 600px) { .rules .method-flow { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
@media (max-width: 799px) { .method-options { grid-template-columns: minmax(0, 1fr); gap: 8px; } }
.method-order { display: grid; gap: 6px; margin: 0; padding: 0; list-style: none; width: min(100%, 360px); }
.method-order li { display: grid; grid-template-columns: 1fr auto auto; align-items: center; gap: 6px; }

/* ---------- Probe bank & timeline ---------- */
.timeline-box { padding: 14px 16px; margin-bottom: 18px; border-radius: var(--radius-md); background: var(--surface-fill); }
.timeline-box .subhead { margin-top: 0; }
.quota-box { margin-top: 20px; margin-bottom: 0; }
.quota-tier-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(110px, 1fr)); gap: 10px; }
.naming-tier-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(195px, 1fr)); gap: 8px 10px; }
.naming-tier-item { display: flex; align-items: center; gap: 6px; padding: 6px 8px; border-radius: var(--radius-sm); background: var(--surface); border: 1px solid var(--separator); }
.naming-tier-name { font-size: 12px; font-weight: 500; color: var(--label-2); min-width: 52px; flex-shrink: 0; }
.naming-tier-item .nt-code { width: 42px; min-height: 28px; padding: 3px 6px; text-align: center; font-size: 12px; }
.naming-tier-item .nt-label { flex: 1; min-width: 0; min-height: 28px; padding: 3px 7px; font-size: 12px; }
.naming-preview { display: flex; flex-wrap: wrap; gap: 8px 18px; font-size: 12px; color: var(--label-2); padding-top: 4px; }
.naming-preview b { color: var(--label); font-weight: 600; }
.probe-list { display: flex; flex-direction: column; gap: 12px; }
.probe-card {
  display: flex; flex-direction: column; gap: 12px; padding: 14px 16px;
  border-radius: var(--radius-md); border: 1px solid var(--separator-strong); background: var(--surface);
}
.probe-card.disabled { opacity: 0.72; }
.probe-card-head { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
.probe-id { font-size: 11.5px; color: var(--label-3); }
.probe-card-actions { margin-left: auto; display: inline-flex; align-items: center; gap: 4px; }
.wecom-stats { grid-template-columns: repeat(auto-fit, minmax(170px, 1fr)); margin-bottom: 16px; }
.subhead-row { display: flex; align-items: center; justify-content: space-between; gap: 10px; margin-top: 18px; margin-bottom: 8px; }
.subhead-row .subhead { margin: 0; }
.subhead-tag { font-weight: 500; color: var(--label-3); }
.wecom-slots { display: flex; flex-direction: column; gap: 10px; margin-top: 12px; }
.wecom-slot { padding: 12px 14px; border-radius: var(--radius-md); background: var(--surface-fill); border: 1px solid var(--separator); display: flex; flex-direction: column; gap: 10px; transition: border-color 0.14s ease; }
.wecom-slot.active { border-color: rgba(37, 99, 235, 0.45); }
.wecom-slot.disabled { opacity: 0.72; }
.wecom-slot-head { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
.wecom-slot-name { flex: 1 1 180px; min-width: 140px; }
.wecom-slot-actions { margin-left: auto; display: inline-flex; align-items: center; gap: 6px; }
.wecom-slot-grid { margin-top: 0; }
.wecom-custom-box { margin-top: 14px; padding: 12px 14px; border-radius: var(--radius-md); background: var(--surface-fill); border: 1px solid var(--separator); display: flex; flex-direction: column; gap: 8px; }
.wecom-tpl-bar { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 8px; }
.wecom-tpl-tabs { display: inline-flex; padding: 2px; border-radius: 8px; background: var(--surface); border: 1px solid var(--separator-strong); gap: 2px; }
.wecom-tpl-tab { display: inline-flex; align-items: center; gap: 5px; height: 26px; padding: 0 10px; border: none; border-radius: 6px; background: transparent; color: var(--label-2); font-size: 12px; font-weight: 500; cursor: pointer; }
.wecom-tpl-tab:hover { color: var(--label); }
.wecom-tpl-tab.active { background: var(--accent-tint); color: var(--accent-text); font-weight: 600; }
.wecom-mod-dot { width: 6px; height: 6px; border-radius: 50%; background: var(--accent); }
.wecom-tpl-actions { display: inline-flex; align-items: center; gap: 6px; flex-wrap: wrap; }
.wecom-copy-ok { margin: 0; font-size: 12px; color: var(--green-text); font-weight: 500; }
.wecom-vars { display: flex; flex-wrap: wrap; gap: 5px; }
.wecom-var-chip {
  height: 24px; padding: 0 8px; border-radius: 6px; border: 1px solid var(--separator-strong);
  background: var(--surface); color: var(--label-2); font-size: 11.5px; cursor: pointer;
}
.wecom-var-chip:hover { border-color: var(--accent); color: var(--accent-text); background: var(--accent-tint); }
.wecom-preview-box { padding: 12px 14px; border-radius: var(--radius-md); background: var(--surface-fill); display: flex; flex-direction: column; gap: 10px; }
.wecom-preview-box .field-row { justify-content: space-between; }
.wecom-preview-pre { margin: 0; padding: 12px; border-radius: 8px; background: var(--surface); border: 1px solid var(--separator); font-family: var(--font-mono); font-size: 12px; line-height: 1.65; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--label); transition: opacity 0.14s ease; }
.wecom-preview-pre.loading { opacity: 0.55; }

/* ---------- Trigger status ---------- */
.stats { display: grid; gap: 6px; padding: 10px 14px; border-radius: var(--radius-md); background: var(--surface-fill); font-size: var(--text-footnote); }
.stats > div { display: grid; grid-template-columns: 64px minmax(0, 1fr); gap: 10px; align-items: baseline; }
.stats dt { color: var(--label-3); }
.stats dd { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--label); }

/* ---------- Fingerprint bank ---------- */
.source { user-select: all; overflow-wrap: anywhere; }
.meta-grid {
  display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 1px; overflow: hidden;
  border-radius: var(--radius-md); background: var(--separator); box-shadow: 0 0 0 1px var(--separator);
}
.meta-item { display: flex; flex-direction: column; gap: 3px; min-width: 0; padding: 10px 14px; background: var(--surface); }
.meta-item dt { font-size: var(--text-footnote); color: var(--label-3); }
.meta-item dd { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 13px; color: var(--label); }
.meta-item dd.mono { font-size: 12px; user-select: all; }
.update {
  display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 12px 16px;
  margin-top: 16px; padding: 12px 16px; border-radius: var(--radius-md);
  background: var(--accent-tint); color: var(--accent-text);
  animation: panel-in var(--dur-spring) var(--spring-smooth);
}
.update-text { display: flex; flex-direction: column; gap: 2px; min-width: 0; font-size: var(--text-footnote); line-height: 1.6; overflow-wrap: anywhere; }
.update-text b { font-size: 13px; font-weight: 600; }
.bank-row { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 10px 20px; margin-top: 16px; }
.link-toggle {
  display: inline-flex; align-items: center; gap: 4px; padding: 4px 2px; border: 0; border-radius: var(--radius-sm); background: none; cursor: pointer;
  font-size: var(--text-footnote); font-weight: 500; color: var(--accent-text);
}
.link-toggle:hover { text-decoration: underline; text-underline-offset: 3px; }
.link-toggle svg { transition: transform var(--dur-spring) var(--spring-snappy); }
.link-toggle .flipped { transform: rotate(180deg); }
.model-list { margin-top: 12px; padding: 12px; border-radius: var(--radius-md); background: var(--surface-fill); animation: panel-in var(--dur-pop) var(--ease-out); }

/* ---------- Backup ---------- */
.export { display: grid; gap: 10px; margin-top: 16px; animation: panel-in var(--dur-spring) var(--spring-smooth); }
.json { min-height: 160px; }

@media (prefers-reduced-motion: reduce) { .tick svg { animation: none; } }
@media (min-width: 600px) { .grid { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
@media (min-width: 1200px) { .grid, .meta-grid { grid-template-columns: repeat(3, minmax(0, 1fr)); } }
@media (max-width: 599px) {
  .savebar { padding: 10px 12px 10px 14px; border-radius: var(--radius-md); }
  .savebar p { display: none; }
  .savebar-text { flex-basis: auto; }
  .savebar-actions { gap: 8px; }
  .save-state { min-width: 0; }
  .family { grid-template-columns: minmax(0, 1fr); }
  .family-name { line-height: 1.5; }
  .models { padding: 12px; }
}
</style>
