<script setup lang="ts">
import { computed, onMounted, onUnmounted } from 'vue'
import { date } from '../api'
import { hideProbeTooltip, probeTooltip } from '../probeTooltip'

const CARD_WIDTH = 292
const EDGE_GAP = 12

const placeBelow = computed(() => probeTooltip.anchorTop < 156)

const cardStyle = computed(() => {
  const vw = typeof window !== 'undefined' ? window.innerWidth : 1440
  const left = Math.min(
    Math.max(EDGE_GAP, probeTooltip.anchorX - CARD_WIDTH / 2),
    Math.max(EDGE_GAP, vw - CARD_WIDTH - EDGE_GAP),
  )
  if (placeBelow.value) {
    return {
      left: `${left}px`,
      top: `${probeTooltip.anchorBottom + 8}px`,
    }
  }
  return {
    left: `${left}px`,
    top: `${probeTooltip.anchorTop - 8}px`,
    transform: 'translateY(-100%)',
  }
})

const outcomeInfo = computed(() => {
  const o = probeTooltip.bar?.outcome
  if (o === 'pass') return { label: '通过', cls: 'tone-success' }
  if (o === 'fail') return { label: '异常 / 答错', cls: 'tone-danger' }
  return { label: '请求报错', cls: 'tone-warning' }
})

function onScroll() {
  if (probeTooltip.visible) hideProbeTooltip()
}

onMounted(() => {
  window.addEventListener('scroll', onScroll, true)
})
onUnmounted(() => {
  window.removeEventListener('scroll', onScroll, true)
})
</script>

<template>
  <Teleport to="body">
    <div
      v-if="probeTooltip.visible && probeTooltip.bar"
      class="probe-hover-card"
      :class="`is-${probeTooltip.bar.outcome}`"
      :style="cardStyle"
      role="tooltip"
    >
      <div class="phc-head">
        <strong class="phc-name">{{ probeTooltip.seriesName }}</strong>
        <span class="pill sm dot" :class="outcomeInfo.cls">{{ outcomeInfo.label }}</span>
        <span v-if="probeTooltip.bar.elapsedMs" class="phc-elapsed tabular">{{ (probeTooltip.bar.elapsedMs / 1000).toFixed(1) }}s</span>
      </div>
      <div class="phc-meta tabular">
        <span>{{ date(probeTooltip.bar.at) }}</span>
        <span v-if="probeTooltip.bar.model" class="mono phc-model">{{ probeTooltip.bar.model }}</span>
      </div>
      <div v-if="probeTooltip.bar.preview" class="phc-preview" :class="`is-${probeTooltip.bar.outcome}`">
        <span class="phc-preview-tag">{{ probeTooltip.bar.outcome === 'error' ? '报错' : '回复' }}</span>
        <span class="phc-preview-text">{{ probeTooltip.bar.preview }}</span>
      </div>
      <div class="phc-foot">
        <span class="tabular">第 {{ probeTooltip.roundIndex + 1 }}/{{ probeTooltip.totalRounds }} 轮</span>
        <span>点击查看完整详情</span>
      </div>
    </div>
  </Teleport>
</template>

<style>
.probe-hover-card {
  position: fixed;
  z-index: 9999;
  width: 292px;
  max-width: calc(100vw - 24px);
  padding: 10px 12px;
  border-radius: 10px;
  background: var(--surface, #ffffff);
  color: var(--label, #0f172a);
  border: 1px solid var(--separator-strong, rgba(15, 23, 42, 0.14));
  box-shadow: 0 10px 28px rgba(15, 23, 42, 0.14), 0 2px 6px rgba(15, 23, 42, 0.06);
  pointer-events: none;
  display: flex;
  flex-direction: column;
  gap: 6px;
  font-size: 12px;
  line-height: 1.45;
}
.phc-head {
  display: flex;
  align-items: center;
  gap: 6px;
}
.phc-name {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--label, #0f172a);
}
.phc-elapsed {
  margin-left: auto;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--label-2, #475569);
}
.phc-meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 11px;
  color: var(--label-3, #64748b);
}
.phc-model {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 145px;
}
.phc-preview {
  display: flex;
  align-items: baseline;
  gap: 6px;
  padding: 6px 8px;
  border-radius: 7px;
  background: var(--surface-fill, #f8fafc);
  border: 1px solid var(--separator, rgba(15, 23, 42, 0.08));
}
.phc-preview.is-fail {
  background: rgba(239, 68, 68, 0.07);
  border-color: rgba(239, 68, 68, 0.22);
}
.phc-preview.is-error {
  background: rgba(245, 158, 11, 0.09);
  border-color: rgba(245, 158, 11, 0.26);
}
.phc-preview.is-pass {
  background: rgba(16, 185, 129, 0.07);
  border-color: rgba(16, 185, 129, 0.22);
}
.phc-preview-tag {
  flex-shrink: 0;
  font-size: 10.5px;
  font-weight: 600;
  color: var(--label-3, #64748b);
}
.phc-preview-text {
  font-size: 12px;
  color: var(--label, #0f172a);
  display: -webkit-box;
  -webkit-line-clamp: 4;
  -webkit-box-orient: vertical;
  overflow: hidden;
  overflow-wrap: anywhere;
  white-space: pre-wrap;
}
.phc-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 10.5px;
  color: var(--label-3, #94a3b8);
}
</style>
