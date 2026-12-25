<script setup lang="ts">
import {
  Activity,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Download,
  Pause,
  Play,
  Square,
  Sun,
  Thermometer,
  Trash2,
  Waves,
} from '@lucide/vue'
import { computed, onActivated, onDeactivated, onMounted, onUnmounted, ref, watch } from 'vue'
import ConfirmDialog from '../components/ConfirmDialog.vue'
import MeasurementChart from '../components/MeasurementChart.vue'
import SpectrumHistoryChart from '../components/SpectrumHistoryChart.vue'
import { useAppearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useSpectrumDisplay } from '../composables/useSpectrumDisplay'
import { useSpectrumRecording, type SpectrumSession } from '../composables/useSpectrumRecording'
import { useToast } from '../composables/useToast'
import { xyToCssColor } from '../services/chromaticityLocus'
import {
  decodeDeviceCalibration,
  downloadTextFile,
  queryDeviceRaw,
  reconstructSpectrumSummaryBatch,
  requestManagement,
  type MetricKind,
  type ReconstructedSummaryItem,
} from '../services/desktop'
import {
  configureDeviceSpectrumRecorder,
  readDeviceSpectrumRecorderStatus,
  readDeviceSpectrumRecords,
  startDeviceSpectrumRecording,
  type SpectrumRecorderStatus,
} from '../services/spectrumRecorder'

const { theme } = useAppearance()
const { copy, intlLocale, formatNumber, formatFixed } = useI18n()
const toast = useToast()
const {
  activeView,
  connected,
  lastConnectedId,
  power,
  spectrum,
  heldFrame,
  visibleFrame,
  stale,
  spectrumPoints,
  rawPoints,
  peakWavelengthNm,
  metrics,
  colorData,
  illuminanceLux,
  illuminanceSource,
  alsData,
  uvData,
  flickerData,
  instrument,
  recorderDownloadActive,
  toggleHold,
} = useInstrument()

const {
  sessions,
  selectedId,
  selected,
  intervalMs,
  recording,
  storageError,
  limitReached,
  canDelete,
  start,
  stop,
  gap,
  accept,
  importDeviceSessions,
  exportSelected,
  deleteSelected,
} = useSpectrumRecording()

const { showNir } = useSpectrumDisplay()
const selectedChartTab = ref<'spectrum' | 'raw'>('spectrum')
const rawFallback = computed(() => Boolean(visibleFrame.value && !spectrumPoints.value.length))
const chartTab = computed({
  get: () => showNir.value || rawFallback.value ? 'raw' : selectedChartTab.value,
  set: tab => { selectedChartTab.value = tab },
})
const displayedPeak = computed(() => {
  if (chartTab.value === 'spectrum') return peakWavelengthNm.value
  if (visibleFrame.value?.flags && (visibleFrame.value.flags & 1)) return null
  const peak = rawPoints.value.reduce<[number, number] | null>(
    (best, point) => !best || point[1] > best[1] ? point : best, null,
  )
  return peak && peak[1] > 0 ? peak[0] : null
})
const tableOpen = ref(false)

function metricStatusText(kind: MetricKind): string {
  const m = metrics.value[kind]
  if (!m) return ''
  if (m.state === 'unsupported' || (m.state === 'sensorError' && m.code === -2)) {
    return copy.value.status.unsupported
  }
  if (m.state === 'sensorError') {
    return m.code === -6 ? copy.value.status.stale : `${copy.value.status.sensorError} (${m.code})`
  }
  return m.flags & 1 ? copy.value.status.saturated : ''
}

const flickerStatusText = computed(() => {
  const err = metricStatusText('flicker')
  if (err) return err
  if (flickerData.value?.legacyStatus != null) return copy.value.metrics.legacyStatus
  const st = flickerData.value?.status
  if (st == null) return ''
  return st === 0 ? copy.value.metrics.estimated : (copy.value.metrics.flickerStates[st] ?? copy.value.status.unsupported)
})

const swatchColor = computed(() => {
  const xy = colorData.value?.xy
  return xy ? xyToCssColor(xy[0], xy[1]) : null
})

const signalBadgeTone = computed(() => {
  if (heldFrame.value) return 'badge-accent'
  if (stale.value) return 'badge-warning'
  if (spectrum.value) return 'badge-success'
  return ''
})

const signalLabel = computed(() => {
  if (heldFrame.value) return copy.value.status.held
  if (stale.value) return copy.value.status.stale
  if (spectrum.value) return copy.value.status.live
  if (connected.value) return copy.value.status.waiting
  return copy.value.status.idle
})

function exportJson() {
  const frame = visibleFrame.value
  if (!frame) return
  const payload = {
    schema: 'tinyspec.snapshot.v1',
    exportedAt: new Date().toISOString(),
    held: Boolean(heldFrame.value),
    device: instrument.value ?? null,
    spectrum: {
      source: 'device-reported',
      timestampMs: frame.timestampMs,
      integrationUs: frame.integrationUs,
      gainMilli: frame.gainMilli,
      flags: frame.flags,
      rawChannels: rawPoints.value.map(([wavelengthNm, counts]) => ({ wavelengthNm, counts })),
      relativeSpectrum: frame.relativeSpectrum ?? null,
    },
    metrics: metrics.value,
  }
  downloadTextFile(
    `tinyspec-frame-${frame.timestampMs}.json`,
    JSON.stringify(payload, null, 2),
    'application/json',
  )
  toast.success(copy.value.spectrum.exported)
}

function exportCsv() {
  const frame = visibleFrame.value
  if (!frame) return
  const isRaw = chartTab.value === 'raw'
  if (!isRaw && !spectrumPoints.value.length) return
  const rows = isRaw
    ? ['wavelength_nm,raw_counts', ...rawPoints.value.map(([nm, c]) => `${nm},${c}`)]
    : ['wavelength_nm,relative_intensity', ...spectrumPoints.value.map(([nm, v]) => `${nm},${v.toFixed(6)}`)]
  downloadTextFile(
    `tinyspec-${isRaw ? 'raw' : 'spectrum'}-${frame.timestampMs}.csv`,
    rows.join('\n'),
    'text/csv;charset=utf-8',
  )
  toast.success(copy.value.spectrum.exported)
}

// Instrument autonomous spectrum recorder (0x82)
const deviceBusy = ref(false)
const deviceDownloadProgress = ref<{ loaded: number; total: number } | null>(null)
const deviceSupported = ref<boolean | null>(null)
const deviceStatus = ref<SpectrumRecorderStatus | null>(null)
const deviceCalibrationFactors = ref<number[] | null>(null)
const deviceAccepted = ref(false)
const deviceRecordError = ref('')
const deviceIntervalDraft = ref(60)
const deviceFlushDraft = ref(4)
const confirmDeviceStartOpen = ref(false)
let deviceOperation = 0
let probeOperation = 0
let isActive = false

const deviceUsbBlocked = computed(() =>
  Boolean(power.value?.usb || instrument.value?.transport === 'USB'),
)

const deviceStoragePercent = computed(() => {
  const status = deviceStatus.value
  if (!status || status.capacity <= 0) return 0
  return Math.min(100, Math.round((status.records / status.capacity) * 100))
})

async function loadDeviceCalibration(stillCurrent: () => boolean) {
  try {
    const raw = await queryDeviceRaw('calibration')
    if (!stillCurrent()) return
    deviceCalibrationFactors.value = decodeDeviceCalibration(raw)?.factors ?? null
  } catch {
    if (stillCurrent()) deviceCalibrationFactors.value = null
  }
}

async function probeDeviceRecorder() {
  const probeTicket = ++probeOperation
  deviceSupported.value = null
  deviceStatus.value = null
  deviceCalibrationFactors.value = null
  const id = lastConnectedId.value
  const serial = instrument.value?.serialNumber
  if (!connected.value || !id) return
  const stillCurrent = () =>
    probeTicket === probeOperation && isActive && connected.value && id === lastConnectedId.value && instrument.value?.serialNumber === serial
  void loadDeviceCalibration(stillCurrent)
  try {
    const caps = await requestManagement({ action: 'capabilities' })
    if (!stillCurrent()) return
    const hasRecorder = caps.byteLength >= 4 && Boolean(caps.getUint32(0, true) & 2)
    if (!hasRecorder) {
      deviceSupported.value = false
      return
    }
    const status = await readDeviceSpectrumRecorderStatus()
    if (!stillCurrent()) return
    deviceSupported.value = true
    deviceStatus.value = status
    deviceIntervalDraft.value = status.intervalSeconds
    deviceFlushDraft.value = status.flushSamples
  } catch {
    if (stillCurrent()) deviceSupported.value = false
  }
}

async function saveDeviceRecorderConfig() {
  if (!connected.value || deviceSupported.value !== true || deviceBusy.value || recording.value) return
  const ticket = ++deviceOperation
  const id = lastConnectedId.value
  const active = () => ticket === deviceOperation && connected.value && lastConnectedId.value === id
  deviceBusy.value = true
  deviceRecordError.value = ''
  try {
    const verified = await configureDeviceSpectrumRecorder(deviceIntervalDraft.value, deviceFlushDraft.value)
    if (!active()) return
    deviceStatus.value = verified
    deviceIntervalDraft.value = verified.intervalSeconds
    deviceFlushDraft.value = verified.flushSamples
    toast.success(copy.value.spectrum.deviceRecorderSaved)
  } catch (cause) {
    if (active()) deviceRecordError.value = String(cause)
  } finally {
    if (ticket === deviceOperation) {
      deviceBusy.value = false
      deviceDownloadProgress.value = null
      recorderDownloadActive.value = false
    }
  }
}

async function readDeviceHistory() {
  if (!connected.value || deviceSupported.value !== true || deviceBusy.value || recording.value) return
  const ticket = ++deviceOperation
  const id = lastConnectedId.value
  const identity = instrument.value?.serialNumber ?? id
  const active = () => ticket === deviceOperation && connected.value && lastConnectedId.value === id
  deviceBusy.value = true
  deviceDownloadProgress.value = { loaded: 0, total: deviceStatus.value?.records ?? 0 }
  deviceRecordError.value = ''
  recorderDownloadActive.value = true
  try {
    const result = await readDeviceSpectrumRecords(
      active,
      (status) => {
        if (active()) deviceStatus.value = status
      },
      (loaded, total) => {
        if (active()) deviceDownloadProgress.value = { loaded, total }
      },
    )
    if (result && active()) {
      deviceAccepted.value = false
      deviceStatus.value = result.status
      if (result.sessions.size > 0) {
        let calFactors = deviceCalibrationFactors.value
        if (!calFactors) {
          try {
            const rawCal = await queryDeviceRaw('calibration')
            calFactors = decodeDeviceCalibration(rawCal)?.factors ?? null
            if (active()) deviceCalibrationFactors.value = calFactors
          } catch {
            calFactors = null
          }
        }
        const summaries = new Map<number, ReconstructedSummaryItem[]>()
        for (const [bootId, sessionRows] of result.sessions) {
          if (!active()) return
          try {
            const batchResult = await reconstructSpectrumSummaryBatch({
              channelLayout: 'raw18',
              calibrationFactors: calFactors,
              frames: sessionRows.map(r => ({
                channels: r.channels,
                gainMilli: r.gainMilli,
                integrationUs: r.integrationUs,
              })),
            })
            if (batchResult) summaries.set(bootId, batchResult)
          } catch {
            // Host reconstruction is optional; raw channels remain intact.
          }
        }
        if (!active()) return
        importDeviceSessions(identity, result.sessions, calFactors, summaries)
        toast.success(copy.value.spectrum.deviceImported(result.sessions.size, result.records.length))
      } else {
        toast.info(copy.value.spectrum.deviceNoRecords)
      }
    }
  } catch (cause) {
    if (active()) deviceRecordError.value = String(cause)
  } finally {
    if (ticket === deviceOperation) {
      deviceBusy.value = false
      deviceDownloadProgress.value = null
      recorderDownloadActive.value = false
    }
  }
}

async function startDeviceRecording() {
  confirmDeviceStartOpen.value = false
  if (!connected.value || deviceSupported.value !== true || deviceBusy.value || recording.value || deviceUsbBlocked.value) return
  const ticket = ++deviceOperation
  deviceBusy.value = true
  deviceRecordError.value = ''
  try {
    await startDeviceSpectrumRecording()
    if (ticket === deviceOperation) {
      deviceAccepted.value = true
      toast.success(copy.value.spectrum.deviceAccepted)
    }
  } catch (cause) {
    if (ticket === deviceOperation) deviceRecordError.value = String(cause)
  } finally {
    if (ticket === deviceOperation) {
      deviceBusy.value = false
      deviceDownloadProgress.value = null
      recorderDownloadActive.value = false
    }
  }
}

// Studio live continuous monitoring & history playback
const intervalChoices = [2, 5, 10, 30, 60] as const
const page = ref(0)
const pageSize = 50
const recordTableOpen = ref(false)
const confirmDeleteOpen = ref(false)

const totalSamples = computed(() => selected.value?.samples.length ?? 0)
const pageCount = computed(() => Math.ceil(totalSamples.value / pageSize))
const safePage = computed(() => Math.min(page.value, Math.max(0, pageCount.value - 1)))
const rows = computed(() => {
  const samples = selected.value?.samples ?? []
  const startIdx = safePage.value * pageSize
  return samples.slice(startIdx, startIdx + pageSize)
})

const sessionSummary = computed(() => {
  const samples = selected.value?.samples
  if (!samples?.length) return null
  let peakLux: number | null = null
  let cctSum = 0
  let cctCount = 0
  let peakTotalCounts = samples[0].totalCounts
  let peakChannelCount = samples[0].peakCount
  for (const sample of samples) {
    if (sample.lux != null && (peakLux == null || sample.lux > peakLux)) peakLux = sample.lux
    if (sample.cctK != null) {
      cctSum += sample.cctK
      cctCount += 1
    }
    if (sample.totalCounts > peakTotalCounts) peakTotalCounts = sample.totalCounts
    if (sample.peakCount > peakChannelCount) peakChannelCount = sample.peakCount
  }
  const durationMs = selected.value?.source === 'device'
    ? samples[samples.length - 1].at
    : Math.max(0, samples[samples.length - 1].at - samples[0].at)
  return {
    peakLux,
    avgCct: cctCount > 0 ? cctSum / cctCount : null,
    peakTotalCounts,
    peakChannelCount,
    count: samples.length,
    durationMs,
  }
})

watch(selectedId, () => {
  page.value = 0
  recordTableOpen.value = false
})

watch(pageCount, (count) => {
  if (count > 0 && page.value >= count) page.value = count - 1
  if (count === 0) page.value = 0
})

watch(spectrum, (frame) => {
  if (!recording.value || !connected.value || !frame) return
  accept(
    {
      frame,
      lux: illuminanceLux.value,
      cctK: colorData.value?.cctK ?? null,
      ra: colorData.value?.ra ?? null,
      peakNm: peakWavelengthNm.value,
    },
    lastConnectedId.value,
  )
})

watch(lastConnectedId, (id, previous) => {
  if (id !== previous) {
    stop()
    deviceOperation++
    probeOperation++
    deviceBusy.value = false
    deviceAccepted.value = false
    deviceSupported.value = null
    deviceStatus.value = null
    deviceCalibrationFactors.value = null
    deviceRecordError.value = ''
  }
})

watch(connected, (isConn) => {
  if (!isConn) {
    deviceOperation++
    probeOperation++
    deviceBusy.value = false
    deviceDownloadProgress.value = null
    recorderDownloadActive.value = false
    deviceSupported.value = null
    deviceStatus.value = null
    deviceCalibrationFactors.value = null
    deviceRecordError.value = ''
    gap()
  } else {
    deviceAccepted.value = false
    deviceRecordError.value = ''
    if (isActive) void probeDeviceRecorder()
  }
})

function formatSessionOption(session: SpectrumSession): string {
  if (session.source === 'device') {
    return `${copy.value.spectrum.deviceSession} #${session.deviceSessionId} · ${copy.value.spectrum.sampleCount(session.samples.length)}`
  }
  const started = new Date(session.startedAt).toLocaleString(intlLocale.value)
  const intervalSec = Math.round(session.intervalMs / 1000)
  return `${started} · ${intervalSec} s · ${copy.value.spectrum.sampleCount(session.samples.length)}`
}

function formatElapsed(ms: number): string {
  const totalSec = Math.round(ms / 1000)
  const hours = Math.floor(totalSec / 3600)
  const minutes = Math.floor((totalSec % 3600) / 60)
  const seconds = totalSec % 60
  return `+${hours}h ${minutes}m ${seconds}s`
}

function formatDuration(ms: number): string {
  const totalSec = Math.round(ms / 1000)
  if (totalSec < 60) return `${totalSec} s`
  const hours = Math.floor(totalSec / 3600)
  const minutes = Math.floor((totalSec % 3600) / 60)
  const seconds = totalSec % 60
  if (hours > 0) return `${hours}h ${minutes}m`
  return seconds > 0 ? `${minutes}m ${seconds}s` : `${minutes}m`
}

function handleExportSession(format: 'csv' | 'json') {
  if (exportSelected(format)) {
    toast.success(format === 'csv' ? copy.value.spectrum.sessionExportedCsv : copy.value.spectrum.sessionExportedJson)
  }
}

function handleConfirmDelete() {
  confirmDeleteOpen.value = false
  if (deleteSelected()) {
    toast.success(copy.value.spectrum.deletedSession)
  }
}

onMounted(() => {
  isActive = true
  void probeDeviceRecorder()
})

onActivated(() => {
  isActive = true
  void probeDeviceRecorder()
})

onDeactivated(() => {
  isActive = false
  probeOperation++
  if (recording.value) {
    stop()
    toast.info(copy.value.spectrum.stoppedOnLeave)
  }
})

onUnmounted(() => {
  isActive = false
  stop()
})
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.spectrum }}</h1>
        <p>{{ copy.viewDescriptions.spectrum }}</p>
      </div>
    </div>

    <!-- Core 4 KPI telemetry strip -->
    <section class="kpi-grid" :aria-label="copy.views.spectrum">
      <article class="kpi-card">
        <div class="kpi-label">
          <span class="kpi-label-left">
            <Sun :size="14" aria-hidden="true" />
            {{ copy.metrics.illuminance }}
          </span>
          <span v-if="illuminanceSource" class="badge">
            {{ illuminanceSource === 'tcs' ? 'TCS3448' : 'LTR390' }}
          </span>
        </div>
        <div class="kpi-value">
          {{ formatNumber(illuminanceLux, 1) }}<span v-if="illuminanceLux != null" class="kpi-unit">lx</span>
        </div>
        <div class="kpi-meta">
          <span>
            {{
              illuminanceSource === 'tcs'
                ? copy.metrics.tcsLux
                : illuminanceSource === 'ltr'
                  ? copy.metrics.ltrLux
                  : metricStatusText('illuminance') || '—'
            }}
          </span>
          <span class="mono">ALS {{ alsData ? formatNumber(alsData.counts, 0) : '—' }}</span>
        </div>
      </article>

      <article class="kpi-card clickable" tabindex="0" @click="activeView = 'cie'" @keydown.enter="activeView = 'cie'">
        <div class="kpi-label">
          <span class="kpi-label-left">
            <Thermometer :size="14" aria-hidden="true" />
            {{ copy.metrics.cct }}
          </span>
          <span
            v-if="swatchColor"
            class="mini-swatch"
            :style="{ background: swatchColor }"
            :title="copy.cie.measuredColor"
          ></span>
        </div>
        <div class="kpi-value">
          {{ formatNumber(colorData?.cctK, 0) }}<span v-if="colorData?.cctK != null" class="kpi-unit">K</span>
        </div>
        <div class="kpi-meta">
          <span class="mono">
            <template v-if="colorData?.xy">
              x {{ formatFixed(colorData.xy[0], 4) }} · y {{ formatFixed(colorData.xy[1], 4) }}
            </template>
            <template v-else>{{ metricStatusText('color') || '—' }}</template>
          </span>
          <span v-if="colorData?.ra != null" class="badge badge-accent">
            Ra {{ formatNumber(colorData.ra, 1) }}
          </span>
        </div>
      </article>

      <article class="kpi-card clickable" tabindex="0" @click="activeView = 'uv'" @keydown.enter="activeView = 'uv'">
        <div class="kpi-label">
          <span class="kpi-label-left">
            <Waves :size="14" aria-hidden="true" />
            {{ copy.metrics.uv }}
          </span>
          <span v-if="uvData?.daylightUvi != null" class="badge badge-warning">
            UVI {{ formatNumber(uvData.daylightUvi, 1) }}
          </span>
        </div>
        <div class="kpi-value">
          {{ formatNumber(uvData?.counts, 0) }}<span v-if="uvData" class="kpi-unit">{{ copy.metrics.uvCounts }}</span>
        </div>
        <div class="kpi-meta">
          <span v-if="uvData" class="mono">
            {{ formatNumber(uvData.integrationUs / 1000, 1, ' ms') }} · {{ formatNumber(uvData.gainMilli / 1000, 1, '×') }}
          </span>
          <span v-else>{{ metricStatusText('ultraviolet') || '—' }}</span>
        </div>
      </article>

      <article class="kpi-card clickable" tabindex="0" @click="activeView = 'flicker'" @keydown.enter="activeView = 'flicker'">
        <div class="kpi-label">
          <span class="kpi-label-left">
            <Activity :size="14" aria-hidden="true" />
            {{ copy.metrics.flicker }}
          </span>
          <span v-if="flickerData?.modulationPercent != null" class="badge">
            {{ formatNumber(flickerData.modulationPercent, 1, '%') }}
          </span>
        </div>
        <div class="kpi-value">
          <template v-if="flickerData?.legacyStatus != null">
            0x{{ flickerData.legacyStatus.toString(16) }}
          </template>
          <template v-else>
            {{ formatNumber(flickerData?.frequencyHz, 1) }}<span v-if="flickerData?.frequencyHz != null" class="kpi-unit">Hz</span>
          </template>
        </div>
        <div class="kpi-meta">
          <span>{{ flickerStatusText || '—' }}</span>
        </div>
      </article>
    </section>

    <!-- Primary Spectral Workbench -->
    <section class="panel" aria-labelledby="workbench-title">
      <header class="panel-header">
        <div class="panel-title-group">
          <div class="panel-title">
            <h2 id="workbench-title">{{ copy.spectrum.title }}</h2>
            <span class="badge" :class="signalBadgeTone">
              <span class="status-dot"></span>
              {{ signalLabel }}
            </span>
            <span v-if="visibleFrame && (visibleFrame.flags & 1)" class="badge badge-warning">
              {{ copy.status.saturated }}
            </span>
          </div>
          <p class="panel-subtitle">
            <template v-if="chartTab === 'spectrum'">{{ copy.spectrum.firmwareEstimate }}</template>
            <template v-else>{{ copy.spectrum.deviceReported }} · {{ rawFallback ? copy.spectrum.noEstimate : showNir ? copy.spectrum.nirRangeNote : copy.spectrum.nirNote }}</template>
          </p>
        </div>

        <div class="panel-actions">
          <div class="segmented" role="tablist">
            <button
              type="button"
              role="tab"
              :aria-selected="chartTab === 'spectrum'"
              :disabled="showNir || rawFallback"
              @click="chartTab = 'spectrum'"
            >{{ copy.spectrum.instrumentSpd }}</button>
            <button
              type="button"
              role="tab"
              :aria-selected="chartTab === 'raw'"
              :disabled="showNir"
              @click="chartTab = 'raw'"
            >{{ copy.spectrum.rawChannels }}</button>
          </div>

          <button
            type="button"
            class="btn btn-sm"
            :class="heldFrame ? 'btn-soft' : ''"
            :disabled="!spectrum && !heldFrame"
            :aria-pressed="Boolean(heldFrame)"
            @click="toggleHold"
          >
            <component :is="heldFrame ? Play : Pause" :size="13" aria-hidden="true" />
            {{ heldFrame ? copy.spectrum.resume : copy.spectrum.hold }}
          </button>

          <button type="button" class="btn btn-sm" :disabled="!visibleFrame || (chartTab === 'spectrum' && !spectrumPoints.length)" @click="exportCsv">
            <Download :size="13" aria-hidden="true" />
            CSV
          </button>
          <button type="button" class="btn btn-sm" :disabled="!visibleFrame" @click="exportJson">
            <Download :size="13" aria-hidden="true" />
            JSON
          </button>
        </div>
      </header>

      <div class="plot-well">
        <MeasurementChart
          v-if="chartTab === 'spectrum'"
          kind="firmwareSpectrum"
          :points="spectrumPoints"
          :peak-nm="peakWavelengthNm"
          :theme="theme"
          :x-label="copy.spectrum.wavelength"
          :y-label="copy.spectrum.relativeIntensity"
        />
        <MeasurementChart
          v-else
          :kind="showNir || rawFallback ? 'rawSpectrum' : 'raw'"
          :points="rawPoints"
          :peak-nm="showNir || rawFallback ? displayedPeak : null"
          :theme="theme"
          :x-label="copy.spectrum.nominalWavelength"
          :y-label="copy.spectrum.counts"
        />

        <div
          v-if="(chartTab === 'spectrum' && !spectrumPoints.length) || (chartTab === 'raw' && !rawPoints.length)"
          class="plot-overlay"
          role="status"
        >
          <div class="plot-overlay-card">
            <strong>
              {{
                visibleFrame
                  ? copy.spectrum.noEstimate
                  : connected
                    ? copy.spectrum.waitingSpectrum
                    : copy.status.idle
              }}
            </strong>
            <p v-if="!connected">{{ copy.spectrum.idleSpectrum }}</p>
          </div>
        </div>
      </div>

      <!-- Frame Telemetry Strip -->
      <dl class="telemetry-strip">
        <div class="telemetry-cell">
          <dt>{{ copy.spectrum.peakWavelength }}</dt>
          <dd class="mono">{{ displayedPeak != null ? `${displayedPeak} nm` : '—' }}</dd>
        </div>
        <div class="telemetry-cell">
          <dt>{{ copy.spectrum.exposure }}</dt>
          <dd class="mono">{{ visibleFrame ? formatNumber(visibleFrame.integrationUs / 1000, 2, ' ms') : '—' }}</dd>
        </div>
        <div class="telemetry-cell">
          <dt>{{ copy.spectrum.gain }}</dt>
          <dd class="mono">{{ visibleFrame ? formatNumber(visibleFrame.gainMilli / 1000, 2, '×') : '—' }}</dd>
        </div>
        <div class="telemetry-cell">
          <dt>{{ copy.spectrum.channels }}</dt>
          <dd class="mono">{{ visibleFrame ? visibleFrame.counts.length : '—' }}</dd>
        </div>
        <div class="telemetry-cell">
          <dt>{{ copy.spectrum.deviceTime }}</dt>
          <dd class="mono">{{ visibleFrame ? formatNumber(visibleFrame.timestampMs, 0, ' ms') : '—' }}</dd>
        </div>
      </dl>

      <!-- Accessible Numeric Table -->
      <details
        v-if="(chartTab === 'spectrum' ? spectrumPoints.length : rawPoints.length) > 0"
        class="data-disclosure"
        :open="tableOpen"
        @toggle="tableOpen = ($event.currentTarget as HTMLDetailsElement).open"
      >
        <summary>
          <span>
            {{ chartTab === 'spectrum' ? copy.spectrum.tableTitle : copy.spectrum.rawTableTitle }}
            · {{ chartTab === 'spectrum' ? spectrumPoints.length : rawPoints.length }} {{ copy.spectrum.sampleCountUnit }}
          </span>
          <ChevronDown :size="15" :class="{ rotated: tableOpen }" aria-hidden="true" />
        </summary>
        <div v-if="tableOpen" class="table-scroll">
          <table class="data-table">
            <thead>
              <tr>
                <th scope="col">
                  {{ chartTab === 'spectrum' ? copy.spectrum.wavelength : copy.spectrum.nominalWavelength }}
                </th>
                <th scope="col">
                  {{ chartTab === 'spectrum' ? copy.spectrum.relativeIntensity : copy.spectrum.counts }}
                </th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="[nm, val] in (chartTab === 'spectrum' ? spectrumPoints : rawPoints)"
                :key="nm"
              >
                <td>{{ nm }}</td>
                <td>{{ chartTab === 'spectrum' ? formatFixed(val, 4) : formatNumber(val, 0) }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </details>
    </section>

    <!-- Instrument Autonomous Low-Power Spectrum Recorder -->
    <section class="panel">
      <header class="panel-header">
        <div class="panel-title-group">
          <h2 class="panel-title">{{ copy.spectrum.deviceRecordTitle }}</h2>
          <p class="panel-subtitle">{{ copy.spectrum.deviceRecordHint }}</p>
        </div>
        <div class="panel-actions">
          <button
            type="button"
            class="btn"
            :disabled="!connected || deviceSupported !== true || recording || deviceBusy || deviceAccepted"
            @click="readDeviceHistory"
          >
            <Download :size="14" aria-hidden="true" />
            {{ copy.spectrum.deviceRead }}
          </button>
          <button
            type="button"
            class="btn btn-primary"
            :disabled="!connected || deviceSupported !== true || recording || deviceBusy || deviceAccepted || deviceUsbBlocked"
            @click="confirmDeviceStartOpen = true"
          >
            <Play :size="14" aria-hidden="true" />
            {{ copy.spectrum.deviceStart }}
          </button>
        </div>
      </header>

      <div class="panel-body device-record-body">
        <div v-if="deviceAccepted" class="banner banner-info" role="status">{{ copy.spectrum.deviceAccepted }}</div>
        <div v-else-if="deviceBusy" class="download-progress-box" role="status">
          <div class="download-progress-head">
            <span>
              {{
                deviceDownloadProgress && deviceDownloadProgress.total > 0
                  ? copy.spectrum.deviceReadingProgress(deviceDownloadProgress.loaded, deviceDownloadProgress.total)
                  : copy.spectrum.deviceReading
              }}
            </span>
            <span v-if="deviceDownloadProgress && deviceDownloadProgress.total > 0" class="mono">
              {{ Math.min(100, Math.round((deviceDownloadProgress.loaded / deviceDownloadProgress.total) * 100)) }}%
            </span>
          </div>
          <div class="storage-bar">
            <div
              class="storage-fill"
              :style="{
                width: `${deviceDownloadProgress && deviceDownloadProgress.total > 0
                  ? Math.min(100, Math.round((deviceDownloadProgress.loaded / deviceDownloadProgress.total) * 100))
                  : 0}%`,
              }"
            ></div>
          </div>
        </div>
        <div v-else-if="deviceRecordError" class="banner banner-warning" role="alert">{{ deviceRecordError }}</div>
        <template v-else-if="connected && deviceSupported === true && deviceStatus">
          <p class="panel-subtitle mono">
            {{ copy.spectrum.deviceStorageStatus(deviceStatus.records, deviceStatus.capacity, deviceStatus.retentionSeconds, deviceStatus.intervalSeconds) }}
          </p>
          <div class="storage-bar">
            <div class="storage-fill" :style="{ width: `${deviceStoragePercent}%` }"></div>
          </div>
          <form class="form-inline" @submit.prevent="saveDeviceRecorderConfig">
            <label class="field">
              <span class="field-label">{{ copy.spectrum.deviceRecorderInterval }}</span>
              <input
                v-model.number="deviceIntervalDraft"
                type="number"
                min="1"
                max="86400"
                required
                class="input mono"
                :disabled="deviceBusy || recording"
              />
            </label>
            <label class="field">
              <span class="field-label">{{ copy.spectrum.deviceRecorderFlush }}</span>
              <input
                v-model.number="deviceFlushDraft"
                type="number"
                min="1"
                max="8"
                required
                class="input mono"
                :disabled="deviceBusy || recording"
              />
            </label>
            <button type="submit" class="btn btn-sm" :disabled="deviceBusy || recording">
              {{ copy.spectrum.deviceSaveRecorder }}
            </button>
          </form>
          <p class="panel-subtitle">
            {{ deviceUsbBlocked ? copy.spectrum.deviceUsbBlocked : copy.spectrum.deviceRequirement }}
          </p>
        </template>
        <p v-else class="panel-subtitle">
          {{ !connected ? copy.spectrum.deviceRequirement : deviceSupported === false ? copy.spectrum.deviceUnsupported : copy.spectrum.deviceRequirement }}
        </p>
      </div>
    </section>

    <!-- Studio Live Continuous Monitoring & Saved History -->
    <section class="panel">
      <header class="panel-header">
        <div class="panel-title-group">
          <div class="panel-title">
            <h2>{{ copy.spectrum.recordTitle }}</h2>
            <span class="badge" :class="recording ? 'badge-success' : ''" role="status">
              <span class="status-dot"></span>
              {{ recording ? copy.spectrum.recording : copy.spectrum.recordIdle }}
            </span>
          </div>
          <p class="panel-subtitle">{{ copy.spectrum.recordHint }}</p>
        </div>
        <div class="panel-actions">
          <button
            v-if="recording"
            type="button"
            class="btn btn-danger"
            @click="stop"
          >
            <Square :size="13" aria-hidden="true" />
            {{ copy.spectrum.stopRecording }}
          </button>
          <button
            v-else
            type="button"
            class="btn btn-primary"
            :disabled="!connected || !spectrum || deviceBusy || deviceAccepted"
            @click="start(lastConnectedId, spectrum?.timestampMs, deviceCalibrationFactors)"
          >
            <Play :size="14" aria-hidden="true" />
            {{ copy.spectrum.startRecording }}
          </button>
        </div>
      </header>

      <div class="panel-body record-body">
        <div v-if="storageError || limitReached" class="banner banner-warning" role="alert">
          {{ storageError ? copy.spectrum.storageError : copy.spectrum.limitReached }}
        </div>

        <div class="record-toolbar">
          <div class="field">
            <span class="field-label">{{ copy.spectrum.interval }}</span>
            <div class="segmented" role="group" :aria-label="copy.spectrum.interval">
              <button
                v-for="seconds in intervalChoices"
                :key="seconds"
                type="button"
                :disabled="recording"
                :aria-pressed="intervalMs === seconds * 1000"
                @click="intervalMs = seconds * 1000"
              >{{ seconds }} s</button>
            </div>
          </div>

          <div class="field record-session-field">
            <label class="field-label" for="spectrum-session-select">{{ copy.spectrum.history }}</label>
            <div class="record-session-row">
              <select
                id="spectrum-session-select"
                v-model="selectedId"
                class="select record-session-select"
                :disabled="!sessions.length"
              >
                <option value="" disabled>{{ copy.spectrum.noSessions }}</option>
                <option v-for="session in sessions" :key="session.id" :value="session.id">
                  {{ formatSessionOption(session) }}
                </option>
              </select>

              <button
                type="button"
                class="btn"
                :disabled="!totalSamples"
                @click="handleExportSession('csv')"
              >
                <Download :size="14" aria-hidden="true" />
                CSV
              </button>

              <button
                type="button"
                class="btn"
                :disabled="!totalSamples"
                @click="handleExportSession('json')"
              >
                <Download :size="14" aria-hidden="true" />
                JSON
              </button>

              <button
                type="button"
                class="btn btn-danger"
                :disabled="!canDelete"
                @click="confirmDeleteOpen = true"
              >
                <Trash2 :size="14" aria-hidden="true" />
                {{ copy.spectrum.deleteSession }}
              </button>
            </div>
          </div>
        </div>

        <div v-if="recording && !totalSamples" class="banner banner-info" role="status">
          {{ copy.spectrum.waitingFirstSample }}
        </div>

        <div v-else-if="!sessions.length" class="record-empty">
          <strong>{{ copy.spectrum.noSessions }}</strong>
          <p>{{ copy.spectrum.emptyHistoryHint }}</p>
        </div>

        <template v-if="sessionSummary && selected">
          <dl class="record-summary">
            <div v-if="sessionSummary.peakLux != null" class="summary-cell">
              <dt>{{ copy.spectrum.peakLux }}</dt>
              <dd class="mono">{{ formatNumber(sessionSummary.peakLux, 1) }} <span class="summary-unit">lx</span></dd>
            </div>
            <div v-else class="summary-cell">
              <dt>{{ copy.spectrum.peakTotalCounts }}</dt>
              <dd class="mono">{{ formatNumber(sessionSummary.peakTotalCounts, 0) }}</dd>
            </div>
            <div v-if="sessionSummary.avgCct != null" class="summary-cell">
              <dt>{{ copy.spectrum.avgCct }}</dt>
              <dd class="mono">{{ formatNumber(sessionSummary.avgCct, 0) }} <span class="summary-unit">K</span></dd>
            </div>
            <div v-else class="summary-cell">
              <dt>{{ copy.spectrum.peakCountLabel }}</dt>
              <dd class="mono">{{ formatNumber(sessionSummary.peakChannelCount, 0) }}</dd>
            </div>
            <div class="summary-cell">
              <dt>{{ copy.spectrum.samplesLabel }}</dt>
              <dd class="mono">{{ copy.spectrum.sampleCount(sessionSummary.count) }}</dd>
            </div>
            <div class="summary-cell">
              <dt>{{ copy.spectrum.durationLabel }}</dt>
              <dd class="mono">{{ formatDuration(sessionSummary.durationMs) }} · {{ Math.round(selected.intervalMs / 1000) }} s</dd>
            </div>
          </dl>

          <SpectrumHistoryChart
            :key="selected.id"
            :samples="selected.samples"
            :interval-ms="selected.intervalMs"
            :relative-time="selected.source === 'device'"
            :wavelength-nm="selected.wavelengthNm"
            :channel-layout="selected.source === 'device' ? 'raw18' : 'ordered12'"
            :calibration-factors="selected.calibrationFactors ?? deviceCalibrationFactors ?? undefined"
            :theme="theme"
          />
        </template>
      </div>

      <details
        v-if="totalSamples > 0"
        :key="selectedId"
        class="data-disclosure"
        :open="recordTableOpen"
        @toggle="recordTableOpen = ($event.currentTarget as HTMLDetailsElement).open"
      >
        <summary>
          <span>{{ copy.spectrum.sampleDetails }} · {{ copy.spectrum.sampleCount(totalSamples) }}</span>
          <ChevronDown :size="15" :class="{ rotated: recordTableOpen }" aria-hidden="true" />
        </summary>
        <div v-if="recordTableOpen">
          <div class="table-scroll">
            <table class="data-table">
              <thead>
                <tr>
                  <th scope="col">{{ copy.spectrum.sampleIndex }}</th>
                  <th scope="col" class="time-cell">{{ selected?.source === 'device' ? copy.spectrum.elapsedTime : copy.spectrum.sampleTime }}</th>
                  <th scope="col">{{ copy.metrics.illuminance }} (lx)</th>
                  <th scope="col">{{ copy.metrics.cct }} (K)</th>
                  <th scope="col">{{ copy.spectrum.peakWavelength }} (nm)</th>
                  <th scope="col">{{ copy.spectrum.totalCountsLabel }}</th>
                  <th scope="col">{{ copy.spectrum.exposure }} (ms)</th>
                  <th scope="col">{{ copy.spectrum.gain }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="(row, index) in rows" :key="`${safePage * pageSize + index}-${row.at}`">
                  <td>{{ safePage * pageSize + index + 1 }}</td>
                  <td class="time-cell">{{ selected?.source === 'device' ? formatElapsed(row.at) : new Date(row.at).toLocaleString(intlLocale) }}</td>
                  <td>{{ formatNumber(row.lux, 1) }}</td>
                  <td>{{ formatNumber(row.cctK, 0) }}</td>
                  <td>{{ row.peakNm != null ? row.peakNm : '—' }}</td>
                  <td>{{ formatNumber(row.totalCounts, 0) }}</td>
                  <td>{{ formatNumber(row.integrationUs / 1000, 2) }}</td>
                  <td>{{ formatNumber(row.gainMilli / 1000, 1, '×') }}</td>
                </tr>
              </tbody>
            </table>
          </div>
          <div v-if="pageCount > 1" class="table-pagination">
            <button
              type="button"
              class="btn btn-sm"
              :disabled="safePage === 0"
              @click="page = Math.max(0, safePage - 1)"
            >
              <ChevronLeft :size="14" aria-hidden="true" />
              {{ copy.spectrum.previous }}
            </button>
            <span class="mono pagination-status">{{ safePage + 1 }} / {{ pageCount }}</span>
            <button
              type="button"
              class="btn btn-sm"
              :disabled="safePage + 1 >= pageCount"
              @click="page = Math.min(pageCount - 1, safePage + 1)"
            >
              {{ copy.spectrum.next }}
              <ChevronRight :size="14" aria-hidden="true" />
            </button>
          </div>
        </div>
      </details>
    </section>

    <ConfirmDialog
      :open="confirmDeviceStartOpen"
      :title="copy.spectrum.deviceStart"
      :body="copy.spectrum.deviceConfirm"
      :confirm-label="copy.spectrum.deviceStart"
      @cancel="confirmDeviceStartOpen = false"
      @confirm="startDeviceRecording"
    />
    <ConfirmDialog
      :open="confirmDeleteOpen"
      :title="copy.spectrum.confirmDeleteTitle"
      :body="copy.spectrum.confirmDeleteBody"
      :confirm-label="copy.spectrum.deleteSession"
      danger
      @cancel="confirmDeleteOpen = false"
      @confirm="handleConfirmDelete"
    />
  </div>
</template>

<style scoped>
.mini-swatch {
  width: 14px;
  height: 14px;
  border-radius: 50%;
  border: 1px solid var(--border-strong);
  flex: none;
}

.telemetry-strip {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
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
}

.rotated {
  transform: rotate(180deg);
}

.device-record-body {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.storage-bar {
  height: 8px;
  border-radius: var(--radius-pill);
  background: var(--bg-surface-alt);
  overflow: hidden;
}

.storage-fill {
  height: 100%;
  background: var(--accent);
  border-radius: var(--radius-pill);
  transition: width 0.2s ease;
}

.download-progress-box {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 10px 12px;
  border-radius: var(--radius-md);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
}

.download-progress-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 12.5px;
  color: var(--text-primary);
}

.form-inline {
  display: flex;
  align-items: flex-end;
  gap: 12px;
  flex-wrap: wrap;
}

.record-body {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.record-toolbar {
  display: flex;
  align-items: flex-end;
  gap: 16px;
  flex-wrap: wrap;
}

.record-session-field {
  flex: 1;
  min-width: 260px;
}

.record-session-row {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.record-session-select {
  flex: 1;
  min-width: 200px;
}

.record-empty {
  padding: 20px 16px;
  border-radius: var(--radius-md);
  border: 1px dashed var(--border-default);
  background: var(--bg-well);
  text-align: center;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.record-empty strong {
  font-size: 13.5px;
  font-weight: 620;
  color: var(--text-primary);
}

.record-empty p {
  font-size: 12.5px;
  color: var(--text-muted);
}

.record-summary {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
  background: var(--bg-surface-alt);
  overflow: hidden;
}

.summary-cell {
  padding: 10px 14px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.summary-cell + .summary-cell {
  border-left: 1px solid var(--border-subtle);
}

.summary-cell dt {
  font-size: 11px;
  color: var(--text-muted);
}

.summary-cell dd {
  font-size: 13.5px;
  font-weight: 620;
  color: var(--text-primary);
  overflow-wrap: anywhere;
}

.summary-unit {
  font-size: 11.5px;
  font-weight: 500;
  color: var(--text-muted);
}

.data-table .time-cell {
  text-align: left;
}

.table-pagination {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 10px;
  padding: 10px 16px;
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
}

.pagination-status {
  font-size: 12.5px;
  color: var(--text-secondary);
}

@media (max-width: 780px) {
  .telemetry-strip,
  .record-summary {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .telemetry-cell + .telemetry-cell,
  .summary-cell + .summary-cell {
    border-left: 0;
  }
  .telemetry-cell,
  .summary-cell {
    border-bottom: 1px solid var(--border-subtle);
  }
}
</style>
