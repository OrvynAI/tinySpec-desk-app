<script setup lang="ts">
import {
  Camera,
  ChevronRight,
  Download,
  Pause,
  Play,
  RotateCcw,
} from '@lucide/vue'
import { computed, onActivated, onDeactivated, onUnmounted, ref, watch } from 'vue'
import EmptyDeviceState from '../components/EmptyDeviceState.vue'
import MeasurementChart from '../components/MeasurementChart.vue'
import { useAppearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useToast } from '../composables/useToast'
import {
  downloadTextFile,
  readGlassMeasurement,
  type GlassMeasurementSnapshot,
} from '../services/desktop'

const { theme } = useAppearance()
const { copy, formatFixed, formatNumber } = useI18n()
const toast = useToast()
const { connected, syncingPage, ensureBackgroundSampling } = useInstrument()

const liveSnapshot = ref<GlassMeasurementSnapshot | null>(null)
const heldSnapshot = ref<GlassMeasurementSnapshot | null>(null)
const pendingCapture = ref(false)
const captureTimedOut = ref(false)
const busy = ref(false)
const error = ref('')

let requestSeq = 0
let inFlight = false
let pollTimer: ReturnType<typeof setInterval> | undefined
let isActive = false
let captureDeadline = 0

const snapshot = computed(() => heldSnapshot.value ?? liveSnapshot.value)
const isHeld = computed(() => heldSnapshot.value != null)
const stage = computed<'reference' | 'live'>(() => snapshot.value?.stage ?? 'reference')
const metrics = computed(() => snapshot.value?.metrics ?? null)
const sampleState = computed(() => snapshot.value?.sampleState ?? 'waiting')

const stageBadge = computed(() => {
  if (stage.value === 'live') {
    return isHeld.value
      ? { label: copy.value.glass.stageHold, tone: 'badge-warning' }
      : { label: copy.value.glass.stageLive, tone: 'badge-success' }
  }
  return { label: copy.value.glass.stageReference, tone: 'badge-accent' }
})

const stateMessage = computed(() => {
  if (pendingCapture.value) return copy.value.glass.waitingReference
  if (captureTimedOut.value) return copy.value.glass.captureTimeout
  return copy.value.glass.states[sampleState.value]
})

const hasChartData = computed(
  () => (snapshot.value?.referencePoints.length ?? 0) > 0 || (snapshot.value?.livePoints.length ?? 0) > 0,
)

const tableRows = computed(() => {
  const s = snapshot.value
  if (!s) return []
  const refMap = new Map<number, number>(s.referencePoints)
  const liveMap = new Map<number, number>(s.livePoints)
  const wavelengths = s.referencePoints.length
    ? s.referencePoints.map(([nm]) => nm)
    : s.livePoints.map(([nm]) => nm)
  return wavelengths.map((nm) => {
    const refVal = refMap.get(nm) ?? null
    const liveVal = liveMap.get(nm) ?? null
    return { nm, refVal, liveVal }
  })
})

function formatPercent(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return '—'
  return `${value.toFixed(1)}%`
}

async function pollGlass(action?: 'capture' | 'reset', silent = false) {
  if (!isActive || !connected.value) return
  if (inFlight && !action) return
  if (!action && isHeld.value) return
  inFlight = true
  const ticket = ++requestSeq
  if (!silent) busy.value = true
  try {
    await ensureBackgroundSampling('glass')
    if (ticket !== requestSeq || !connected.value || !isActive) return
    const effectiveAction = action ?? (pendingCapture.value ? 'capture' : undefined)
    const next = await readGlassMeasurement(effectiveAction)
    if (ticket !== requestSeq) return

    liveSnapshot.value = next
    error.value = ''

    if (effectiveAction === 'reset') {
      heldSnapshot.value = null
      pendingCapture.value = false
      captureTimedOut.value = false
      toast.info(copy.value.glass.resetToast)
    } else if (next.stage === 'live' && (effectiveAction === 'capture' || pendingCapture.value)) {
      pendingCapture.value = false
      captureTimedOut.value = false
      toast.success(copy.value.glass.capturedToast)
    } else if (effectiveAction === 'capture' && next.stage === 'reference') {
      if (!pendingCapture.value) {
        pendingCapture.value = true
        captureTimedOut.value = false
        captureDeadline = Date.now() + 10_000
      } else if (Date.now() > captureDeadline) {
        pendingCapture.value = false
        captureTimedOut.value = true
      }
    }
  } catch (cause) {
    if (ticket === requestSeq && !silent) {
      const msg = String(cause)
      if (!msg.includes('rejected (7)')) error.value = msg
    }
  } finally {
    inFlight = false
    if (ticket === requestSeq && !silent) busy.value = false
  }
}

function captureReference() {
  captureTimedOut.value = false
  heldSnapshot.value = null
  void pollGlass('capture', false)
}

function resetReference() {
  pendingCapture.value = false
  captureTimedOut.value = false
  heldSnapshot.value = null
  void pollGlass('reset', false)
}

function toggleHold() {
  if (stage.value !== 'live') return
  if (heldSnapshot.value) {
    heldSnapshot.value = null
  } else if (liveSnapshot.value) {
    heldSnapshot.value = liveSnapshot.value
  }
}

function exportJson() {
  const s = snapshot.value
  if (!s || s.stage !== 'live' || !s.metrics || !s.reference || !s.live) return
  const payload = {
    source: 'host-computed-from-instrument-cnn-and-sensor-caches',
    algorithm: 'tinyspec-glass-comparison-v1',
    stage: isHeld.value ? 'hold' : 'live',
    reference: s.reference,
    live: s.live,
    metrics: s.metrics,
    referenceSpectrum: s.referencePoints,
    liveSpectrum: s.livePoints,
  }
  downloadTextFile(
    `tinyspec-glass-${s.live.timestampMs}.json`,
    JSON.stringify(payload, null, 2),
    'application/json',
  )
  toast.success(copy.value.glass.exported)
}

function exportCsv() {
  const s = snapshot.value
  if (!s || s.stage !== 'live' || !s.metrics || !s.live) return
  const lines = [
    `# VLT_pct,${s.metrics.vltPercent.toFixed(1)}`,
    `# IRR855_pct,${s.metrics.irr855Percent != null ? s.metrics.irr855Percent.toFixed(1) : ''}`,
    `# UVR_pct,${s.metrics.uvrPercent != null ? s.metrics.uvrPercent.toFixed(1) : ''}`,
    `# BLR_pct,${s.metrics.blrPercent != null ? s.metrics.blrPercent.toFixed(1) : ''}`,
    `# duv_1976,${s.metrics.deltaUv.toFixed(4)}`,
    'wavelength_nm,reference_relative,glass_relative',
    ...tableRows.value.map(
      row =>
        `${row.nm},${row.refVal != null ? row.refVal.toFixed(5) : ''},${row.liveVal != null ? row.liveVal.toFixed(5) : ''}`,
    ),
  ]
  downloadTextFile(
    `tinyspec-glass-${s.live.timestampMs}.csv`,
    lines.join('\n'),
    'text/csv;charset=utf-8',
  )
  toast.success(copy.value.glass.exported)
}

function startPolling() {
  stopPolling()
  if (!connected.value || !isActive) return
  void pollGlass(undefined, false)
  pollTimer = setInterval(() => {
    if (connected.value && isActive && !isHeld.value) {
      void pollGlass(undefined, true)
    }
  }, 750)
}

function stopPolling() {
  if (pollTimer !== undefined) {
    clearInterval(pollTimer)
    pollTimer = undefined
  }
}

watch(connected, (isConn) => {
  requestSeq += 1
  inFlight = false
  if (!isConn) {
    stopPolling()
    liveSnapshot.value = null
    heldSnapshot.value = null
    pendingCapture.value = false
    captureTimedOut.value = false
    busy.value = false
    error.value = ''
  } else {
    startPolling()
  }
})

onActivated(() => {
  isActive = true
  startPolling()
})

onDeactivated(() => {
  isActive = false
  requestSeq += 1
  busy.value = false
  stopPolling()
})

onUnmounted(stopPolling)
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.glass }}</h1>
        <p>{{ copy.viewDescriptions.glass }}</p>
      </div>
      <div v-if="connected" class="panel-actions">
        <span class="badge mono" :class="stageBadge.tone">{{ stageBadge.label }}</span>
        <span v-if="syncingPage" class="badge badge-accent">{{ copy.connection.syncingPage }}</span>

        <button
          v-if="stage === 'reference'"
          type="button"
          class="btn btn-primary"
          :disabled="busy || pendingCapture"
          @click="captureReference"
        >
          <Camera :size="14" aria-hidden="true" />
          {{ pendingCapture ? copy.glass.capturing : copy.glass.captureReference }}
        </button>

        <template v-else>
          <button
            type="button"
            class="btn btn-soft"
            :disabled="busy"
            @click="resetReference"
          >
            <RotateCcw :size="14" aria-hidden="true" />
            {{ copy.glass.newReference }}
          </button>
          <button
            type="button"
            class="btn btn-sm"
            :disabled="!metrics"
            @click="exportCsv"
          >
            <Download :size="13" aria-hidden="true" />
            {{ copy.spectrum.exportCsv }}
          </button>
          <button
            type="button"
            class="btn btn-sm"
            :disabled="!metrics"
            @click="exportJson"
          >
            <Download :size="13" aria-hidden="true" />
            {{ copy.spectrum.exportJson }}
          </button>
        </template>
      </div>
    </div>

    <EmptyDeviceState v-if="!connected" />

    <template v-else>
      <div v-if="error" class="banner banner-danger" role="alert">{{ error }}</div>

      <div
        v-if="sampleState === 'modelChanged'"
        class="banner banner-warning"
        role="alert"
      >
        <span>{{ copy.glass.states.modelChanged }}</span>
        <button type="button" class="btn btn-xs" @click="resetReference">
          <RotateCcw :size="12" aria-hidden="true" />
          {{ copy.glass.newReference }}
        </button>
      </div>

      <div
        v-else-if="pendingCapture || captureTimedOut || (sampleState !== 'ok' && snapshot)"
        class="banner"
        :class="sampleState === 'saturated' || captureTimedOut ? 'banner-warning' : 'banner-info'"
      >
        <span>{{ stateMessage }}</span>
      </div>

      <!-- Two-step workflow strip -->
      <section class="step-strip" aria-label="Glass measurement workflow">
        <div class="step-card" :data-active="stage === 'reference'" :data-done="stage === 'live'">
          <div class="step-head">
            <span class="step-num mono">01</span>
            <strong>{{ copy.glass.step1Title }}</strong>
            <span v-if="stage === 'live' && snapshot?.reference" class="badge badge-success mono">
              {{ formatNumber(snapshot.reference.lux, snapshot.reference.lux >= 100 ? 1 : 2, ' lx') }}
            </span>
          </div>
          <p>{{ copy.glass.step1Desc }}</p>
        </div>

        <div class="step-card" :data-active="stage === 'live'">
          <div class="step-head">
            <span class="step-num mono">02</span>
            <strong>{{ copy.glass.step2Title }}</strong>
            <span v-if="stage === 'live' && snapshot?.live" class="badge mono">
              {{ formatNumber(snapshot.live.lux, snapshot.live.lux >= 100 ? 1 : 2, ' lx') }}
            </span>
          </div>
          <p>{{ copy.glass.step2Desc }}</p>
          <template v-if="stage === 'live'">
            <p class="step-instruction" role="status">{{ isHeld ? copy.glass.step2HeldHint : copy.glass.step2LiveHint }}</p>
            <button
              type="button"
              class="btn btn-primary"
              :disabled="!isHeld && (!liveSnapshot?.metrics || sampleState !== 'ok')"
              @click="toggleHold"
            >
              <component :is="isHeld ? Play : Pause" :size="14" aria-hidden="true" />
              {{ isHeld ? copy.glass.resume : copy.glass.hold }}
            </button>
          </template>
        </div>
      </section>

      <!-- Stage 01: Reference preview telemetry -->
      <section v-if="stage === 'reference'" class="kpi-grid">
        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.glass.refLuxLabel }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(snapshot?.live?.lux, snapshot?.live && snapshot.live.lux >= 100 ? 1 : 2) }}<span v-if="snapshot?.live" class="kpi-unit">lx</span>
          </div>
          <div class="kpi-meta"><span>{{ copy.glass.noGlassHint }}</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.glass.nirSignalLabel }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(snapshot?.live?.nirCounts, 0) }}<span v-if="snapshot?.live" class="kpi-unit">cnt</span>
          </div>
          <div class="kpi-meta">
            <span>{{ snapshot?.live && snapshot.live.nirCounts >= 20 ? copy.glass.signalReady : copy.glass.signalLowHint }}</span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.glass.uvSignalLabel }}</span></div>
          <div class="kpi-value">
            {{ snapshot?.live?.uvValid ? formatNumber(snapshot.live.uvCounts, 0) : '—' }}<span v-if="snapshot?.live?.uvValid && snapshot.live.uvCounts != null" class="kpi-unit">cnt</span>
          </div>
          <div class="kpi-meta">
            <span>
              {{
                !snapshot?.uvAvailable
                  ? copy.glass.uvUnavailable
                  : snapshot?.live?.uvValid && (snapshot.live.uvCounts ?? 0) >= 20
                    ? copy.glass.signalReady
                    : copy.glass.signalLowHint
              }}
            </span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.glass.modelCalLabel }}</span></div>
          <div class="kpi-value mono">
            {{ snapshot?.live ? `#${snapshot.live.calibrationId}` : '—' }}
          </div>
          <div class="kpi-meta">
            <span class="mono">{{ snapshot?.live ? `Model ${snapshot.live.modelId}` : copy.glass.waitingSignalShort }}</span>
          </div>
        </article>
      </section>

      <!-- Stage 02: Five optical glass comparison metrics -->
      <section v-else class="glass-kpi-grid">
        <article class="kpi-card kpi-highlight">
          <div class="kpi-label">
            <span class="kpi-label-left">VLT · {{ copy.glass.vltLabel }}</span>
          </div>
          <div class="kpi-value">{{ formatPercent(metrics?.vltPercent) }}</div>
          <div class="kpi-meta">
            <span class="mono">
              {{
                snapshot?.reference && snapshot?.live
                  ? `${formatNumber(snapshot.live.lux, 1)} / ${formatNumber(snapshot.reference.lux, 1)} lx`
                  : copy.glass.vltSub
              }}
            </span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left">IRR855 · {{ copy.glass.irrLabel }}</span>
          </div>
          <div class="kpi-value">{{ formatPercent(metrics?.irr855Percent) }}</div>
          <div class="kpi-meta">
            <span>
              {{ metrics && metrics.irr855Percent == null ? copy.glass.signalLowHint : copy.glass.irrSub }}
            </span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left">UVR · {{ copy.glass.uvrLabel }}</span>
          </div>
          <div class="kpi-value">{{ formatPercent(metrics?.uvrPercent) }}</div>
          <div class="kpi-meta">
            <span>
              {{
                !snapshot?.uvAvailable
                  ? copy.glass.uvUnavailable
                  : metrics && metrics.uvrPercent == null
                    ? copy.glass.signalLowHint
                    : copy.glass.uvrSub
              }}
            </span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left">BLR · {{ copy.glass.blrLabel }}</span>
          </div>
          <div class="kpi-value">{{ formatPercent(metrics?.blrPercent) }}</div>
          <div class="kpi-meta"><span>{{ copy.glass.blrSub }}</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left">du′v′ · {{ copy.glass.duvLabel }}</span>
          </div>
          <div class="kpi-value">
            {{ metrics ? formatFixed(metrics.deltaUv, 4) : '—' }}
          </div>
          <div class="kpi-meta"><span>{{ copy.glass.duvSub }}</span></div>
        </article>
      </section>

      <!-- Co-scaled Spectrum Overlay Plot -->
      <section class="panel">
        <header class="panel-header">
          <div class="panel-title-group">
            <h2 class="panel-title">{{ copy.glass.chartTitle }}</h2>
            <p class="panel-subtitle">
              {{ stage === 'live' ? copy.glass.chartSubLive : copy.glass.chartSubRef }}
            </p>
          </div>
          <div class="panel-actions">
            <div v-if="stage === 'live'" class="trace-legend">
              <span class="legend-item">
                <span class="legend-dash" aria-hidden="true"></span>
                {{ copy.glass.refTraceLabel }}
              </span>
              <span class="legend-item">
                <span class="legend-solid" aria-hidden="true"></span>
                {{ copy.glass.glassTraceLabel }}
              </span>
            </div>
            <span v-if="metrics" class="badge mono">
              {{ copy.glass.scaleRatio }} {{ metrics.scaleRatio.toFixed(3) }}×
            </span>
            <span v-if="snapshot?.live" class="badge mono">
              {{ formatNumber(snapshot.live.timestampMs, 0, ' ms') }}
            </span>
          </div>
        </header>

        <div class="plot-well">
          <MeasurementChart
            kind="firmwareSpectrum"
            :points="snapshot?.livePoints ?? []"
            :reference-points="snapshot?.referencePoints ?? []"
            :reference-label="copy.glass.refTraceLabel"
            :primary-label="stage === 'live' ? copy.glass.glassTraceLabel : copy.glass.previewTraceLabel"
            :theme="theme"
            :x-label="copy.spectrum.wavelength"
            :y-label="copy.glass.sharedAxisLabel"
          />
          <div v-if="!hasChartData" class="plot-overlay">
            <div class="plot-overlay-card">
              <strong>{{ stateMessage }}</strong>
              <p>{{ copy.glass.emptyHint }}</p>
            </div>
          </div>
        </div>

        <details v-if="tableRows.length" class="data-disclosure">
          <summary>
            <span>{{ copy.glass.tableTitle }} ({{ tableRows.length }} {{ copy.spectrum.sampleCountUnit }})</span>
            <ChevronRight :size="14" class="disclosure-chevron" aria-hidden="true" />
          </summary>
          <div class="table-scroll">
            <table class="data-table">
              <thead>
                <tr>
                  <th>{{ copy.spectrum.wavelength }}</th>
                  <th v-if="stage === 'live'">{{ copy.glass.refTraceLabel }}</th>
                  <th>{{ stage === 'live' ? copy.glass.glassTraceLabel : copy.glass.previewTraceLabel }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="row in tableRows" :key="row.nm">
                  <td>{{ row.nm }} nm</td>
                  <td v-if="stage === 'live'">{{ row.refVal != null ? row.refVal.toFixed(4) : '—' }}</td>
                  <td>{{ row.liveVal != null ? row.liveVal.toFixed(4) : '—' }}</td>
                </tr>
              </tbody>
            </table>
          </div>
        </details>
      </section>

      <div class="banner">{{ copy.glass.disclaimer }}</div>
    </template>
  </div>
</template>

<style scoped>
.step-strip {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 10px;
}

.step-card {
  padding: 12px 14px;
  border-radius: var(--radius-md);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  display: flex;
  flex-direction: column;
  gap: 5px;
  transition: border-color 0.16s ease, background-color 0.16s ease;
}

.step-card[data-active="true"] {
  border-color: var(--accent-border);
  background: var(--accent-soft);
}

.step-card[data-done="true"] {
  border-color: var(--success-border);
}

.step-head {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.step-num {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 20px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-default);
  font-size: 11px;
  font-weight: 700;
  color: var(--text-secondary);
}

.step-card[data-active="true"] .step-num {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--on-accent);
}

.step-card[data-done="true"] .step-num {
  background: var(--success-soft);
  border-color: var(--success-border);
  color: var(--success);
}

.step-head strong {
  font-size: 13px;
  font-weight: 650;
  color: var(--text-primary);
}

.step-card p {
  font-size: 12px;
  color: var(--text-secondary);
  line-height: 1.45;
}

.step-card .step-instruction {
  font-size: 14px;
  font-weight: 600;
  color: var(--text-primary);
}

.step-card .btn {
  align-self: flex-start;
  margin-top: 4px;
}

.glass-kpi-grid {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  gap: 10px;
}

.kpi-highlight {
  border-color: var(--accent-border);
}

.trace-legend {
  display: inline-flex;
  align-items: center;
  gap: 12px;
  font-size: 12px;
  color: var(--text-secondary);
}

.legend-item {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.legend-dash {
  width: 18px;
  height: 0;
  border-top: 2px dashed var(--text-muted);
}

.legend-solid {
  width: 18px;
  height: 3px;
  border-radius: 2px;
  background: linear-gradient(90deg, #7c3aed, #2563eb, #10b981, #eab308, #ef4444);
}

.disclosure-chevron {
  transition: transform 0.15s ease;
}

.data-disclosure[open] .disclosure-chevron {
  transform: rotate(90deg);
}

@media (max-width: 1100px) {
  .glass-kpi-grid {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }
}

@media (max-width: 720px) {
  .step-strip {
    grid-template-columns: minmax(0, 1fr);
  }
  .glass-kpi-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}
</style>
