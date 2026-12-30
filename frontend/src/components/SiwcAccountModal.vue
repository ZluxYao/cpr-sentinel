<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ZButton } from '@codex-proxy/ui/button'
import { ZCheckbox } from '@codex-proxy/ui/checkbox'
import { ZInput } from '@codex-proxy/ui/input'
import { ZSwitch } from '@codex-proxy/ui/switch'
import {
  CheckCircle2,
  CircleAlert,
  Copy,
  ExternalLink,
  KeyRound,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Trash2,
  Zap,
} from '@lucide/vue'
import ViewportDialog from './ViewportDialog.vue'
import { api, date } from '../api'
import { copyText, selectElementText } from '../clipboard'
import type { Account, SiwcBeginResult, SiwcSlotView, SiwcStatus } from '../types'

const open = defineModel<boolean>({ required: true })
const props = defineProps<{
  account: Account | null
  siwcStatus: SiwcStatus | null
}>()
const emit = defineEmits<{
  updated: [patch?: { accountId: string; slot: SiwcSlotView | null }]
  notice: [message: string]
}>()

const busy = ref('')
const localError = ref('')
const localInfo = ref('')
const reauthMode = ref(false)
const forceNew = ref(false)
const agentName = ref('')
const session = ref<SiwcBeginResult | null>(null)
const callbackUrl = ref('')
const autoVerifyAndEnable = ref(true)
const copiedUrl = ref(false)
const confirmUnbind = ref(false)

const slot = computed<SiwcSlotView | null>(() => {
  if (!props.account || !props.siwcStatus) return null
  return props.siwcStatus.slots[props.account.id] ?? null
})

const isSiwcOn = computed(() => Boolean(slot.value?.enabled && slot.value.eligibility !== 'ineligible'))
const showAuthFlow = computed(() => !slot.value || reauthMode.value)

watch([open, () => props.account?.id], () => {
  localError.value = ''
  localInfo.value = ''
  reauthMode.value = false
  forceNew.value = false
  agentName.value = slot.value?.agentName || ''
  session.value = null
  callbackUrl.value = ''
  autoVerifyAndEnable.value = true
  copiedUrl.value = false
  confirmUnbind.value = false
})

function formatRemaining(expiresAtMs: number): string {
  const diff = expiresAtMs - Date.now()
  if (diff <= 0) return '已过期'
  const mins = Math.ceil(diff / 60_000)
  if (mins < 60) return `${mins}m 后过期`
  const hours = Math.floor(mins / 60)
  const remM = mins % 60
  if (hours < 24) return remM ? `${hours}h${remM}m 后过期` : `${hours}h 后过期`
  const days = Math.floor(hours / 24)
  const remH = hours % 24
  return remH ? `${days}天${remH}h 后过期` : `${days}天 后过期`
}

function eligibilityBadge(s: SiwcSlotView): { text: string; tone: string } {
  if (s.eligibility === 'verified') return { text: '资格已通过', tone: 'tone-success' }
  if (s.eligibility === 'ineligible') return { text: '403 不可用', tone: 'tone-danger' }
  return { text: '待验证资格', tone: 'tone-warning' }
}

async function generateUrl() {
  if (!props.account) return
  localError.value = ''
  localInfo.value = ''
  busy.value = 'begin'
  try {
    session.value = await api.siwcBegin({
      accountId: props.account.id,
      agentName: agentName.value.trim() || undefined,
      forceNew: forceNew.value,
    })
  } catch (e) {
    localError.value = (e as Error).message
  } finally {
    busy.value = ''
  }
}

async function copyUrl() {
  if (!session.value?.authorizeUrl) return
  const ok = await copyText(session.value.authorizeUrl)
  if (ok) {
    localError.value = ''
    copiedUrl.value = true
    setTimeout(() => { copiedUrl.value = false }, 2000)
  } else {
    localError.value = '浏览器限制了自动复制，请点击上方链接框一键全选后按 Ctrl+C / ⌘C 复制。'
  }
}

function openAuthTab() {
  if (!session.value?.authorizeUrl) return
  window.open(session.value.authorizeUrl, '_blank', 'noopener,noreferrer')
}

async function submitCallback() {
  if (!session.value || !props.account) return
  const cb = callbackUrl.value.trim()
  if (!cb) {
    localError.value = '请粘贴浏览器回跳后的完整回调 URL（以 http://127.0.0.1:1455/auth/callback? 开头）。'
    return
  }
  localError.value = ''
  localInfo.value = ''
  busy.value = 'complete'
  try {
    const res = await api.siwcComplete({
      sessionId: session.value.sessionId,
      callbackUrl: cb,
      autoVerify: autoVerifyAndEnable.value,
      autoEnable: autoVerifyAndEnable.value,
    })
    session.value = null
    callbackUrl.value = ''
    reauthMode.value = false
    const finalSlot = res.toggleResult?.slot ?? res.verifyResult?.slot ?? res.slot
    emit('updated', { accountId: props.account.id, slot: finalSlot })
    const label = props.account.email || props.account.name
    if (!autoVerifyAndEnable.value) {
      localInfo.value = '已完成 SIWC 凭据绑定（默认未开启），请点击「验证资格」确认非 403 后再切换通道。'
      emit('notice', `${label} 已完成 SIWC 绑定，等待验证资格。`)
    } else if (res.verifyError) {
      localError.value = `凭据已保存，但自动验证资格失败：${res.verifyError}`
    } else if (res.verifyResult?.eligibility === 'verified') {
      if (res.toggleError) {
        localError.value = `资格验证已通过，但自动开启 SIWC 通道失败：${res.toggleError}`
      } else {
        const msg = `${label} SIWC 绑定成功，资格验证通过并已开启 SIWC 推理通道。`
        localInfo.value = msg
        emit('notice', msg)
      }
    } else {
      localError.value = `凭据已保存，但 OpenAI 拒绝了 SIWC 资格（已保持原生 OA）：${res.verifyResult?.message || '403 不可用'}`
    }
  } catch (e) {
    localError.value = (e as Error).message
  } finally {
    busy.value = ''
  }
}

async function runVerify() {
  if (!props.account) return
  localError.value = ''
  localInfo.value = ''
  busy.value = 'verify'
  try {
    const res = await api.siwcVerify(props.account.id)
    emit('updated', { accountId: props.account.id, slot: res.result.slot })
    if (res.result.eligibility === 'verified') {
      localInfo.value = res.result.message
      emit('notice', `${props.account.email || props.account.name}：${res.result.message}`)
    } else {
      localError.value = res.result.message
    }
  } catch (e) {
    localError.value = (e as Error).message
  } finally {
    busy.value = ''
  }
}

async function runToggle(nextEnabled: boolean) {
  if (!props.account) return
  localError.value = ''
  localInfo.value = ''
  busy.value = 'toggle'
  try {
    const res = await api.siwcToggle(props.account.id, nextEnabled)
    emit('updated', { accountId: props.account.id, slot: res.slot })
    const label = props.account.email || props.account.name
    const msg = res.syncError
      ? `已${nextEnabled ? '开启' : '关闭'} ${label} 的 SIWC 通道，但同步适配器失败：${res.syncError}`
      : `已${nextEnabled ? '开启' : '关闭'} ${label} 的 SIWC 通道${res.adapterSynced ? '（已热更新生效）' : ''}。`
    localInfo.value = msg
    emit('notice', msg)
  } catch (e) {
    localError.value = (e as Error).message
  } finally {
    busy.value = ''
  }
}

async function runRefresh() {
  if (!props.account) return
  localError.value = ''
  localInfo.value = ''
  busy.value = 'refresh'
  try {
    const res = await api.siwcRefresh(props.account.id)
    emit('updated', { accountId: props.account.id, slot: res.slot })
    localInfo.value = '已刷新该账号的 SIWC 访问令牌。'
  } catch (e) {
    localError.value = (e as Error).message
  } finally {
    busy.value = ''
  }
}

async function runUnbind() {
  if (!props.account) return
  localError.value = ''
  localInfo.value = ''
  busy.value = 'unbind'
  try {
    await api.siwcUnbind(props.account.id)
    confirmUnbind.value = false
    emit('updated', { accountId: props.account.id, slot: null })
    const label = props.account.email || props.account.name
    const msg = `已解绑 ${label} 的 SIWC 凭据（CPR 原生 Codex OA 账号完整保留）。`
    localInfo.value = msg
    emit('notice', msg)
  } catch (e) {
    localError.value = (e as Error).message
  } finally {
    busy.value = ''
  }
}

async function runSync() {
  localError.value = ''
  localInfo.value = ''
  busy.value = 'sync'
  try {
    const res = await api.siwcSync()
    emit('updated')
    localInfo.value = `已补全并同步 SIWC 上游适配器绑定（当前接管 ${res.enabledAccountIds.length} 个账号，配置版本 r${res.configRevision}）。`
  } catch (e) {
    localError.value = (e as Error).message
  } finally {
    busy.value = ''
  }
}
</script>

<template>
  <ViewportDialog
    v-model="open"
    :title="account ? `SIWC 双授权 · ${account.email || account.name}` : 'SIWC 双授权'"
    width="39rem"
    :close-on-click-modal="!busy"
  >
    <div v-if="account" class="siwc-dlg">
      <div class="siwc-acct-bar">
        <div class="siwc-acct-meta">
          <b>{{ account.email || account.name }}</b>
          <span class="siwc-acct-sub">
            出口代理：{{ account.outboundProxyName || '直连出口' }} · 由 <code>cpr-siwc</code>{{ siwcStatus?.version ? ` v${siwcStatus.version}` : '' }} 独立托管加密凭据
          </span>
        </div>
        <span v-if="slot" class="pill" :class="eligibilityBadge(slot).tone">{{ eligibilityBadge(slot).text }}</span>
        <span v-else class="pill">未绑定</span>
      </div>

      <div v-if="siwcStatus && !siwcStatus.hasUpstreamBinding" class="notice tone-warning" role="status">
        <ShieldAlert :size="15" />
        <span><code>cpr-siwc</code> 尚未添加 <b>upstream</b> 能力绑定，开启通道前请先一键补全。</span>
        <ZButton size="small" type="primary" :loading="busy === 'sync'" :disabled="!!busy" @click="runSync">
          <template #icon><Zap :size="13" /></template>补全绑定
        </ZButton>
      </div>

      <div v-if="!account.enabled" class="notice tone-warning" role="status">
        <CircleAlert :size="15" />
        <span>该账号在 CPR 中处于停用状态，宿主不允许借用停用账号的代理发起 SIWC 请求，请先启用该账号。</span>
      </div>

      <div v-if="localInfo" class="notice tone-success" role="status">
        <CheckCircle2 :size="15" />
        <span>{{ localInfo }}</span>
      </div>
      <div v-if="localError" class="notice tone-danger" role="alert">
        <CircleAlert :size="15" />
        <span>{{ localError }}</span>
      </div>

      <!-- Bound Overview -->
      <template v-if="slot && !reauthMode">
        <div class="siwc-switch-card">
          <div class="siwc-switch-text">
            <b>推理通道：{{ isSiwcOn ? 'SIWC 推理中（api.openai.com/v1）' : '原生 Codex OA' }}</b>
            <span>
              {{ slot.eligibility === 'verified'
                ? '资格已通过，可随时在 SIWC 与原生 OA 之间无损切换；OA 额度与套餐继续正常同步。'
                : slot.eligibility === 'ineligible'
                  ? '该号被 OpenAI 拒绝订阅共享（403），已自动保持原生 OA 通道。'
                  : '请先点击下方「验证资格」确认非 403 后再开启 SIWC 通道。' }}
            </span>
          </div>
          <ZSwitch
            :model-value="isSiwcOn"
            :disabled="slot.eligibility !== 'verified' || !!busy"
            aria-label="切换该账号的 SIWC 推理通道"
            @update:model-value="runToggle(Boolean($event))"
          />
        </div>

        <div class="siwc-kv-grid">
          <div class="siwc-kv"><span>应用标识</span><b>{{ slot.agentName }}</b></div>
          <div class="siwc-kv"><span>client_id</span><b class="mono">{{ slot.clientIdPrefix }}…</b></div>
          <div class="siwc-kv"><span>令牌有效期</span><b>{{ formatRemaining(slot.expiresAtMs) }}</b></div>
          <div class="siwc-kv"><span>最近验证</span><b>{{ date(slot.checkedAtMs) }}</b></div>
        </div>

        <div v-if="slot.eligibilityError" class="siwc-err-box">资格异常：{{ slot.eligibilityError }}</div>
        <div v-else-if="slot.lastRefreshError" class="siwc-err-box">刷新报错：{{ slot.lastRefreshError }}</div>

        <div class="siwc-btn-row">
          <ZButton type="primary" size="small" :loading="busy === 'verify'" :disabled="!!busy || !account.enabled" @click="runVerify">
            <template #icon><ShieldCheck :size="14" /></template>验证资格
          </ZButton>
          <ZButton size="small" :loading="busy === 'refresh'" :disabled="!!busy || !account.enabled" @click="runRefresh">
            <template #icon><RefreshCw :size="14" /></template>刷 SIWC 令牌
          </ZButton>
          <ZButton size="small" :disabled="!!busy" @click="reauthMode = true; session = null; callbackUrl = ''">
            <template #icon><KeyRound :size="14" /></template>重新授权
          </ZButton>
          <ZButton v-if="!confirmUnbind" size="small" type="danger" variant="plain" :disabled="!!busy" @click="confirmUnbind = true">
            <template #icon><Trash2 :size="14" /></template>解绑 SIWC
          </ZButton>
          <template v-else>
            <ZButton size="small" type="danger" :loading="busy === 'unbind'" :disabled="!!busy" @click="runUnbind">确认解绑（保留 OA）</ZButton>
            <ZButton size="small" :disabled="!!busy" @click="confirmUnbind = false">取消</ZButton>
          </template>
        </div>
      </template>

      <!-- Bind / Reauth 2-step flow -->
      <template v-if="showAuthFlow">
        <div class="siwc-step">
          <div class="siwc-step-head">
            <b>第 1 步：生成 OpenAI SIWC 授权链接</b>
            <div class="siwc-step-head-actions">
              <ZButton v-if="slot" size="small" :disabled="!!busy" @click="forceNew = !forceNew; session = null">
                {{ forceNew ? '复用原 client_id' : '强制注册新 client_id' }}
              </ZButton>
              <ZButton v-if="slot && reauthMode" size="small" variant="text" :disabled="!!busy" @click="reauthMode = false; session = null">
                返回状态
              </ZButton>
            </div>
          </div>
          <div v-if="!slot || forceNew" class="siwc-field">
            <label>应用标识（agent_name_hint，留空用默认）</label>
            <ZInput v-model="agentName" placeholder="如：CPR-SIWC" maxlength="64" />
          </div>
          <div>
            <ZButton type="primary" size="small" :loading="busy === 'begin'" :disabled="!!busy" @click="generateUrl">
              {{ session ? '重新生成链接' : '生成授权链接' }}
            </ZButton>
          </div>
          <template v-if="session">
            <div class="siwc-url-box" title="点击一键全选链接" @click="selectElementText">{{ session.authorizeUrl }}</div>
            <div class="siwc-btn-row">
              <ZButton size="small" @click="copyUrl">
                <template #icon><Copy :size="13" /></template>{{ copiedUrl ? '已复制' : '复制链接' }}
              </ZButton>
              <ZButton size="small" @click="openAuthTab">
                <template #icon><ExternalLink :size="13" /></template>新窗口打开登录
              </ZButton>
              <span class="siwc-hint">{{ session.isReauth ? '复用原 client_id + id_token_hint' : '首次动态注册' }}</span>
            </div>
          </template>
        </div>

        <div v-if="session" class="siwc-step">
          <div class="siwc-step-head"><b>第 2 步：粘贴完整回调 URL</b></div>
          <p class="siwc-hint">
            完成 ChatGPT 授权后浏览器会跳转到 <code>http://127.0.0.1:1455/auth/callback?code=...&amp;state=...</code>（页面无法访问属正常），直接复制地址栏完整 URL 粘贴到下方：
          </p>
          <textarea
            v-model="callbackUrl"
            class="siwc-textarea"
            placeholder="http://127.0.0.1:1455/auth/callback?code=...&state=...&client_id=..."
            aria-label="SIWC 回调 URL"
          />
          <ZCheckbox
            v-model="autoVerifyAndEnable"
            label="保存后自动验证资格，验证通过自动开启 SIWC 通道（403 自动拦住保持原生 OA）"
          />
        </div>
      </template>
    </div>

    <template #footer>
      <div class="siwc-footer">
        <ZButton :disabled="!!busy" @click="open = false">关闭</ZButton>
        <ZButton
          v-if="showAuthFlow && session"
          type="primary"
          :loading="busy === 'complete'"
          :disabled="!callbackUrl.trim() || !!busy || !account?.enabled"
          @click="submitCallback"
        >
          {{ autoVerifyAndEnable ? '兑换保存并验证开启' : '兑换并加密保存' }}
        </ZButton>
      </div>
    </template>
  </ViewportDialog>
</template>

<style scoped>
.siwc-dlg { display: flex; flex-direction: column; gap: 12px; }
.siwc-acct-bar {
  display: flex; align-items: center; justify-content: space-between; gap: 10px;
  padding: 10px 12px; border-radius: var(--radius-md); background: var(--surface-fill);
  border: 1px solid var(--separator);
}
.siwc-acct-meta { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.siwc-acct-meta b { font-size: 13.5px; color: var(--label); word-break: break-all; }
.siwc-acct-sub { font-size: 12px; color: var(--label-3); }
.siwc-switch-card {
  display: flex; align-items: center; justify-content: space-between; gap: 12px;
  padding: 12px 14px; border-radius: var(--radius-md); background: var(--surface-fill);
  border: 1px solid var(--separator);
}
.siwc-switch-text { display: flex; flex-direction: column; gap: 3px; }
.siwc-switch-text b { font-size: 13px; color: var(--label); }
.siwc-switch-text span { font-size: 12px; color: var(--label-3); line-height: 1.45; }
.siwc-kv-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
.siwc-kv {
  display: flex; flex-direction: column; gap: 2px; padding: 8px 10px;
  border-radius: var(--radius-sm); background: var(--surface-fill); border: 1px solid var(--separator);
}
.siwc-kv span { font-size: 11.5px; color: var(--label-3); }
.siwc-kv b { font-size: 12.5px; color: var(--label); font-variant-numeric: tabular-nums; }
.siwc-err-box {
  padding: 8px 10px; border-radius: var(--radius-sm); font-size: 12px; line-height: 1.45;
  color: var(--red-text); background: color-mix(in srgb, var(--red) 10%, var(--surface));
  border: 1px solid color-mix(in srgb, var(--red) 30%, transparent); word-break: break-word;
}
.siwc-btn-row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.siwc-step {
  display: flex; flex-direction: column; gap: 8px; padding: 12px;
  border-radius: var(--radius-md); background: var(--surface-fill); border: 1px solid var(--separator);
}
.siwc-step-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; flex-wrap: wrap; }
.siwc-step-head b { font-size: 13px; color: var(--label); }
.siwc-step-head-actions { display: inline-flex; align-items: center; gap: 6px; }
.siwc-field { display: flex; flex-direction: column; gap: 5px; }
.siwc-field label { font-size: 12px; font-weight: 500; color: var(--label-2); }
.siwc-url-box {
  padding: 8px 10px; border-radius: var(--radius-sm); background: var(--surface);
  border: 1px solid var(--separator-strong); font-family: var(--font-mono); font-size: 11.5px;
  color: var(--label-2); word-break: break-all; max-height: 82px; overflow-y: auto;
}
.siwc-textarea {
  width: 100%; min-height: 74px; padding: 8px 10px; border-radius: var(--radius-sm);
  border: 1px solid var(--separator-strong); background: var(--surface); color: var(--label);
  font-family: var(--font-mono); font-size: 12px; line-height: 1.45; resize: vertical;
  box-sizing: border-box; outline: none;
}
.siwc-textarea:focus { border-color: var(--accent); box-shadow: 0 0 0 3px var(--focus-ring); }
.siwc-hint { margin: 0; font-size: 12px; color: var(--label-3); line-height: 1.45; }
.siwc-footer { display: flex; justify-content: flex-end; gap: 8px; width: 100%; }
</style>
