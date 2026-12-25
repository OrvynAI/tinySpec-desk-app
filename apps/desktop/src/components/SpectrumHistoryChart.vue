<script setup lang="ts">
import { FastForward } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import MeasurementChart from './MeasurementChart.vue'
import { useI18n } from '../composables/useI18n'
import type { SpectrumSample } from '../composables/useSpectrumRecording'
import { reconstructSpectrumFrame, type ReconstructedSpectrumFrame } from '../services/desktop'

const props = defineProps<{
  samples: SpectrumSample[]
  intervalMs: number
  relativeTime?: boolean
  wavelengthNm?: number[]
  channelLayout: 'raw18' | 'ordered12'
  calibrationFactors?: number[]
  theme: 'light' | 'dark'
}>()

const { copy, intlLocale, formatNumber } = useI18n()
const selectedIndex = ref<number | null>(null)
const dragging = ref(false)
const frameViewMode = ref<'reconstructed' | 'raw'>('reconstructed')
const reconstructedFrame = ref<ReconstructedSpectrumFrame | null>(null)
const reconstructError = ref('')
const reconstructing = ref(false)
const frameCache = new Map<number, { frame: ReconstructedSpectrumFrame | null; error: string }>()
let reconstructSeq = 0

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

const hasLuxSeries = computed(() => props.samples.some(s => s.lux != null))
const hasCctSeries = computed(() => props.samples.some(s => s.cctK != null))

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
  const minutes = Math.floor((seconds % 3600) / 60)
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

type SeriesKey = 'lux' | 'cctK' | 'totalCounts' | 'peakCount'

function sampleValue(sample: SpectrumSample, key: SeriesKey): number | null {
  if (key === 'lux') return sample.lux
  if (key === 'cctK') return sample.cctK
  if (key === 'totalCounts') return sample.totalCounts
  return sample.peakCount
}

function formatAxisTick(key: SeriesKey, value: number, max: number): string {
  if (value === 0) return '0'
  if (key === 'lux') {
    const digits = max >= 100 ? 0 : max >= 10 ? 1 : 2
    return formatNumber(value, digits)
  }
  return formatNumber(value, 0)
}

const charts = computed(() => {
  const specs: { key: SeriesKey; title: string; unit: string; color: string; gradId: string }[] = hasLuxSeries.value
    ? [
        {
          key: 'lux',
          title: copy.value.spectrum.luxTrend,
          unit: 'lx',
          color: 'var(--accent)',
          gradId: 'spec-grad-lux',
        },
        hasCctSeries.value
          ? {
              key: 'cctK',
              title: copy.value.spectrum.cctTrend,
              unit: 'K',
              color: 'var(--success)',
              gradId: 'spec-grad-cct',
            }
          : {
              key: 'totalCounts',
              title: copy.value.spectrum.totalCountsTrend,
              unit: copy.value.spectrum.counts,
              color: 'var(--success)',
              gradId: 'spec-grad-total',
            },
      ]
    : [
        {
          key: 'totalCounts',
          title: copy.value.spectrum.totalCountsTrend,
          unit: copy.value.spectrum.counts,
          color: 'var(--accent)',
          gradId: 'spec-grad-total',
        },
        {
          key: 'peakCount',
          title: copy.value.spectrum.peakCountTrend,
          unit: copy.value.spectrum.counts,
          color: 'var(--success)',
          gradId: 'spec-grad-peak',
        },
      ]

  return specs.map((chart) => {
    let maxVal = chart.key === 'lux' ? 0.1 : 1
    for (const sample of props.samples) {
      const val = sampleValue(sample, chart.key)
      if (val != null && val > maxVal) maxVal = val
    }
    const yOf = (value: number) => top + (1 - value / maxVal) * plotHeight

    const segments: [number, number][][] = []
    let current: [number, number][] = []
    props.samples.forEach((sample, index) => {
      const val = sampleValue(sample, chart.key)
      if (val == null) {
        if (current.length) {
          segments.push(current)
          current = []
        }
        return
      }
      const previous = props.samples[index - 1]
      const hasGap = !previous || Boolean(sample.gapBefore) || (sample.at - previous.at > props.intervalMs * 2)
      const pt: [number, number] = [xOf(sample.at), yOf(val)]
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
  })
})

const RAW18_TO_ORDERED12: readonly [number, number][] = [
  [407, 12],
  [424, 6],
  [450, 0],
  [473, 7],
  [516, 8],
  [546, 15],
  [560, 1],
  [596, 2],
  [636, 9],
  [687, 13],
  [748, 14],
  [855, 3],
]

const activeRawPoints = computed<[number, number][]>(() => {
  const sample = active.value
  if (!sample) return []
  const wavelengths = props.wavelengthNm
  if (wavelengths && wavelengths.length === sample.counts.length) {
    return wavelengths.map((nm, index) => [nm, sample.counts[index]])
  }
  if (props.channelLayout === 'raw18' && sample.counts.length === 18) {
    return RAW18_TO_ORDERED12.map(([nm, slot]) => [nm, sample.counts[slot]])
  }
  return []
})

const activeChannelBars = computed(() => {
  const sample = active.value
  if (!sample || activeRawPoints.value.length > 0) return []
  const max = Math.max(1, ...sample.counts)
  return sample.counts.map((count, index) => ({
    label: `CH${index}`,
    count,
    pct: (count / max) * 100,
  }))
})

const activeLux = computed(() => active.value?.lux ?? reconstructedFrame.value?.lux ?? null)
const activeCct = computed(() => active.value?.cctK ?? reconstructedFrame.value?.cctK ?? null)
const activePeakNm = computed(() => reconstructedFrame.value?.peakNm ?? active.value?.peakNm ?? null)
const activeRa = computed(() => active.value?.ra ?? reconstructedFrame.value?.directRa ?? null)

async function refreshActiveReconstruction() {
  const sample = active.value
  const idx = activeIndex.value
  if (!sample || !sample.counts.length) {
    reconstructedFrame.value = null
    reconstructError.value = ''
    reconstructing.value = false
    return
  }
  const cached = frameCache.get(idx)
  if (cached) {
    reconstructedFrame.value = cached.frame
    reconstructError.value = cached.error
    reconstructing.value = false
    return
  }
  const ticket = ++reconstructSeq
  reconstructing.value = true
  reconstructError.value = ''
  try {
    const result = await reconstructSpectrumFrame({
      channels: sample.counts,
      channelLayout: props.channelLayout,
      gainMilli: sample.gainMilli,
      integrationUs: sample.integrationUs,
      calibrationFactors: props.calibrationFactors ?? null,
    })
    if (ticket !== reconstructSeq) return
    frameCache.set(idx, { frame: result, error: '' })
    reconstructedFrame.value = result
    reconstructError.value = ''
  } catch (cause) {
    if (ticket !== reconstructSeq) return
    const message = String(cause)
    frameCache.set(idx, { frame: null, error: message })
    reconstructedFrame.value = null
    reconstructError.value = message
  } finally {
    if (ticket === reconstructSeq) reconstructing.value = false
  }
}

watch(
  () => [props.channelLayout, props.calibrationFactors, props.samples.length] as const,
  ([layout, cal], [prevLayout, prevCal]) => {
    if (layout !== prevLayout || cal !== prevCal) {
      frameCache.clear()
    }
  },
)

watch(
  [activeIndex, () => active.value?.timestampMs, () => props.calibrationFactors],
  () => {
    void refreshActiveReconstruction()
  },
  { immediate: true },
)

function pickIndexFromEvent(event: PointerEvent) {
  if (props.samples.length <= 1) return
  const svg = event.currentTarget as SVGSVGElement | null
  if (!svg) return
  const rect = svg.getBoundingClientRect()
  if (rect.width <= 0) return
  const svgX = ((event.clientX - rect.left) / rect.width) * width
  const clampedX = Math.max(left, Math.min(width - right, svgX))
  const targetAt = first.value + ((clampedX - left) / plotWidth) * duration.value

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
  <div class="spectrum-history">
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

            <g v-if="active && sampleValue(active, chart.key) != null">
              <line
                :x1="xOf(active.at)"
                :x2="xOf(active.at)"
                :y1="top"
                :y2="baselineY"
                class="cursor-line"
              />
              <circle
                :cx="xOf(active.at)"
                :cy="chart.yOf(sampleValue(active, chart.key)!)"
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
        <label class="field-label scrubber-label" for="spectrum-history-slider">
          {{ relativeTime ? copy.spectrum.elapsedTime : copy.spectrum.sampleTime }}
        </label>
        <input
          id="spectrum-history-slider"
          type="range"
          class="history-range"
          min="0"
          :max="Math.max(0, samples.length - 1)"
          :value="activeIndex"
          :disabled="isSingleSample"
          :aria-label="copy.spectrum.cursorHint"
          @input="onRangeInput"
        >
        <button
          class="btn btn-sm"
          type="button"
          :disabled="isFollowingLatest"
          @click="selectedIndex = null"
        >
          <FastForward :size="13" aria-hidden="true" />
          {{ copy.spectrum.latestSample }}
        </button>
      </div>

      <dl class="history-telemetry">
        <div class="history-telemetry-cell">
          <dt>{{ relativeTime ? copy.spectrum.elapsedTime : copy.spectrum.sampleTime }}</dt>
          <dd class="mono">{{ formatFullTime(active.at) }}</dd>
        </div>
        <div class="history-telemetry-cell">
          <dt>{{ copy.spectrum.sampleIndex }}</dt>
          <dd class="mono">{{ activeIndex + 1 }} / {{ samples.length }}</dd>
        </div>
        <div v-if="activeLux != null || hasLuxSeries" class="history-telemetry-cell">
          <dt>{{ copy.metrics.illuminance }}</dt>
          <dd class="mono">
            {{ formatNumber(activeLux, 1) }}
            <span v-if="activeLux != null" class="cell-unit">lx</span>
          </dd>
        </div>
        <div v-else class="history-telemetry-cell">
          <dt>{{ copy.spectrum.totalCountsLabel }}</dt>
          <dd class="mono">{{ formatNumber(active.totalCounts, 0) }}</dd>
        </div>
        <div v-if="activeCct != null || (hasLuxSeries && hasCctSeries)" class="history-telemetry-cell">
          <dt>{{ copy.metrics.cct }}</dt>
          <dd class="mono">
            {{ formatNumber(activeCct, 0) }}
            <span v-if="activeCct != null" class="cell-unit">K</span>
            <span v-if="activeRa != null" class="cell-unit"> · Ra {{ formatNumber(activeRa, 1) }}</span>
          </dd>
        </div>
        <div v-else class="history-telemetry-cell">
          <dt>{{ copy.spectrum.peakCountLabel }}</dt>
          <dd class="mono">{{ formatNumber(active.peakCount, 0) }}</dd>
        </div>
        <div class="history-telemetry-cell">
          <dt>{{ copy.spectrum.exposure }} · {{ copy.spectrum.gain }}</dt>
          <dd class="mono">
            {{ formatNumber(active.integrationUs / 1000, 1, ' ms') }} · {{ formatNumber(active.gainMilli / 1000, 1, '×') }}
          </dd>
        </div>
      </dl>

      <!-- Selected frame spectrum / raw channel preview with toggle -->
      <div v-if="active.counts.length" class="history-frame-preview">
        <div class="history-frame-head">
          <div class="history-frame-title">
            <span>{{ frameViewMode === 'reconstructed' ? copy.spectrum.selectedFrameReconstructed : copy.spectrum.selectedFrameChannels }}</span>
            <span v-if="frameViewMode === 'reconstructed'" class="badge">
              {{ calibrationFactors?.length === 13 ? copy.spectrum.calibrationApplied : copy.spectrum.calibrationDefault }}
            </span>
            <span v-if="frameViewMode === 'reconstructed' && activePeakNm != null" class="mono">
              λp {{ activePeakNm }} nm
            </span>
          </div>
          <div class="segmented" role="tablist" :aria-label="copy.spectrum.selectedFrameReconstructed">
            <button
              type="button"
              role="tab"
              :aria-selected="frameViewMode === 'reconstructed'"
              @click="frameViewMode = 'reconstructed'"
            >{{ copy.spectrum.reconstructed }}</button>
            <button
              type="button"
              role="tab"
              :aria-selected="frameViewMode === 'raw'"
              @click="frameViewMode = 'raw'"
            >{{ copy.spectrum.rawChannels }}</button>
          </div>
        </div>

        <template v-if="frameViewMode === 'reconstructed'">
          <div v-if="reconstructedFrame?.points.length" class="plot-well">
            <MeasurementChart
              kind="firmwareSpectrum"
              :points="reconstructedFrame.points"
              :peak-nm="reconstructedFrame.peakNm"
              :theme="theme"
              :x-label="copy.spectrum.wavelength"
              :y-label="copy.spectrum.relativeIntensity"
            />
          </div>
          <div v-else class="reconstruct-empty">
            <span>{{ reconstructing ? copy.spectrum.reconstructing : (reconstructError || copy.spectrum.reconstructUnavailable) }}</span>
            <button
              v-if="!reconstructing"
              type="button"
              class="btn btn-sm"
              @click="frameViewMode = 'raw'"
            >{{ copy.spectrum.rawChannels }}</button>
          </div>
        </template>

        <template v-else>
          <div v-if="activeRawPoints.length" class="plot-well">
            <MeasurementChart
              kind="raw"
              :points="activeRawPoints"
              :peak-nm="null"
              :theme="theme"
              :x-label="copy.spectrum.nominalWavelength"
              :y-label="copy.spectrum.counts"
            />
          </div>
          <div v-else-if="activeChannelBars.length" class="channel-bars" role="list" :aria-label="copy.spectrum.selectedFrameChannels">
            <div v-for="bar in activeChannelBars" :key="bar.label" class="channel-bar-item" role="listitem">
              <div class="channel-bar-track">
                <div class="channel-bar-fill" :style="{ height: `${Math.max(2, bar.pct)}%` }"></div>
              </div>
              <span class="channel-bar-val mono">{{ bar.count }}</span>
              <span class="channel-bar-lbl mono">{{ bar.label }}</span>
            </div>
          </div>
        </template>
      </div>
    </div>
  </div>
</template>

<style scoped>
.spectrum-history {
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
  grid-template-columns: minmax(0, 1.3fr) repeat(4, minmax(0, 1fr));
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

.history-frame-preview {
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-well);
}

.history-frame-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
  padding: 8px 14px;
  font-size: 12px;
  color: var(--text-muted);
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
}

.history-frame-title {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.reconstruct-empty {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 12px;
  flex-wrap: wrap;
  padding: 28px 16px;
  font-size: 12.5px;
  color: var(--text-muted);
}

.channel-bars {
  display: grid;
  grid-template-columns: repeat(18, minmax(28px, 1fr));
  gap: 4px;
  padding: 12px 14px;
  overflow-x: auto;
}

.channel-bar-item {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 4px;
  min-width: 0;
}

.channel-bar-track {
  width: 100%;
  max-width: 24px;
  height: 88px;
  border-radius: 4px;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  display: flex;
  align-items: flex-end;
  overflow: hidden;
}

.channel-bar-fill {
  width: 100%;
  background: var(--accent);
  border-radius: 3px 3px 0 0;
}

.channel-bar-val {
  font-size: 10px;
  color: var(--text-secondary);
}

.channel-bar-lbl {
  font-size: 10px;
  color: var(--text-muted);
}

@media (max-width: 860px) {
  .history-charts {
    grid-template-columns: minmax(0, 1fr);
  }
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
