<script setup lang="ts">
import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Download,
  Flame,
  Play,
  RefreshCw,
  Scale,
  Sprout,
  Square,
  Sun,
  Trash2,
} from '@lucide/vue'
import { computed, onActivated, onDeactivated, onUnmounted, ref, watch } from 'vue'
import ConfirmDialog from '../components/ConfirmDialog.vue'
import EmptyDeviceState from '../components/EmptyDeviceState.vue'
import MeasurementChart from '../components/MeasurementChart.vue'
import PlantHistoryChart from '../components/PlantHistoryChart.vue'
import { useAppearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { usePlantRecording, type PlantSession } from '../composables/usePlantRecording'
import { useToast } from '../composables/useToast'
import { decodePlantCache, queryDeviceRaw, requestManagement, type PlantCacheData } from '../services/desktop'
import { readDevicePlantSessions, readDevicePlantStatus, type PlantRecorderStatus } from '../services/plantRecorder'

const { theme } = useAppearance()
const { copy, intlLocale, formatNumber, formatFixed } = useI18n()
const toast = useToast()
const {
  connected,
  lastConnectedId,
  instrument,
  power,
  syncingPage,
  recorderDownloadActive,
  ensureBackgroundSampling,
} = useInstrument()

const {
  sessions,
  selectedId,
  selected,
  intervalMs,
  recording,
  storageError,
  limitReached,
  start,
  stop,
  gap,
  accept,
  exportSelected,
  importDeviceSessions,
  deleteSelected,
  canDelete,
} = usePlantRecording()

const intervalChoices = [5, 10, 30, 60] as const
const page = ref(0)
const pageSize = 50
const recordTableOpen = ref(false)
const spectrumTableOpen = ref(false)
const confirmDeleteOpen = ref(false)
const confirmDeviceStartOpen = ref(false)
const deviceBusy = ref(false)
const deviceDownloadProgress = ref<{ loaded: number; total: number } | null>(null)
const deviceSupported = ref<boolean | null>(null)
const devicePlantStatus = ref<PlantRecorderStatus | null>(null)
const deviceAccepted = ref(false)
const deviceRecordError = ref('')
let deviceOperation = 0
let probeOperation = 0

const deviceUsbBlocked = computed(() =>
  Boolean(power.value?.usb || instrument.value?.transport === 'USB'),
)

async function probeDeviceRecorder() {
  const probeTicket = ++probeOperation
  deviceSupported.value = null
  devicePlantStatus.value = null
  const id = lastConnectedId.value
  const serial = instrument.value?.serialNumber
  if (!connected.value || !serial) return
  const stillCurrent = () =>
    probeTicket === probeOperation && isActive && connected.value && id === lastConnectedId.value && instrument.value?.serialNumber === serial
  try {
    const [identity, caps] = await Promise.all([
      queryDeviceRaw('identity'),
      requestManagement({ action: 'capabilities' }),
    ])
    if (!stillCurrent()) return
    const hasApi = identity.byteLength === 44 && identity.getUint32(36, true) >= 0x10036
    const hasRecorder = caps.byteLength >= 4 && Boolean(caps.getUint32(0, true) & 2)
    if (!hasApi || !hasRecorder) {
      deviceSupported.value = false
      return
    }
    try {
      const status = await readDevicePlantStatus(id, serial)
      if (!stillCurrent()) return
      deviceSupported.value = true
      devicePlantStatus.value = status
    } catch (cause) {
      if (!stillCurrent()) return
      const msg = String(cause)
      if (msg.includes('rejected (4)') || msg.includes('rejected (5)') || msg.includes('unavailable')) {
        deviceSupported.value = false
      } else {
        deviceSupported.value = true
      }
    }
  } catch {
    if (stillCurrent()) deviceSupported.value = false
  }
}

async function readDeviceHistory() {
  if (!connected.value || deviceSupported.value !== true || deviceBusy.value || recording.value) return
  const ticket = ++deviceOperation
  const id = lastConnectedId.value
  const identity = instrument.value?.serialNumber
  if (!identity) return
  const active = () => ticket === deviceOperation && connected.value && lastConnectedId.value === id && instrument.value?.serialNumber === identity
  deviceBusy.value = true
  deviceDownloadProgress.value = { loaded: 0, total: devicePlantStatus.value?.records ?? 0 }
  deviceRecordError.value = ''
  recorderDownloadActive.value = true
  try {
    const records = await readDevicePlantSessions(
      id,
      identity,
      active,
      (status) => {
        if (active()) devicePlantStatus.value = status
      },
      (loaded, total) => {
        if (active()) deviceDownloadProgress.value = { loaded, total }
      },
    )
    if (records && active()) {
      deviceAccepted.value = false
      if (records.size > 0) {
        importDeviceSessions(identity, records)
        toast.success(copy.value.plant.deviceImported(records.size))
      } else {
        toast.info(copy.value.plant.deviceNoRecords)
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
  const id = lastConnectedId.value
  deviceBusy.value = true
  deviceRecordError.value = ''
  try {
    const serial = instrument.value?.serialNumber
    if (!serial) return
    await requestManagement({ action: 'startPlantRecording', deviceId: id, serial })
    if (ticket === deviceOperation) {
      deviceAccepted.value = true
      toast.success(copy.value.plant.deviceAccepted)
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
  let peakPpfd = samples[0].ppfd
  for (const sample of samples) {
    if (sample.ppfd > peakPpfd) peakPpfd = sample.ppfd
  }
  const durationMs = selected.value?.source === 'device' ? samples[samples.length - 1].at : Math.max(0, samples[samples.length - 1].at - samples[0].at)
  return {
    dose: samples[samples.length - 1].dose,
    peakPpfd,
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

function formatSessionOption(session: PlantSession): string {
  if (session.source === 'device') return `${copy.value.plant.deviceSession} #${session.deviceSessionId} · ${copy.value.plant.sampleCount(session.samples.length)}`
  const started = new Date(session.startedAt).toLocaleString(intlLocale.value)
  const intervalSec = Math.round(session.intervalMs / 1000)
  return `${started} · ${intervalSec} s · ${copy.value.plant.sampleCount(session.samples.length)}`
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

function handleExport() {
  if (exportSelected()) {
    toast.success(copy.value.plant.exported)
  }
}

function handleConfirmDelete() {
  confirmDeleteOpen.value = false
  if (deleteSelected()) {
    toast.success(copy.value.plant.deleted)
  }
}

const plant = ref<PlantCacheData | null>(null)
const loading = ref(false)
const error = ref('')
let inFlight = false
let requestSeq = 0
let pollTimer: ReturnType<typeof setInterval> | undefined
let isActive = false

const hasBands = computed(() =>
  plant.value != null
  && plant.value.bluePct != null
  && plant.value.greenPct != null
  && plant.value.redPct != null,
)

async function fetchPlant(silent = false) {
  if (!isActive || !connected.value || inFlight || deviceBusy.value || deviceAccepted.value) return
  const ticket = ++requestSeq
  inFlight = true
  if (!silent) {
    loading.value = true
    error.value = ''
  }
  try {
    const justEnabled = await ensureBackgroundSampling('plant')
    if (justEnabled) {
      await new Promise(resolve => setTimeout(resolve, 600))
    }
    if (ticket !== requestSeq || !connected.value || !isActive) return
    let decoded = decodePlantCache(await queryDeviceRaw('plant'))
    if (ticket !== requestSeq) return
    if (!decoded.points.length && !silent) {
      await new Promise(resolve => setTimeout(resolve, 650))
      if (ticket !== requestSeq || !connected.value || !isActive) return
      decoded = decodePlantCache(await queryDeviceRaw('plant'))
    }
    if (ticket === requestSeq) {
      plant.value = decoded
      error.value = ''
      accept(decoded, lastConnectedId.value)
    }
  } catch (cause) {
    if (ticket === requestSeq) {
      gap()
      if (!silent) error.value = String(cause)
    }
  } finally {
    if (ticket === requestSeq) {
      inFlight = false
      if (!silent) loading.value = false
    }
  }
}

function startPolling() {
  stopPolling()
  if (!connected.value || !isActive) return
  void fetchPlant(false)
  pollTimer = setInterval(() => {
    if (connected.value && isActive) void fetchPlant(true)
  }, 1200)
}

function stopPolling() {
  if (pollTimer !== undefined) {
    clearInterval(pollTimer)
    pollTimer = undefined
  }
}

watch(lastConnectedId, (id, previous) => {
  if (id !== previous) {
    stop()
    deviceOperation++
    probeOperation++
    deviceBusy.value = false
    deviceAccepted.value = false
    deviceSupported.value = null
    devicePlantStatus.value = null
    deviceRecordError.value = ''
  }
})

watch(connected, (isConn) => {
  requestSeq += 1
  inFlight = false
  loading.value = false
  if (!isConn) {
    deviceOperation++
    probeOperation++
    deviceBusy.value = false
    deviceDownloadProgress.value = null
    recorderDownloadActive.value = false
    deviceSupported.value = null
    devicePlantStatus.value = null
    deviceRecordError.value = ''
    gap()
    stopPolling()
    plant.value = null
    error.value = ''
  } else {
    deviceAccepted.value = false
    deviceRecordError.value = ''
    if (isActive) void probeDeviceRecorder()
    startPolling()
  }
})

onActivated(() => {
  isActive = true
  void probeDeviceRecorder()
  startPolling()
})

onDeactivated(() => {
  isActive = false
  probeOperation++
  if (recording.value) {
    stop()
    toast.info(copy.value.plant.stoppedOnLeave)
  }
  requestSeq += 1
  inFlight = false
  loading.value = false
  stopPolling()
})

onUnmounted(() => {
  stop()
  stopPolling()
})
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.plant }}</h1>
        <p>{{ copy.viewDescriptions.plant }}</p>
      </div>
      <div v-if="connected || recording" class="panel-actions">
        <span v-if="recording" class="badge badge-success" role="status">
          <span class="status-dot"></span>
          {{ copy.plant.recording }}
        </span>
        <span v-if="syncingPage" class="badge badge-accent">{{ copy.connection.syncingPage }}</span>
        <button
          v-if="connected"
          type="button"
          class="btn btn-primary"
          :disabled="loading || deviceBusy || deviceAccepted"
          @click="fetchPlant(false)"
        >
          <RefreshCw :size="14" :class="{ spin: loading }" aria-hidden="true" />
          {{ loading ? copy.plant.reading : copy.plant.readPlant }}
        </button>
      </div>
    </div>

    <EmptyDeviceState v-if="!connected" />

    <template v-else>
      <div v-if="error" class="banner banner-warning" role="alert">{{ error }}</div>

      <section class="kpi-grid" :aria-label="copy.plant.metricsTitle">
        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left">
              <Sprout :size="14" aria-hidden="true" />
              {{ copy.plant.ppfd }}
            </span>
          </div>
          <div class="kpi-value">
            {{ formatNumber(plant?.ppfd, 1) }}<span v-if="plant?.ppfd != null" class="kpi-unit">µmol/m²/s</span>
          </div>
          <div class="kpi-meta">
            <span class="mono">ePPFD {{ formatNumber(plant?.eppfd, 1) }}</span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left">
              <Sun :size="14" aria-hidden="true" />
              {{ copy.plant.dli }}
            </span>
          </div>
          <div class="kpi-value">
            {{ formatNumber(plant?.dli, 2) }}<span v-if="plant?.dli != null" class="kpi-unit">mol/m²/d</span>
          </div>
          <div class="kpi-meta">
            <span>{{ copy.plant.photoperiod }}</span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left">
              <Flame :size="14" aria-hidden="true" />
              {{ copy.plant.fr }}
            </span>
          </div>
          <div class="kpi-value">
            {{ formatNumber(plant?.fr, 1) }}<span v-if="plant?.fr != null" class="kpi-unit">µmol/m²/s</span>
          </div>
          <div class="kpi-meta">
            <span class="mono">700–780 nm</span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left">
              <Scale :size="14" aria-hidden="true" />
              {{ copy.plant.rbRatio }}
            </span>
          </div>
          <div class="kpi-value">{{ formatNumber(plant?.rbRatio, 2) }}</div>
          <div class="kpi-meta">
            <span class="mono">{{ copy.plant.modelId }} {{ plant?.modelId ?? '—' }}</span>
          </div>
        </article>
      </section>

      <!-- B/G/R Photon Ratio Bar -->
      <section class="panel">
        <header class="panel-header">
          <h2 class="panel-title">{{ copy.plant.ratioTitle }}</h2>
          <span v-if="plant" class="badge mono">{{ formatNumber(plant.timestampMs, 0, ' ms') }}</span>
        </header>
        <div class="panel-body bgr-body" :class="{ 'is-dark': theme === 'dark' }">
          <div
            class="bgr-bar"
            :class="{ placeholder: !hasBands }"
            role="img"
            :aria-label="copy.plant.ratioTitle"
          >
            <div
              class="bgr-seg bgr-blue"
              :style="{ width: `${hasBands ? plant!.bluePct! : 33.3}%` }"
            ></div>
            <div
              class="bgr-seg bgr-green"
              :style="{ width: `${hasBands ? plant!.greenPct! : 33.3}%` }"
            ></div>
            <div
              class="bgr-seg bgr-red"
              :style="{ width: `${hasBands ? plant!.redPct! : 33.4}%` }"
            ></div>
          </div>
          <div class="bgr-legend">
            <div class="bgr-item">
              <span class="bgr-dot bgr-blue"></span>
              <span>{{ copy.plant.blue }}</span>
              <strong class="mono">{{ formatNumber(plant?.bluePct, 1, '%') }}</strong>
            </div>
            <div class="bgr-item">
              <span class="bgr-dot bgr-green"></span>
              <span>{{ copy.plant.green }}</span>
              <strong class="mono">{{ formatNumber(plant?.greenPct, 1, '%') }}</strong>
            </div>
            <div class="bgr-item">
              <span class="bgr-dot bgr-red"></span>
              <span>{{ copy.plant.red }}</span>
              <strong class="mono">{{ formatNumber(plant?.redPct, 1, '%') }}</strong>
            </div>
          </div>
        </div>
      </section>

      <!-- Plant Light Spectrum -->
      <section class="panel">
        <header class="panel-header">
          <div class="panel-title-group">
            <h2 class="panel-title">{{ copy.plant.spectrumTitle }}</h2>
            <p class="panel-subtitle">{{ copy.plant.spectrumSub }}</p>
          </div>
          <div v-if="plant" class="panel-actions">
            <span v-if="plant.points.length" class="badge mono">
              {{ plant.points.length }} {{ copy.spectrum.sampleCountUnit }}
            </span>
            <span class="badge mono">{{ formatNumber(plant.timestampMs, 0, ' ms') }}</span>
          </div>
        </header>
        <div class="plot-well">
          <MeasurementChart
            kind="firmwareSpectrum"
            :points="plant?.points ?? []"
            :theme="theme"
            :x-label="copy.spectrum.wavelength"
            :y-label="copy.spectrum.relativeIntensity"
          />
          <div v-if="!plant?.points.length" class="plot-overlay">
            <div class="plot-overlay-card">
              <strong>{{ plant ? copy.plant.noSpectrum : copy.plant.empty }}</strong>
              <p>{{ copy.plant.hint }}</p>
            </div>
          </div>
        </div>

        <details
          v-if="plant?.points.length"
          class="data-disclosure"
          :open="spectrumTableOpen"
          @toggle="spectrumTableOpen = ($event.currentTarget as HTMLDetailsElement).open"
        >
          <summary>
            <span>
              {{ copy.plant.spectrumTableTitle }} · {{ plant.points.length }} {{ copy.spectrum.sampleCountUnit }}
            </span>
            <ChevronDown :size="15" :class="{ rotated: spectrumTableOpen }" aria-hidden="true" />
          </summary>
          <div v-if="spectrumTableOpen" class="table-scroll">
            <table class="data-table">
              <thead>
                <tr>
                  <th scope="col">{{ copy.spectrum.wavelength }}</th>
                  <th scope="col">{{ copy.spectrum.relativeIntensity }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="[nm, val] in plant.points" :key="nm">
                  <td>{{ nm }}</td>
                  <td>{{ formatFixed(val, 4) }}</td>
                </tr>
              </tbody>
            </table>
          </div>
        </details>
      </section>
    </template>

    <section class="panel">
      <header class="panel-header">
        <div class="panel-title-group">
          <h2 class="panel-title">{{ copy.plant.deviceRecordTitle }}</h2>
          <p class="panel-subtitle">{{ copy.plant.deviceRecordHint }}</p>
        </div>
        <div class="panel-actions">
          <button type="button" class="btn" :disabled="!connected || deviceSupported !== true || recording || deviceBusy || deviceAccepted" @click="readDeviceHistory">
            <Download :size="14" aria-hidden="true" />{{ copy.plant.deviceRead }}
          </button>
          <button type="button" class="btn btn-primary" :disabled="!connected || deviceSupported !== true || recording || deviceBusy || deviceAccepted || deviceUsbBlocked" @click="confirmDeviceStartOpen = true">
            <Play :size="14" aria-hidden="true" />{{ copy.plant.deviceStart }}
          </button>
        </div>
      </header>
      <div class="panel-body device-record-body">
        <div v-if="deviceAccepted" class="banner banner-info" role="status">{{ copy.plant.deviceAccepted }}</div>
        <div v-else-if="deviceBusy" class="download-progress-box" role="status">
          <div class="download-progress-head">
            <span>
              {{
                deviceDownloadProgress && deviceDownloadProgress.total > 0
                  ? copy.plant.deviceReadingProgress(deviceDownloadProgress.loaded, deviceDownloadProgress.total)
                  : copy.plant.reading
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
        <template v-else>
          <p v-if="deviceSupported === true && devicePlantStatus" class="panel-subtitle mono">
            {{ copy.plant.deviceStorageStatus(devicePlantStatus.records, devicePlantStatus.capacity, devicePlantStatus.retentionSeconds) }}
          </p>
          <p class="panel-subtitle">
            {{ deviceSupported === false ? copy.plant.deviceUnsupported : deviceSupported === true && deviceUsbBlocked ? copy.plant.deviceUsbBlocked : copy.plant.deviceRequirement }}
          </p>
        </template>
      </div>
    </section>

    <!-- PPFD Studio recording and saved history -->
    <section class="panel">
      <header class="panel-header">
        <div class="panel-title-group">
          <div class="panel-title">
            <h2>{{ copy.plant.recordTitle }}</h2>
            <span class="badge" :class="recording ? 'badge-success' : ''" role="status">
              <span class="status-dot"></span>
              {{ recording ? copy.plant.recording : copy.plant.recordIdle }}
            </span>
          </div>
          <p class="panel-subtitle">{{ copy.plant.recordHint }}</p>
        </div>
        <div class="panel-actions">
          <button
            v-if="recording"
            type="button"
            class="btn btn-danger"
            @click="stop"
          >
            <Square :size="13" aria-hidden="true" />
            {{ copy.plant.stop }}
          </button>
          <button
            v-else
            type="button"
            class="btn btn-primary"
            :disabled="!connected || plant?.ppfd == null || deviceBusy || deviceAccepted"
            @click="start(lastConnectedId, plant?.timestampMs)"
          >
            <Play :size="14" aria-hidden="true" />
            {{ copy.plant.start }}
          </button>
        </div>
      </header>

      <div class="panel-body record-body">
        <div v-if="storageError || limitReached" class="banner banner-warning" role="alert">
          {{ storageError ? copy.plant.storageError : copy.plant.limitReached }}
        </div>

        <div class="record-toolbar">
          <div class="field">
            <span class="field-label">{{ copy.plant.interval }}</span>
            <div class="segmented" role="group" :aria-label="copy.plant.interval">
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
            <label class="field-label" for="plant-session-select">{{ copy.plant.history }}</label>
            <div class="record-session-row">
              <select
                id="plant-session-select"
                v-model="selectedId"
                class="select record-session-select"
                :disabled="!sessions.length"
              >
                <option value="" disabled>{{ copy.plant.noSessions }}</option>
                <option v-for="session in sessions" :key="session.id" :value="session.id">
                  {{ formatSessionOption(session) }}
                </option>
              </select>

              <button
                type="button"
                class="btn"
                :disabled="!totalSamples"
                @click="handleExport"
              >
                <Download :size="14" aria-hidden="true" />
                CSV
              </button>

              <button
                type="button"
                class="btn btn-danger"
                :disabled="!canDelete"
                @click="confirmDeleteOpen = true"
              >
                <Trash2 :size="14" aria-hidden="true" />
                {{ copy.plant.deleteSession }}
              </button>
            </div>
          </div>
        </div>

        <div v-if="recording && !totalSamples" class="banner banner-info" role="status">
          {{ copy.plant.waitingFirstSample }}
        </div>

        <div v-else-if="!sessions.length" class="record-empty">
          <strong>{{ copy.plant.noSessions }}</strong>
          <p>{{ copy.plant.emptyHistoryHint }}</p>
        </div>

        <template v-if="sessionSummary && selected">
          <dl class="record-summary">
            <div class="summary-cell">
              <dt>{{ copy.plant.accumulated }}</dt>
              <dd class="mono">{{ formatNumber(sessionSummary.dose, 6) }} <span class="summary-unit">mol/m²</span></dd>
            </div>
            <div class="summary-cell">
              <dt>{{ copy.plant.peakPpfd }}</dt>
              <dd class="mono">{{ formatNumber(sessionSummary.peakPpfd, 1) }} <span class="summary-unit">µmol/m²/s</span></dd>
            </div>
            <div class="summary-cell">
              <dt>{{ copy.plant.samplesLabel }}</dt>
              <dd class="mono">{{ copy.plant.sampleCount(sessionSummary.count) }}</dd>
            </div>
            <div class="summary-cell">
              <dt>{{ copy.plant.durationLabel }}</dt>
              <dd class="mono">{{ formatDuration(sessionSummary.durationMs) }} · {{ Math.round(selected.intervalMs / 1000) }} s</dd>
            </div>
          </dl>

          <PlantHistoryChart
            :key="selected.id"
            :samples="selected.samples"
            :interval-ms="selected.intervalMs"
            :relative-time="selected.source === 'device'"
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
          <span>{{ copy.plant.sampleDetails }} · {{ copy.plant.sampleCount(totalSamples) }}</span>
          <ChevronDown :size="15" :class="{ rotated: recordTableOpen }" aria-hidden="true" />
        </summary>
        <div v-if="recordTableOpen">
          <div class="table-scroll">
            <table class="data-table">
              <thead>
                <tr>
                  <th scope="col">{{ copy.plant.sampleIndex }}</th>
                  <th scope="col" class="time-cell">{{ selected?.source === 'device' ? copy.plant.elapsedTime : copy.plant.sampleTime }}</th>
                  <th scope="col">PPFD (µmol/m²/s)</th>
                  <th scope="col">{{ copy.plant.accumulated }} (mol/m²)</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="(row, index) in rows" :key="`${safePage * pageSize + index}-${row.at}`">
                  <td>{{ safePage * pageSize + index + 1 }}</td>
                  <td class="time-cell">{{ selected?.source === 'device' ? formatElapsed(row.at) : new Date(row.at).toLocaleString(intlLocale) }}</td>
                  <td>{{ formatNumber(row.ppfd, 2) }}</td>
                  <td>{{ formatNumber(row.dose, 6) }}</td>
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
              {{ copy.plant.previous }}
            </button>
            <span class="mono pagination-status">{{ safePage + 1 }} / {{ pageCount }}</span>
            <button
              type="button"
              class="btn btn-sm"
              :disabled="safePage + 1 >= pageCount"
              @click="page = Math.min(pageCount - 1, safePage + 1)"
            >
              {{ copy.plant.next }}
              <ChevronRight :size="14" aria-hidden="true" />
            </button>
          </div>
        </div>
      </details>
    </section>

    <ConfirmDialog
      :open="confirmDeviceStartOpen"
      :title="copy.plant.deviceStart"
      :body="copy.plant.deviceConfirm"
      :confirm-label="copy.plant.deviceStart"
      @cancel="confirmDeviceStartOpen = false"
      @confirm="startDeviceRecording"
    />
    <ConfirmDialog
      :open="confirmDeleteOpen"
      :title="copy.plant.confirmDeleteTitle"
      :body="copy.plant.confirmDeleteBody"
      :confirm-label="copy.plant.deleteSession"
      danger
      @cancel="confirmDeleteOpen = false"
      @confirm="handleConfirmDelete"
    />
  </div>
</template>

<style scoped>
.bgr-body {
  display: flex;
  flex-direction: column;
  gap: 12px;
  --plant-blue: #2563eb;
  --plant-green: #16a34a;
  --plant-red: #dc2626;
}

.bgr-body.is-dark {
  --plant-blue: #60a5fa;
  --plant-green: #4ade80;
  --plant-red: #f87171;
}

.bgr-bar {
  height: 14px;
  border-radius: var(--radius-pill);
  overflow: hidden;
  display: flex;
  background: var(--bg-surface-alt);
  transition: opacity 0.2s ease;
}

.bgr-bar.placeholder {
  opacity: 0.22;
}

.bgr-seg {
  height: 100%;
  transition: width 0.25s ease;
}

.bgr-blue {
  background: var(--plant-blue);
}

.bgr-green {
  background: var(--plant-green);
}

.bgr-red {
  background: var(--plant-red);
}

.bgr-legend {
  display: flex;
  flex-wrap: wrap;
  gap: 18px;
}

.bgr-item {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-size: 12.5px;
  color: var(--text-secondary);
}

.bgr-dot {
  width: 9px;
  height: 9px;
  border-radius: 50%;
}

.bgr-item strong {
  color: var(--text-primary);
}

/* Recording panel */
.device-record-body {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.storage-bar {
  height: 8px;
  border-radius: var(--radius-pill);
  background: var(--bg-surface);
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

.rotated {
  transform: rotate(180deg);
}

@media (max-width: 780px) {
  .record-summary {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .summary-cell + .summary-cell {
    border-left: 0;
  }
  .summary-cell {
    border-bottom: 1px solid var(--border-subtle);
  }
}
</style>
