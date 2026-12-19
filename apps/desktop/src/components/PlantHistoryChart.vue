<script setup lang="ts">
import { FastForward } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useI18n } from '../composables/useI18n'
import type { PlantSample } from '../composables/usePlantRecording'

const props = defineProps<{
  samples: PlantSample[]
  intervalMs: number
  relativeTime?: boolean
}>()

const { copy, intlLocale, formatNumber } = useI18n()
const selectedIndex = ref<number | null>(null)
const dragging = ref(false)

const width = 520
const height = 172
const left = 68
const right = 16
const top = 14
const bottom = 26
const plotWidth = width - left - right
const plotHeight = height - top - bottom
const baselineY = height - bottom

const first = computed(() => props.samples[0]?.at ?? 0)
const last = computed(() => props.samples.at(-1)?.at ?? first.value)
const duration = computed(() => Math.max(1, last.value - first.value))
const isSingleSample = computed(() => props.samples.length <= 1)
const isFollowingLatest = computed(() => selectedIndex.value === null)
const activeIndex = computed(() =>
  Math.max(0, Math.min(selectedIndex.value ?? props.samples.length - 1, props.samples.length - 1)),
)
const active = computed(() => props.samples[activeIndex.value])

const spansMultipleDays = computed(() => {
  if (props.relativeTime || isSingleSample.value) return false
  return new Date(first.value).toDateString() !== new Date(last.value).toDateString()
})

function xOf(at: number): number {
  if (isSingleSample.value) return left + plotWidth / 2
  return left + ((at - first.value) / duration.value) * plotWidth
}

function formatElapsed(at: number): string {
  const seconds = Math.round(at / 1000)
  const hours = Math.floor(seconds / 3600)
  const minutes = Math.floor(seconds % 3600 / 60)
  return `+${hours}h ${minutes}m ${seconds % 60}s`
}

function formatFullTime(at: number): string {
  return props.relativeTime ? formatElapsed(at) : new Date(at).toLocaleString(intlLocale.value)
}

function formatAxisTime(at: number): string {
  if (props.relativeTime) return formatElapsed(at)
  const date = new Date(at)
  if (spansMultipleDays.value) {
    return date.toLocaleString(intlLocale.value, {
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    })
  }
  return date.toLocaleTimeString(intlLocale.value)
}

function formatAxisTick(key: 'ppfd' | 'dose', value: number, max: number): string {
  if (value === 0) return '0'
  if (key === 'ppfd') {
    const digits = max >= 100 ? 0 : max >= 10 ? 1 : max >= 1 ? 2 : 3
    return formatNumber(value, digits)
  }
  const digits = max >= 10 ? 2 : max >= 1 ? 3 : max >= 0.01 ? 4 : max >= 0.0001 ? 5 : 6
  return formatNumber(value, digits)
}

const charts = computed(() => ([
  {
    key: 'ppfd' as const,
    title: copy.value.plant.ppfdTrend,
    unit: 'µmol/m²/s',
    color: 'var(--accent)',
    gradId: 'plant-grad-ppfd',
  },
  {
    key: 'dose' as const,
    title: copy.value.plant.dliTrend,
    unit: 'mol/m²',
    color: 'var(--success)',
    gradId: 'plant-grad-dose',
  },
]).map((chart) => {
  let maxVal = chart.key === 'ppfd' ? 0.001 : 0.000001
  for (const sample of props.samples) {
    if (sample[chart.key] > maxVal) maxVal = sample[chart.key]
  }
  const yOf = (value: number) => top + (1 - value / maxVal) * plotHeight

  // Split into contiguous segments separated by sampling gaps
  const segments: [number, number][][] = []
  let current: [number, number][] = []
  props.samples.forEach((sample, index) => {
    const previous = props.samples[index - 1]
    const hasGap = !previous || Boolean(sample.gapBefore) || (sample.at - previous.at > props.intervalMs * 2)
    const pt: [number, number] = [xOf(sample.at), yOf(sample[chart.key])]
    if (hasGap) {
      if (current.length) segments.push(current)
      current = [pt]
    } else {
      current.push(pt)
    }
  })
  if (current.length) segments.push(current)

  const linePath = segments
    .map(seg => seg.map(([px, py], idx) => `${idx === 0 ? 'M' : 'L'} ${px.toFixed(2)} ${py.toFixed(2)}`).join(' '))
    .join(' ')

  const areaPath = segments
    .filter(seg => seg.length > 1)
    .map((seg) => {
      const startX = seg[0][0].toFixed(2)
      const endX = seg[seg.length - 1][0].toFixed(2)
      const line = seg.map(([px, py], idx) => `${idx === 0 ? 'M' : 'L'} ${px.toFixed(2)} ${py.toFixed(2)}`).join(' ')
      return `${line} L ${endX} ${baselineY} L ${startX} ${baselineY} Z`
    })
    .join(' ')

  return { ...chart, max: maxVal, yOf, linePath, areaPath }
}))

function pickIndexFromEvent(event: PointerEvent) {
  if (props.samples.length <= 1) return
  const svg = event.currentTarget as SVGSVGElement | null
  if (!svg) return
  const rect = svg.getBoundingClientRect()
  if (rect.width <= 0) return
  const svgX = ((event.clientX - rect.left) / rect.width) * width
  const clampedX = Math.max(left, Math.min(width - right, svgX))
  const targetAt = first.value + ((clampedX - left) / plotWidth) * duration.value

  // Binary search for nearest sample by timestamp
  let lo = 0
  let hi = props.samples.length - 1
  while (lo < hi) {
    const mid = (lo + hi) >> 1
    if (props.samples[mid].at < targetAt) lo = mid + 1
    else hi = mid
  }
  let nearest = lo
  if (lo > 0) {
    const prevDiff = Math.abs(props.samples[lo - 1].at - targetAt)
    const currDiff = Math.abs(props.samples[lo].at - targetAt)
    if (prevDiff <= currDiff) nearest = lo - 1
  }
  selectedIndex.value = nearest === props.samples.length - 1 ? null : nearest
}

function onPointerDown(event: PointerEvent) {
  if (props.samples.length <= 1) return
  dragging.value = true
  ;(event.currentTarget as SVGSVGElement | null)?.setPointerCapture?.(event.pointerId)
  pickIndexFromEvent(event)
}

function onPointerMove(event: PointerEvent) {
  if (!dragging.value) return
  pickIndexFromEvent(event)
}

function onPointerUp(event: PointerEvent) {
  if (!dragging.value) return
  dragging.value = false
  ;(event.currentTarget as SVGSVGElement | null)?.releasePointerCapture?.(event.pointerId)
}

function onRangeInput(event: Event) {
  const value = Number((event.target as HTMLInputElement).value)
  selectedIndex.value = value >= props.samples.length - 1 ? null : value
}
</script>

<template>
  <div class="plant-history">
    <div class="history-charts">
      <div v-for="chart in charts" :key="chart.key" class="history-card">
        <header class="history-card-head">
          <span class="history-card-title">
            <span class="series-dot" :style="{ background: chart.color }"></span>
            <strong>{{ chart.title }}</strong>
          </span>
          <span class="badge mono">{{ chart.unit }}</span>
        </header>
        <div class="history-svg-wrap">
          <svg
            :viewBox="`0 0 ${width} ${height}`"
            class="history-svg"
            :class="{ interactive: !isSingleSample }"
            role="img"
            :aria-label="`${chart.title} · ${chart.unit}`"
            @pointerdown="onPointerDown"
            @pointermove="onPointerMove"
            @pointerup="onPointerUp"
            @pointercancel="onPointerUp"
          >
            <defs>
              <linearGradient :id="chart.gradId" x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" :stop-color="chart.color" stop-opacity="0.18" />
                <stop offset="100%" :stop-color="chart.color" stop-opacity="0.01" />
              </linearGradient>
            </defs>

            <g v-for="fraction in [0, 0.5, 1]" :key="fraction">
              <line
                :x1="left"
                :x2="width - right"
                :y1="chart.yOf(chart.max * fraction)"
                :y2="chart.yOf(chart.max * fraction)"
                class="grid-line"
              />
              <text
                :x="left - 8"
                :y="chart.yOf(chart.max * fraction) + 3.5"
                text-anchor="end"
                class="axis-text"
              >{{ formatAxisTick(chart.key, chart.max * fraction, chart.max) }}</text>
            </g>

            <path
              v-if="chart.areaPath"
              :d="chart.areaPath"
              :fill="`url(#${chart.gradId})`"
            />
            <path
              v-if="chart.linePath"
              :d="chart.linePath"
              fill="none"
              :stroke="chart.color"
              stroke-width="2"
              stroke-linecap="round"
              stroke-linejoin="round"
              vector-effect="non-scaling-stroke"
            />

            <g v-if="active">
              <line
                :x1="xOf(active.at)"
                :x2="xOf(active.at)"
                :y1="top"
                :y2="baselineY"
                class="cursor-line"
              />
              <circle
                :cx="xOf(active.at)"
                :cy="chart.yOf(active[chart.key])"
                r="4.5"
                :fill="chart.color"
                class="cursor-dot"
              />
            </g>

            <text
              v-if="isSingleSample"
              :x="left + plotWidth / 2"
              :y="height - 6"
              text-anchor="middle"
              class="axis-text"
            >{{ formatAxisTime(first) }}</text>
            <template v-else>
              <text :x="left" :y="height - 6" class="axis-text">{{ formatAxisTime(first) }}</text>
              <text :x="width - right" :y="height - 6" text-anchor="end" class="axis-text">{{ formatAxisTime(last) }}</text>
            </template>
          </svg>
        </div>
      </div>
    </div>

    <div v-if="active" class="history-inspector">
      <div class="history-scrubber">
        <label class="field-label scrubber-label" for="plant-history-slider">
          {{ relativeTime ? copy.plant.elapsedTime : copy.plant.sampleTime }}
        </label>
        <input
          id="plant-history-slider"
          type="range"
          class="history-range"
          min="0"
          :max="Math.max(0, samples.length - 1)"
          :value="activeIndex"
          :disabled="isSingleSample"
          :aria-label="copy.plant.cursorHint"
          @input="onRangeInput"
        >
        <button
          class="btn btn-sm"
          type="button"
          :disabled="isFollowingLatest"
          @click="selectedIndex = null"
        >
          <FastForward :size="13" aria-hidden="true" />
          {{ copy.plant.latestSample }}
        </button>
      </div>

      <dl class="history-telemetry">
        <div class="history-telemetry-cell">
          <dt>{{ relativeTime ? copy.plant.elapsedTime : copy.plant.sampleTime }}</dt>
          <dd class="mono">{{ formatFullTime(active.at) }}</dd>
        </div>
        <div class="history-telemetry-cell">
          <dt>{{ copy.plant.sampleIndex }}</dt>
          <dd class="mono">{{ activeIndex + 1 }} / {{ samples.length }}</dd>
        </div>
        <div class="history-telemetry-cell">
          <dt>{{ copy.plant.ppfd }}</dt>
          <dd class="mono">{{ formatNumber(active.ppfd, 2) }} <span class="cell-unit">µmol/m²/s</span></dd>
        </div>
        <div class="history-telemetry-cell">
          <dt>{{ copy.plant.accumulated }}</dt>
          <dd class="mono">{{ formatNumber(active.dose, 6) }} <span class="cell-unit">mol/m²</span></dd>
        </div>
      </dl>
    </div>
  </div>
</template>

<style scoped>
.plant-history {
  display: flex;
  flex-direction: column;
  gap: 12px;
  min-width: 0;
}

.history-charts {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
}

.history-card {
  background: var(--bg-well);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
  overflow: hidden;
  min-width: 0;
}

.history-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
  padding: 10px 12px 6px;
}

.history-card-title {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-size: 13px;
  color: var(--text-primary);
}

.history-card-title strong {
  font-weight: 620;
}

.series-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex: none;
}

.history-svg-wrap {
  padding: 2px 6px 6px;
}

.history-svg {
  display: block;
  width: 100%;
  height: auto;
  min-height: 112px;
  user-select: none;
  touch-action: none;
}

.history-svg.interactive {
  cursor: crosshair;
}

.grid-line {
  stroke: var(--grid-line);
  stroke-width: 1;
}

.axis-text {
  fill: var(--text-muted);
  font-family: var(--font-mono);
  font-size: 11px;
  font-variant-numeric: tabular-nums;
}

.cursor-line {
  stroke: var(--border-strong);
  stroke-width: 1;
  stroke-dasharray: 3 3;
}

.cursor-dot {
  stroke: var(--bg-surface);
  stroke-width: 2;
}

.history-inspector {
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
  background: var(--bg-surface);
  overflow: hidden;
}

.history-scrubber {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  padding: 10px 14px;
  background: var(--bg-surface-alt);
  border-bottom: 1px solid var(--border-subtle);
}

.scrubber-label {
  white-space: nowrap;
}

.history-range {
  flex: 1;
  min-width: 140px;
  height: 6px;
  border-radius: var(--radius-pill);
  background: var(--border-subtle);
  appearance: none;
  -webkit-appearance: none;
  cursor: pointer;
}

.history-range:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.history-range::-webkit-slider-thumb {
  appearance: none;
  -webkit-appearance: none;
  width: 16px;
  height: 16px;
  border-radius: 50%;
  background: var(--accent);
  border: 2px solid var(--bg-surface);
  box-shadow: 0 1px 3px rgba(15, 23, 42, 0.28);
  transition: transform 0.12s ease, background-color 0.12s ease;
}

.history-range:not(:disabled):hover::-webkit-slider-thumb {
  background: var(--accent-hover);
  transform: scale(1.08);
}

.history-range::-moz-range-track {
  height: 6px;
  border-radius: var(--radius-pill);
  background: var(--border-subtle);
}

.history-range::-moz-range-thumb {
  width: 16px;
  height: 16px;
  border-radius: 50%;
  background: var(--accent);
  border: 2px solid var(--bg-surface);
  box-shadow: 0 1px 3px rgba(15, 23, 42, 0.28);
  transition: transform 0.12s ease, background-color 0.12s ease;
}

.history-range:not(:disabled):hover::-moz-range-thumb {
  background: var(--accent-hover);
  transform: scale(1.08);
}

.history-telemetry {
  display: grid;
  grid-template-columns: minmax(0, 1.4fr) repeat(3, minmax(0, 1fr));
  background: var(--bg-surface);
}

.history-telemetry-cell {
  padding: 10px 14px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.history-telemetry-cell + .history-telemetry-cell {
  border-left: 1px solid var(--border-subtle);
}

.history-telemetry-cell dt {
  font-size: 11px;
  color: var(--text-muted);
}

.history-telemetry-cell dd {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
  overflow-wrap: anywhere;
}

.cell-unit {
  font-size: 11.5px;
  font-weight: 500;
  color: var(--text-muted);
}

@media (max-width: 860px) {
  .history-charts {
    grid-template-columns: minmax(0, 1fr);
  }
}

@media (max-width: 720px) {
  .history-telemetry {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .history-telemetry-cell + .history-telemetry-cell {
    border-left: 0;
  }
  .history-telemetry-cell {
    border-bottom: 1px solid var(--border-subtle);
  }
}
</style>
