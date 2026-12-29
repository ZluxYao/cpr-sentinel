import { reactive } from 'vue'
import type { ProbeBar } from './types'

export interface ProbeTooltipState {
  visible: boolean
  seriesName: string
  bar: ProbeBar | null
  roundIndex: number
  totalRounds: number
  anchorX: number
  anchorTop: number
  anchorBottom: number
}

export const probeTooltip = reactive<ProbeTooltipState>({
  visible: false,
  seriesName: '',
  bar: null,
  roundIndex: 0,
  totalRounds: 0,
  anchorX: 0,
  anchorTop: 0,
  anchorBottom: 0,
})

export function showProbeTooltip(
  el: HTMLElement | null,
  seriesName: string,
  bar: ProbeBar,
  roundIndex: number,
  totalRounds: number,
) {
  if (!el) return
  const rect = el.getBoundingClientRect()
  probeTooltip.seriesName = seriesName
  probeTooltip.bar = bar
  probeTooltip.roundIndex = roundIndex
  probeTooltip.totalRounds = totalRounds
  probeTooltip.anchorX = rect.left + rect.width / 2
  probeTooltip.anchorTop = rect.top
  probeTooltip.anchorBottom = rect.bottom
  probeTooltip.visible = true
}

export function hideProbeTooltip() {
  probeTooltip.visible = false
}
