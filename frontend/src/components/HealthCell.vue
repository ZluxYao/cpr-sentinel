<script setup lang="ts">
import { computed } from 'vue'
import { ChevronRight } from '@lucide/vue'
import { date } from '../api'
import { hideProbeTooltip, showProbeTooltip } from '../probeTooltip'
import type { AccountHealthView, ProbeBar } from '../types'

const props = defineProps<{
  health: AccountHealthView
  provider: string
  now: number
  observeHours?: number
  minPassRounds?: number
}>()
const emit = defineEmits<{ openTimeline: [barRef?: { seriesKey: string; barIndex: number }] }>()

function formatDuration(since: number | null | undefined, now: number): string {
  if (!since || now <= since) return '刚刚'
  const minutes = Math.floor((now - since) / 60000)
  if (minutes < 60) return `${Math.max(1, minutes)}分钟`
  const hours = Math.floor(minutes / 60)
  if (hours < 48) return `${hours}小时`
  const days = Math.floor(hours / 24)
  const remHours = hours % 24
  return remHours ? `${days}天${remHours}小时` : `${days}天`
}

const recovering = computed(() => props.health.recovery?.phase === 'recovering')
const recoveryProgress = computed(() => {
  const rec = props.health.recovery
  if (!rec || rec.phase !== 'recovering') return ''
  const targetH = props.observeHours ?? 24
  const elapsed = formatDuration(rec.enteredAt, props.now)
  const blips = rec.errorBlips > 0 ? ` · 容错${rec.errorBlips}` : ''
  return `观察 ${elapsed}/${targetH}h${blips}`
})

const headline = computed(() => {
  const h = props.health
  if (recovering.value) return { text: '复活观察中', cls: 'tone-info' }
  if (h.currentState === 'degraded') return { text: '已降智', cls: 'tone-danger' }
  if (h.recovery?.phase === 'degraded') return { text: '已移入隔离', cls: 'tone-danger' }
  if (h.pending?.state === 'degraded') {
    return { text: `偶发观察 (${h.pending.count}/${h.pending.need})`, cls: 'tone-warning' }
  }
  if (h.currentState === 'unknown') return { text: '尚未检测', cls: 'tone-muted' }
  if (h.suiteTotal && h.suitePassed != null && h.suitePassed < h.suiteTotal) {
    return { text: '部分异常', cls: 'tone-warning' }
  }
  return { text: '全部正常', cls: 'tone-success' }
})

const subline = computed(() => {
  const h = props.health
  const parts: string[] = []
  if (h.suiteTotal) {
    parts.push(`正常 ${h.suitePassed ?? 0}/${h.suiteTotal} 套`)
  }
  if (props.provider) {
    parts.push(props.provider === 'openai' ? 'OpenAI' : props.provider)
  }
  return parts.join(' · ')
})

const stateDurationText = computed(() => {
  const h = props.health
  if (!h.stateSince) return '—'
  const label = h.currentState === 'degraded' ? '降智' : '正常'
  return `${label} ${formatDuration(h.stateSince, props.now)}`
})

const streakText = computed(() => {
  const h = props.health
  if (h.currentState !== 'normal' || !h.streakSince) return '—'
  return `${formatDuration(h.streakSince, props.now)}+`
})

const streakTitle = computed(() => {
  const h = props.health
  if (!h.streakSince) return undefined
  const base = `起始于 ${date(h.streakSince)}`
  return h.blips > 0 ? `${base}（已容错忽略 ${h.blips} 次偶发异常）` : base
})

function onBarEnter(e: Event, seriesName: string, bar: ProbeBar, roundIndex: number, totalRounds: number) {
  showProbeTooltip(e.currentTarget as HTMLElement | null, seriesName, bar, roundIndex, totalRounds)
}
function onBarFocus(e: Event, seriesName: string, bar: ProbeBar, roundIndex: number, totalRounds: number) {
  const el = e.currentTarget as HTMLElement | null
  if (el?.matches(':focus-visible')) {
    showProbeTooltip(el, seriesName, bar, roundIndex, totalRounds)
  }
}
function onBarClick(seriesKey: string, barIndex: number) {
  hideProbeTooltip()
  emit('openTimeline', { seriesKey, barIndex })
}
</script>

<template>
  <div class="health-cell">
    <button type="button" class="hc-trigger" title="点击展开完整健康生命线" @click="emit('openTimeline')">
      <div class="hc-head">
        <strong class="hc-title" :class="headline.cls">{{ headline.text }}</strong>
        <span v-if="subline" class="hc-sub">{{ subline }}</span>
        <ChevronRight :size="13" class="hc-chevron" aria-hidden="true" />
      </div>
      <div v-if="recoveryProgress" class="hc-recovery tabular">{{ recoveryProgress }}</div>
      <dl v-if="health.currentState !== 'unknown'" class="hc-metrics">
        <div>
          <dt>状态时长</dt>
          <dd class="tabular" :class="health.currentState === 'degraded' ? 'tone-danger' : 'tone-success'">{{ stateDurationText }}</dd>
        </div>
        <div v-if="health.currentState === 'normal'">
          <dt>连续正常</dt>
          <dd class="tabular tone-success" :title="streakTitle">
            {{ streakText }}
            <span v-if="health.blips > 0" class="hc-blip" :title="streakTitle">容错{{ health.blips }}</span>
          </dd>
        </div>
      </dl>
    </button>
    <div v-if="health.bars.length" class="hc-bars">
      <div v-for="series in health.bars" :key="series.key" class="hc-bar-row">
        <span class="hc-bar-label" :title="series.name">{{ series.name }}</span>
        <span class="hc-strip" :aria-label="`${series.name} 最近 ${series.items.length} 次结果（左新右旧）`">
          <button
            v-for="(bar, revIdx) in [...series.items].reverse()"
            :key="`${series.key}-${series.items.length - 1 - revIdx}-${bar.at}`"
            type="button"
            class="hc-pill"
            :class="`is-${bar.outcome}`"
            :aria-label="`${series.name} 第 ${series.items.length - revIdx} 轮详情`"
            @mouseenter="onBarEnter($event, series.name, bar, series.items.length - 1 - revIdx, series.items.length)"
            @focus="onBarFocus($event, series.name, bar, series.items.length - 1 - revIdx, series.items.length)"
            @mouseleave="hideProbeTooltip"
            @blur="hideProbeTooltip"
            @click.stop="onBarClick(series.key, series.items.length - 1 - revIdx)"
          />
        </span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.health-cell {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
  max-width: 100%;
  line-height: 1.3;
}
.hc-trigger {
  display: flex;
  flex-direction: column;
  gap: 4px;
  width: 100%;
  padding: 2px 4px;
  margin: -2px -4px;
  border: 0;
  border-radius: 6px;
  background: transparent;
  text-align: left;
  font: inherit;
  color: inherit;
  cursor: pointer;
  transition: background-color 0.14s ease;
}
.hc-trigger:hover {
  background: var(--fill-1, rgba(120, 120, 128, 0.08));
}
.hc-chevron {
  margin-left: auto;
  color: var(--label-3, #94a3b8);
  opacity: 0.65;
  transition: transform 0.14s ease, opacity 0.14s ease;
}
.hc-trigger:hover .hc-chevron {
  opacity: 1;
  transform: translateX(2px);
}
.hc-head {
  display: flex;
  align-items: baseline;
  gap: 6px;
  flex-wrap: wrap;
}
.hc-title {
  font-size: 13px;
  font-weight: 600;
}
.hc-title.tone-success, .hc-metrics dd.tone-success { color: var(--green-text); }
.hc-title.tone-danger, .hc-metrics dd.tone-danger { color: var(--red-text); }
.hc-title.tone-warning { color: var(--orange-text); }
.hc-title.tone-info { color: var(--info-text); }
.hc-title.tone-muted { color: var(--label-3); font-weight: 500; }
.hc-recovery {
  font-size: 11px;
  font-weight: 500;
  color: var(--info-text);
  background: color-mix(in srgb, var(--info-text) 14%, transparent);
  padding: 2px 7px;
  border-radius: 6px;
  width: fit-content;
  max-width: 100%;
  white-space: normal;
  overflow-wrap: anywhere;
}
.hc-sub {
  font-size: 11.5px;
  color: var(--label-3);
}
.hc-metrics {
  display: flex;
  flex-direction: column;
  gap: 2px;
  margin: 0;
  font-size: 12px;
}
.hc-metrics > div {
  display: flex;
  align-items: center;
  gap: 8px;
}
.hc-metrics dt {
  width: 52px;
  flex-shrink: 0;
  color: var(--label-3);
  font-weight: 400;
}
.hc-metrics dd {
  margin: 0;
  font-weight: 600;
  display: inline-flex;
  align-items: center;
  gap: 5px;
}
.hc-blip {
  font-size: 10.5px;
  font-weight: 500;
  color: var(--label-2);
  background: var(--fill-2);
  padding: 0 5px;
  border-radius: 999px;
}
.hc-bars {
  display: flex;
  flex-direction: column;
  gap: 3px;
  margin-top: 2px;
  max-width: 100%;
}
.hc-bar-row {
  display: flex;
  align-items: center;
  gap: 8px;
  max-width: 100%;
}
.hc-bar-label {
  width: 52px;
  flex-shrink: 0;
  font-size: 11.5px;
  color: var(--label-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.hc-strip {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  flex-wrap: nowrap;
  min-width: 0;
}
.hc-pill {
  display: inline-block;
  width: 3px;
  height: 13px;
  padding: 0;
  border: 0;
  border-radius: 1.5px;
  flex-shrink: 0;
  cursor: pointer;
  transition: transform 0.12s ease;
}
.hc-pill:hover {
  transform: scaleY(1.22);
}
.hc-pill.is-pass { background: #10b981; }
.hc-pill.is-fail { background: #ef4444; }
.hc-pill.is-error { background: #f59e0b; }
</style>
