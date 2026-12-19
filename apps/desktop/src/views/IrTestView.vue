<script setup lang="ts">
import {
  Activity,
  ArrowLeft,
  ChevronDown,
  Download,
  MonitorSmartphone,
  Pause,
  Play,
  Radio,
  RefreshCw,
  RotateCcw,
  SlidersHorizontal,
  TrendingUp,
  Waves,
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
  readDisplayPreference,
  readIrDetection,
  writeDisplayPreference,
  type IrDetectionSnapshot,
} from '../services/desktop'

const { theme } = useAppearance()
const { copy, formatNumber } = useI18n()
const toast = useToast()
const {
  connected,
  pageBusy,
  syncingPage,
  irHighSpeedSupported,
  switchInstrumentPage,
} = useInstrument()

const liveSnapshot = ref<IrDetectionSnapshot | null>(null)
const heldSnapshot = ref<IrDetectionSnapshot | null>(null)
const error = ref('')
const tableOpen = ref(false)

// On-device IR page visibility preference (Runtime 0x88, kind=1, bit0 = hidden)
const deviceIrPref = ref<number | null>(null)
const prefBusy = ref(false)

let pollTimer: ReturnType<typeof setTimeout> | undefined
let queuedReset: 'all' | 'peak' | undefined
let lastSuccessfulRead = 0
const waitingForData = ref(false)
let requestSeq = 0
let prefSeq = 0
let inFlight = false
let isActive = false

const snapshot = computed(() => heldSnapshot.value ?? liveSnapshot.value)
const isHeld = computed(() => heldSnapshot.value != null)
const deviceIrEnabled = computed(() =>
  deviceIrPref.value != null ? (deviceIrPref.value & 1) === 0 : null,
)

const deviceExclusive = computed(() => {
  const s = snapshot.value
  return s?.highSpeed === false && s.deviceIrExclusive
})

const hasExposure = computed(() => {
  const s = snapshot.value
  return Boolean(s && s.gainMilli > 0 && s.integrationUs > 0)
})

const isLegacyMode = computed(() => Boolean(snapshot.value && !snapshot.value.highSpeed))

const statusBadge = computed(() => {
  const s = snapshot.value
  if (isHeld.value) return { label: copy.value.status.held, tone: 'badge-accent' }
  if (error.value) return { label: copy.value.status.failed, tone: 'badge-danger' }
  if (waitingForData.value) return { label: copy.value.ir.statuses.waiting, tone: 'badge-warning' }
  if (deviceExclusive.value) {
    return { label: copy.value.ir.statuses.deviceExclusive, tone: 'badge-warning' }
  }
  if (!s) return { label: copy.value.ir.statuses.settling, tone: '' }
  if (s.stale) return { label: copy.value.ir.statuses.stale, tone: 'badge-warning' }
  if (s.clipped) return { label: copy.value.ir.statuses.saturated, tone: 'badge-warning' }
  if (s.detected) return { label: copy.value.ir.statuses.detected, tone: 'badge-danger' }
  if (s.ready) return { label: copy.value.ir.statuses.listening, tone: 'badge-success' }
  return { label: copy.value.ir.statuses.settling, tone: 'badge-accent' }
})

const signalAlertBadge = computed(() => {
  const s = snapshot.value
  if (!s) return null
  if (s.clipped) return { label: copy.value.ir.statuses.saturated, tone: 'badge-warning' }
  if (s.detected) return { label: copy.value.ir.statuses.detected, tone: 'badge-danger' }
  return null
})

const waveformPoints = computed<[number, number][]>(() =>
  snapshot.value?.history.map((val, idx, history) => [64 - history.length + idx + 1, val]) ?? [],
)

const waveStats = computed(() => {
  const history = snapshot.value?.history
  if (!history?.length) return null
  let min = history[0]
  let max = history[0]
  for (const val of history) {
    if (val < min) min = val
    if (val > max) max = val
  }
  return { min, max, p2p: max - min }
})

const overlayContent = computed(() => {
  if (error.value) {
    return { title: copy.value.status.failed, detail: error.value }
  }
  if (deviceExclusive.value) {
    return {
      title: copy.value.ir.statuses.deviceExclusive,
      detail: copy.value.ir.deviceExclusiveOverlay,
    }
  }
  if (waitingForData.value || !snapshot.value) {
    return { title: copy.value.ir.statuses.waiting, detail: copy.value.ir.waitingHint }
  }
  return {
    title: copy.value.ir.statuses.settling,
    detail: snapshot.value.highSpeed ? copy.value.ir.highSpeedWaveform : copy.value.ir.waveformSub,
  }
})

// >= 4.5:1 contrast on both light (#ffffff -> 5.18:1) and dark (#151d2c -> 8.15:1) surfaces
const irAccentColor = computed(() => (theme.value === 'dark' ? '#fb923c' : '#c2410c'))

const heroValueColor = computed(() => {
  const s = snapshot.value
  if (!s?.ready) return undefined
  if (s.detected) return 'var(--danger)'
  if (s.clipped) return 'var(--warning)'
  return irAccentColor.value
})

async function openDeviceIrPage() {
  const ok = await switchInstrumentPage(12)
  if (ok) {
    void pollIr()
  }
}

async function returnToHostMonitor() {
  const ok = await switchInstrumentPage(0)
  if (ok) {
    void pollIr()
  }
}

async function pollIr(resetMode?: 'all' | 'peak') {
  if (!isActive || !connected.value) return
  if (resetMode) queuedReset = resetMode === 'all' || queuedReset === 'all' ? 'all' : 'peak'
  if (inFlight) return
  inFlight = true
  const ticket = ++requestSeq
  const reset = queuedReset
  queuedReset = undefined
  const started = performance.now()
  try {
    if (ticket !== requestSeq || !connected.value || !isActive) return
    const next = await readIrDetection(reset)
    if (ticket !== requestSeq) return
    irHighSpeedSupported.value = next.highSpeed
    const prev = liveSnapshot.value
    if (
      reset ||
      !prev ||
      prev.highSpeed !== next.highSpeed ||
      prev.timestampMs !== next.timestampMs ||
      prev.flags !== next.flags ||
      prev.stale !== next.stale ||
      prev.deviceIrExclusive !== next.deviceIrExclusive ||
      prev.strength !== next.strength ||
      prev.peak !== next.peak ||
      prev.background !== next.background ||
      prev.history.length !== next.history.length
    ) {
      liveSnapshot.value = next
    }
    lastSuccessfulRead = performance.now()
    waitingForData.value = false
    error.value = ''
  } catch (cause) {
    if (ticket === requestSeq) {
      const msg = String(cause)
      if (msg.includes('rejected (7)')) {
        waitingForData.value = performance.now() - lastSuccessfulRead > 500
        error.value = ''
        if (reset) queuedReset = queuedReset === 'all' || reset === 'all' ? 'all' : 'peak'
      } else {
        waitingForData.value = false
        error.value = msg
      }
    }
  } finally {
    inFlight = false
    if (connected.value && isActive) {
      stopPolling()
      pollTimer = setTimeout(() => void pollIr(), Math.max(10, 80 - (performance.now() - started)))
    }
  }
}

async function loadDeviceIrPref() {
  if (!connected.value) return
  const ticket = ++prefSeq
  try {
    const val = await readDisplayPreference(1)
    if (ticket === prefSeq && connected.value) {
      deviceIrPref.value = val
    }
  } catch {
    if (ticket === prefSeq) {
      deviceIrPref.value = null
    }
  }
}

async function toggleDeviceIrPage() {
  if (!connected.value || prefBusy.value || deviceIrPref.value == null) return
  const ticket = ++prefSeq
  prefBusy.value = true
  const nextPref = deviceIrPref.value ^ 1
  try {
    const saved = await writeDisplayPreference(1, nextPref)
    if (ticket !== prefSeq || !connected.value) return
    deviceIrPref.value = saved
    toast.success(copy.value.ir.deviceIrSaved)
  } catch (cause) {
    if (ticket === prefSeq) {
      toast.error(String(cause))
    }
  } finally {
    if (ticket === prefSeq) {
      prefBusy.value = false
    }
  }
}

function toggleHold() {
  if (heldSnapshot.value) {
    heldSnapshot.value = null
  } else if (liveSnapshot.value) {
    heldSnapshot.value = liveSnapshot.value
  }
}

function resetPeak() {
  if (heldSnapshot.value) {
    heldSnapshot.value = { ...heldSnapshot.value, peak: 0 }
  }
  void pollIr('peak')
}

function resetBaseline() {
  heldSnapshot.value = null
  void pollIr('all')
}

function exportCsv() {
  const s = snapshot.value
  if (!s || !waveformPoints.value.length) return
  const lines = [
    `# source,${s.highSpeed ? 'device-2ms-0x69' : 'host-spectral-0x5E:1'}`,
    `# held,${isHeld.value}`,
    `# timestamp_ms,${s.timestampMs}`,
    `# gain_x,${s.gainMilli > 0 ? (s.gainMilli / 1000).toFixed(2) : ''}`,
    `# integration_ms,${s.integrationUs > 0 ? (s.integrationUs / 1000).toFixed(2) : ''}`,
    `# strength_counts,${s.ready ? s.strength : ''}`,
    `# peak_counts,${s.ready ? s.peak : ''}`,
    `# background_counts,${s.ready ? s.background : ''}`,
    `# detected,${s.detected}`,
    `# clipped,${s.clipped}`,
    'frame,relative_ir_counts',
    ...waveformPoints.value.map(([idx, val]) => `${idx},${val}`),
  ]
  downloadTextFile(
    `tinyspec-ir-${s.timestampMs}.csv`,
    lines.join('\n'),
    'text/csv;charset=utf-8',
  )
  toast.success(copy.value.ir.exported)
}

function startPolling() {
  stopPolling()
  if (!connected.value || !isActive) return
  void loadDeviceIrPref()
  void pollIr()
}

function stopPolling() {
  if (pollTimer !== undefined) {
    clearTimeout(pollTimer)
    pollTimer = undefined
  }
}

watch(connected, (isConn) => {
  requestSeq += 1
  prefSeq += 1
  queuedReset = undefined
  lastSuccessfulRead = performance.now()
  waitingForData.value = false
  prefBusy.value = false
  if (!isConn) {
    stopPolling()
    liveSnapshot.value = null
    heldSnapshot.value = null
    deviceIrPref.value = null
    error.value = ''
    tableOpen.value = false
  } else if (isActive) {
    startPolling()
  }
})

onActivated(() => {
  isActive = true
  lastSuccessfulRead = performance.now()
  startPolling()
})

onDeactivated(() => {
  isActive = false
  queuedReset = undefined
  requestSeq += 1
  prefSeq += 1
  prefBusy.value = false
  stopPolling()
})

onUnmounted(() => {
  isActive = false
  stopPolling()
})
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.ir }}</h1>
        <p>{{ copy.viewDescriptions.ir }}</p>
      </div>
      <div v-if="connected" class="panel-actions">
        <span v-if="syncingPage" class="badge badge-accent">{{ copy.connection.syncingPage }}</span>
        <button
          type="button"
          class="btn"
          :class="isHeld ? 'btn-soft' : ''"
          :disabled="!liveSnapshot && !heldSnapshot"
          :aria-pressed="isHeld"
          @click="toggleHold"
        >
          <component :is="isHeld ? Play : Pause" :size="14" aria-hidden="true" />
          {{ isHeld ? copy.ir.resume : copy.ir.hold }}
        </button>
        <button
          type="button"
          class="btn"
          :disabled="!snapshot || deviceExclusive"
          @click="resetPeak"
        >
          <RotateCcw :size="14" aria-hidden="true" />
          {{ copy.ir.resetPeak }}
        </button>
        <button
          type="button"
          class="btn"
          :disabled="!snapshot || deviceExclusive"
          @click="resetBaseline"
        >
          <RefreshCw :size="14" aria-hidden="true" />
          {{ copy.ir.resetBaseline }}
        </button>
      </div>
    </div>

    <EmptyDeviceState v-if="!connected" />

    <template v-else>
      <div v-if="error" class="banner banner-danger" role="alert">{{ error }}</div>

      <div v-if="deviceExclusive" class="banner banner-warning ir-exclusive-banner" role="status">
        <span class="ir-exclusive-text">{{ copy.ir.devicePageActiveHint }}</span>
        <button
          type="button"
          class="btn btn-sm btn-primary"
          :disabled="pageBusy"
          @click="returnToHostMonitor"
        >
          <ArrowLeft :size="13" aria-hidden="true" />
          {{ copy.ir.resumeHostMonitor }}
        </button>
      </div>

      <!-- Core IR KPI Strip -->
      <section class="kpi-grid" :aria-label="copy.views.ir">
        <article
          class="kpi-card"
          :class="{
            'ir-detected-card': snapshot?.detected,
            'ir-clipped-card': snapshot?.clipped && !snapshot?.detected,
          }"
        >
          <div class="kpi-label">
            <span class="kpi-label-left">
              <Radio :size="14" aria-hidden="true" />
              {{ copy.ir.title }}
            </span>
            <span v-if="signalAlertBadge" class="badge" :class="signalAlertBadge.tone">
              {{ signalAlertBadge.label }}
            </span>
          </div>
          <div class="kpi-value" :style="heroValueColor ? { color: heroValueColor } : undefined">
            {{ snapshot?.ready ? formatNumber(snapshot.strength, 0) : '—' }}<span v-if="snapshot?.ready" class="kpi-unit">counts</span>
          </div>
          <div class="kpi-meta">
            <span>{{ statusBadge.label }}</span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left">
              <TrendingUp :size="14" aria-hidden="true" />
              {{ copy.ir.peak }}
            </span>
          </div>
          <div class="kpi-value">
            {{ snapshot?.ready ? formatNumber(snapshot.peak, 0) : '—' }}<span v-if="snapshot?.ready" class="kpi-unit">counts</span>
          </div>
          <div class="kpi-meta">
            <span v-if="waveStats" class="mono">
              {{ copy.ir.windowRange }} {{ formatNumber(waveStats.min, 0) }} – {{ formatNumber(waveStats.max, 0) }}
            </span>
            <span v-else>{{ copy.ir.peakHint }}</span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left">
              <Waves :size="14" aria-hidden="true" />
              {{ copy.ir.background }}
            </span>
          </div>
          <div class="kpi-value">
            {{ snapshot?.ready ? formatNumber(snapshot.background, 0) : '—' }}<span v-if="snapshot?.ready" class="kpi-unit">counts</span>
          </div>
          <div class="kpi-meta">
            <span v-if="isLegacyMode" class="mono">
              NIR {{ formatNumber(snapshot?.nirCounts, 0) }}
            </span>
            <span v-else-if="snapshot?.highSpeed">{{ copy.ir.adaptiveBaseline }}</span>
            <span v-else>—</span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left">
              <SlidersHorizontal :size="14" aria-hidden="true" />
              {{ copy.ir.gain }} / {{ copy.ir.integration }}
            </span>
          </div>
          <div class="kpi-value">
            {{ hasExposure ? formatNumber(snapshot!.gainMilli / 1000, 1) : '—' }}<span v-if="hasExposure" class="kpi-unit">×</span>
          </div>
          <div class="kpi-meta">
            <span class="mono">
              {{ hasExposure ? formatNumber(snapshot!.integrationUs / 1000, 1, ' ms') : '—' }}<template v-if="isLegacyMode"> · VIS {{ formatNumber(snapshot?.visCounts, 0) }}</template>
            </span>
          </div>
        </article>
      </section>

      <!-- Rolling IR Waveform Panel -->
      <section class="panel" aria-labelledby="ir-waveform-title">
        <header class="panel-header">
          <div class="panel-title-group">
            <div class="panel-title">
              <h2 id="ir-waveform-title">{{ copy.ir.waveformTitle }}</h2>
              <span class="badge" :class="statusBadge.tone">
                <span class="status-dot"></span>
                {{ statusBadge.label }}
              </span>
              <span
                v-if="snapshot"
                class="badge"
                :class="snapshot.highSpeed ? 'badge-accent' : ''"
              >
                {{ snapshot.highSpeed ? copy.ir.highSpeedBadge : copy.ir.hostBadge }}
              </span>
            </div>
            <p class="panel-subtitle">
              {{
                snapshot
                  ? (snapshot.highSpeed ? copy.ir.highSpeedWaveform : copy.ir.waveformSub)
                  : copy.ir.waitingHint
              }}
            </p>
          </div>
          <div class="panel-actions">
            <span v-if="snapshot" class="badge mono">{{ snapshot.history.length }} / 64</span>
            <button
              type="button"
              class="btn btn-sm"
              :disabled="!waveformPoints.length"
              @click="exportCsv"
            >
              <Download :size="13" aria-hidden="true" />
              CSV
            </button>
          </div>
        </header>

        <div class="plot-well">
          <MeasurementChart
            kind="waveform"
            :points="waveformPoints"
            :theme="theme"
            :x-label="copy.ir.sampleIndex"
            :fixed-waveform-length="64"
            :y-label="copy.ir.relativeIr"
            :accent-color="irAccentColor"
          />
          <div v-if="!waveformPoints.length" class="plot-overlay" role="status">
            <div class="plot-overlay-card">
              <strong>{{ overlayContent.title }}</strong>
              <p>{{ overlayContent.detail }}</p>
            </div>
          </div>
        </div>

        <!-- Frame Telemetry Strip -->
        <dl class="telemetry-strip">
          <div class="telemetry-cell">
            <dt>{{ copy.ir.dataSource }}</dt>
            <dd>
              {{
                snapshot
                  ? (snapshot.highSpeed ? copy.ir.sourceHighSpeed : copy.ir.sourceHost)
                  : '—'
              }}
            </dd>
          </div>
          <div class="telemetry-cell">
            <dt>{{ copy.ir.minMax }}</dt>
            <dd class="mono">
              {{ waveStats ? `${formatNumber(waveStats.min, 0)} / ${formatNumber(waveStats.max, 0)}` : '—' }}
            </dd>
          </div>
          <div class="telemetry-cell">
            <dt>{{ copy.ir.peakToPeak }}</dt>
            <dd class="mono">
              {{ waveStats ? formatNumber(waveStats.p2p, 0, ' counts') : '—' }}
            </dd>
          </div>
          <div class="telemetry-cell">
            <dt>{{ copy.spectrum.deviceTime }}</dt>
            <dd class="mono">
              {{ snapshot && snapshot.timestampMs > 0 ? formatNumber(snapshot.timestampMs, 0, ' ms') : '—' }}
            </dd>
          </div>
        </dl>

        <!-- Accessible Numeric Sample Table -->
        <details
          v-if="waveformPoints.length"
          class="data-disclosure"
          :open="tableOpen"
          @toggle="tableOpen = ($event.currentTarget as HTMLDetailsElement).open"
        >
          <summary>
            <span>{{ copy.ir.tableTitle }} · {{ waveformPoints.length }} {{ copy.spectrum.sampleCountUnit }}</span>
            <ChevronDown :size="15" class="chevron" :class="{ rotated: tableOpen }" aria-hidden="true" />
          </summary>
          <div v-if="tableOpen" class="table-scroll">
            <table class="data-table">
              <thead>
                <tr>
                  <th scope="col">{{ copy.ir.sampleIndex }}</th>
                  <th scope="col">{{ copy.ir.relativeIr }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="[idx, val] in waveformPoints" :key="idx">
                  <td>{{ idx }}</td>
                  <td>{{ formatNumber(val, 0) }}</td>
                </tr>
              </tbody>
            </table>
          </div>
        </details>
      </section>

      <!-- On-Device 2 ms IR Test Control -->
      <section class="panel">
        <header class="panel-header">
          <div class="panel-title-group">
            <h2 class="panel-title">{{ copy.ir.deviceCardTitle }}</h2>
            <p class="panel-subtitle">{{ copy.ir.deviceCardDesc }}</p>
          </div>
          <span
            v-if="deviceIrEnabled !== null"
            class="badge"
            :class="deviceIrEnabled ? 'badge-success' : 'badge-warning'"
          >
            {{ deviceIrEnabled ? copy.settings.visible : copy.settings.hidden }}
          </span>
          <span v-else class="badge">{{ copy.ir.deviceBadge }}</span>
        </header>
        <div class="panel-body setting-list">
          <div class="setting-row ir-device-row">
            <div class="setting-info">
              <strong>{{ copy.ir.deviceScreenControl }}</strong>
              <span>{{ copy.ir.deviceScreenControlDesc }}</span>
            </div>
            <div class="panel-actions">
              <button
                type="button"
                class="btn btn-sm"
                :disabled="pageBusy"
                @click="openDeviceIrPage"
              >
                <MonitorSmartphone :size="13" aria-hidden="true" />
                {{ copy.ir.openDevicePage }}
              </button>
              <button
                type="button"
                class="btn btn-sm"
                :disabled="pageBusy"
                @click="returnToHostMonitor"
              >
                <Activity :size="13" aria-hidden="true" />
                {{ copy.ir.returnSpectrumPage }}
              </button>
            </div>
          </div>

          <div v-if="deviceIrEnabled !== null" class="setting-row">
            <div class="setting-info">
              <strong id="ir-device-page-label">{{ copy.ir.enableDeviceIrPage }}</strong>
              <span>{{ copy.ir.enableDeviceIrDesc }}</span>
            </div>
            <button
              type="button"
              role="switch"
              class="switch"
              aria-labelledby="ir-device-page-label"
              :disabled="prefBusy"
              :aria-checked="deviceIrEnabled"
              @click="toggleDeviceIrPage"
            ><span class="switch-thumb"></span></button>
          </div>
        </div>
      </section>
    </template>
  </div>
</template>

<style scoped>
.ir-exclusive-banner {
  align-items: center;
  gap: 14px;
  flex-wrap: wrap;
}

.ir-exclusive-text {
  flex: 1 1 280px;
}

.ir-detected-card {
  border-color: var(--danger);
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--danger) 35%, transparent);
}

.ir-clipped-card {
  border-color: var(--warning);
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--warning) 35%, transparent);
}

.telemetry-strip {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.telemetry-cell {
  padding: 10px 14px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.telemetry-cell + .telemetry-cell {
  border-left: 1px solid var(--border-subtle);
}

.telemetry-cell dt {
  font-size: 11px;
  color: var(--text-muted);
}

.telemetry-cell dd {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
  overflow-wrap: anywhere;
}

.chevron {
  transition: transform 0.15s ease;
}

.rotated {
  transform: rotate(180deg);
}

.ir-device-row {
  flex-wrap: wrap;
}

@media (max-width: 780px) {
  .telemetry-strip {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .telemetry-cell + .telemetry-cell {
    border-left: 0;
  }
  .telemetry-cell {
    border-bottom: 1px solid var(--border-subtle);
  }
}
</style>
