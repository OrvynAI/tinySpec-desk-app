<script setup lang="ts">
import {
  ArrowDown,
  ArrowUp,
  BatteryCharging,
  Clock,
  Download,
  HardDrive,
  Home,
  Plus,
  RefreshCw,
  RotateCcw,
  SlidersHorizontal,
  Trash2,
  Wifi,
} from '@lucide/vue'
import { computed, onActivated, ref, watch } from 'vue'
import ConfirmDialog from '../components/ConfirmDialog.vue'
import EmptyDeviceState from '../components/EmptyDeviceState.vue'
import HaSettings from '../components/HaSettings.vue'
import RtcSettings from '../components/RtcSettings.vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useSpectrumDisplay } from '../composables/useSpectrumDisplay'
import { useToast } from '../composables/useToast'
import {
  decodeWifiProfiles,
  decodeWifiStatus,
  decodeWifiScanResult,
  decodeWords,
  downloadTextFile,
  requestManagement,
  readDisplayPreference,
  writeDisplayPreference,
  type ManagementAction,
  type WifiProfile,
  type WifiScanNetwork,
  type WifiProfilesResult,
  type WifiStationStatus,
} from '../services/desktop'

const { copy, formatNumber } = useI18n()
const toast = useToast()
const { connected } = useInstrument()
const { showNir } = useSpectrumDisplay()

type SettingsTab = 'display' | 'recorder' | 'wifi' | 'rtc' | 'ha'
const activeTab = ref<SettingsTab>('display')

const busy = ref(false)
const supported = ref(0)
const settings = ref<number[] | null>(null)
const recorder = ref<number[] | null>(null)
const wifiResult = ref<WifiProfilesResult | null>(null)
const wifiStatus = ref<WifiStationStatus | null>(null)
const wifiError = ref('')
const wifiScanResults = ref<WifiScanNetwork[] | null>(null)
const wifiScanning = ref(false)
const wifiScanTotal = ref(0)
const runtimeFlags = ref(0)
const error = ref('')

const wifiProfiles = computed<WifiProfile[]>(() =>
  wifiResult.value?.mode === 'multi' ? wifiResult.value.profiles : [],
)
const hasSavedWifi = computed(() =>
  wifiResult.value?.mode === 'multi'
    ? wifiResult.value.profiles.length > 0
    : Boolean(wifiResult.value?.saved),
)
const wifiListFull = computed(() => {
  if (wifiResult.value?.mode !== 'multi' || wifiProfiles.value.length < 3) return false
  const candidate = wifiSsid.value
  if (!candidate) return true
  return !wifiProfiles.value.some(profile => profile.name === candidate)
})

// Editable local drafts for numeric / composite fields
const manualBacklight = ref(500)
const idleTimeout = ref(60)
const startupPage = computed(() => fieldValue(5) ?? 8)
const holdWindow = ref(400)
const pageOrder = ref<number[]>([])
const fullPageOrder = ref(false)
const hiddenMask = ref(0)
const irPreference = ref<number | null>(null)
const spectrumPeak = ref<number | null>(null)
const flashPage = ref<boolean | null>(null)
const bluePageHidden = ref<boolean | null>(null)

// Recorder drafts
const interval = ref(30)
const flush = ref(8)
const recordingAccepted = ref(false)

// Wi-Fi form drafts
const wifiSsid = ref('')
const wifiPassword = ref('')

// Confirmation modals
const confirmResetOpen = ref(false)
const confirmStartOpen = ref(false)

let generation = 0

const UNSUPPORTED_WORD = 0xffffffff

const hasSettings = computed(() => Boolean(settings.value && (supported.value & 1)))
const hasRecorder = computed(() => Boolean(recorder.value && (supported.value & 2)))
const pageCount = computed(() => (settings.value?.[0] === 3 ? 8 : 10))
const maskPageIds = [0, 4, 5, 7, 8, 9]
const visibilityPageIds = computed(() => [...Array.from({ length: pageCount.value }, (_, id) => id).filter(id => id !== 6), ...(pageCount.value === 10 ? [10, 11, 12] : [])])
const startupOptions = computed(() => {
  const ids = [0, 1, 2, 3, 4, 5, 7].filter(id => id === startupPage.value || (id === 3 || visibilityState(id) === false))
  if (startupPage.value === 6) ids.push(6)
  return [8, ...ids]
})
const orderValid = computed(() => pageOrder.value.length === (fullPageOrder.value ? 13 : pageCount.value + Number(irPreference.value !== null)))
const uvProbeNoResponse = computed(() => (runtimeFlags.value & 48) === 32)
const orderRows = computed(() => {
  const rows = pageOrder.value.map((id, index) => ({ id, index }))
  const glassIndex = rows.findIndex(({ id }) => id === 9)
  if (!fullPageOrder.value && glassIndex !== -1) {
    // The legacy page-order protocol omits these firmware-positioned screens.
    rows.splice(glassIndex + 1, 0,
      ...[10, 11].filter(id => visibilityState(id) === false).map(id => ({ id, index: -1 })),
    )
  }
  return rows.filter(({ id }) => id !== 6 && visibilityState(id) !== true)
})
const movableOrderRows = computed(() => orderRows.value.filter(({ index }) => index >= 0))

function fieldValue(field: number): number | null {
  const val = settings.value?.[field + 1]
  if (val === undefined || val === UNSUPPORTED_WORD) return null
  return val
}

function isFieldSupported(field: number): boolean {
  return fieldValue(field) !== null
}

function syncDrafts(words: number[]) {
  if (words[4] !== UNSUPPORTED_WORD) manualBacklight.value = words[4]
  if (words[5] !== UNSUPPORTED_WORD) idleTimeout.value = words[5]
  if (words[8] !== UNSUPPORTED_WORD) holdWindow.value = words[8]
  if (words[13] !== UNSUPPORTED_WORD) hiddenMask.value = words[13]
  pageOrder.value = words.slice(15).filter(id => id !== UNSUPPORTED_WORD)
  if (irPreference.value !== null) pageOrder.value.splice(irPreference.value >> 1, 0, 12)
}

async function runOp(operation: (active: () => boolean) => Promise<void>, isWifi = false) {
  if (busy.value || !connected.value) return
  const ticket = generation
  const active = () => ticket === generation
  busy.value = true
  if (isWifi) wifiError.value = ''
  else error.value = ''
  try {
    await operation(active)
  } catch (cause) {
    if (active()) {
      const msg = String(cause)
      if (isWifi) wifiError.value = msg
      else error.value = msg
      toast.error(msg)
    }
  } finally {
    if (active()) busy.value = false
  }
}

async function loadDisplayPreferences(active: () => boolean) {
  for (const kind of [0, 1, 2] as const) {
    let value: number | null = null
    try { value = await readDisplayPreference(kind) } catch { /* Optional on older firmware. */ }
    if (!active()) return
    if (kind === 0) spectrumPeak.value = value
    else if (kind === 1) irPreference.value = value
    else bluePageHidden.value = value === null ? null : Boolean(value)
  }
  let flash: boolean | null = null
  try {
    const reply = await requestManagement({ action: 'flashPagePreference' })
    if (reply.byteLength === 1) flash = Boolean(reply.getUint8(0))
  } catch { /* Older firmware and links may not expose this preference. */ }
  if (active()) flashPage.value = flash
}

async function loadSettingsData(active: () => boolean) {
  const words = decodeWords(await requestManagement({ action: 'settings' }), 25)
  if (!active()) return
  settings.value = words
  syncDrafts(words)
  fullPageOrder.value = false
  if (!(runtimeFlags.value & 64)) return
  pageOrder.value = []
  const reply = await requestManagement({ action: 'pageOrder' })
  if (!active()) return
  const order = Array.from({ length: reply.byteLength }, (_, index) => reply.getUint8(index))
  if (order.length !== 13 || new Set(order).size !== 13 || order.some(id => id >= 13)) {
    throw new Error(copy.value.settings.readbackMismatch)
  }
  pageOrder.value = order
  fullPageOrder.value = true
}

async function loadRecorderData(active: () => boolean) {
  const words = decodeWords(await requestManagement({ action: 'recorderStatus' }), 13)
  if (!active()) return
  recorder.value = words
  interval.value = words[0]
  flush.value = words[1]
}

async function loadWifiData(active: () => boolean) {
  wifiError.value = ''
  try {
    const view = await requestManagement({ action: 'wifiProfiles' })
    if (!active()) return
    wifiResult.value = decodeWifiProfiles(view)
  } catch (cause) {
    if (active()) {
      wifiResult.value = null
      wifiError.value = String(cause)
    }
  }
  try {
    const statusView = await requestManagement({ action: 'wifiStatus' })
    if (!active()) return
    wifiStatus.value = decodeWifiStatus(statusView)
  } catch {
    if (active()) wifiStatus.value = null
  }
}

function loadAll() {
  void runOp(async (active) => {
    const caps = decodeWords(await requestManagement({ action: 'capabilities' }), 3)
    if (!active()) return
    runtimeFlags.value = caps[0]
    supported.value =
      ([3, 7].includes(caps[1]) ? caps[0] & 1 : 0) |
      (caps[2] === 1 ? caps[0] & 2 : 0)
    try {
      await loadDisplayPreferences(active)
      if (active() && (supported.value & 1)) await loadSettingsData(active)
      if (active() && (supported.value & 2)) await loadRecorderData(active)
    } finally {
      if (active()) await loadWifiData(active)
    }
  })
}

function saveSettingsAction(action: ManagementAction) {
  void runOp(async (active) => {
    const saved = decodeWords(await requestManagement(action), 25)
    await loadSettingsData(active)
    if (!active()) return
    if (saved.some((w, idx) => w !== settings.value?.[idx])) {
      throw new Error(copy.value.settings.readbackMismatch)
    }
    toast.success(copy.value.settings.savedVerified)
  })
}

function toggleBoolField(field: number) {
  const current = fieldValue(field)
  if (current === null) return
  saveSettingsAction({ action: 'setField', field, value: current ? 0 : 1 })
}

function setEnumField(field: number, val: number) {
  if (fieldValue(field) === val) return
  saveSettingsAction({ action: 'setField', field, value: val })
}

function saveIdleTimeout() {
  if (idleTimeout.value > 0 && idleTimeout.value < 30) {
    error.value = copy.value.settings.fields.idleTimeout.desc
    return
  }
  setEnumField(4, idleTimeout.value)
}

function changeStartupPage(event: Event) {
  const select = event.target as HTMLSelectElement
  const next = Number(select.value)
  select.value = String(startupPage.value)
  if (startupOptions.value.includes(next)) setEnumField(5, next)
}

function toggleHiddenBit(pageId: number) {
  const next = hiddenMask.value ^ (1 << pageId)
  saveSettingsAction({ action: 'setField', field: 12, value: next })
}

function visibilityState(id: number): boolean | null {
  if (id === 10) return bluePageHidden.value
  if (id === 11 && flashPage.value !== null) return !flashPage.value
  if (id === 1 || id === 2) {
    const value = fieldValue(id === 1 ? 10 : 11)
    return value === null ? null : !value
  }
  if (maskPageIds.includes(id) && isFieldSupported(12)) return Boolean(hiddenMask.value & (1 << id))
  if (id === 12 && irPreference.value !== null) return Boolean(irPreference.value & 1)
  return null
}

function togglePageVisibility(id: number) {
  if (visibilityState(id) === null) return
  if (id === 1 || id === 2) toggleBoolField(id === 1 ? 10 : 11)
  else if (id === 10 && bluePageHidden.value !== null) {
    const next = bluePageHidden.value ? 0 : 1
    void runOp(async active => {
      await writeDisplayPreference(2, next)
      const saved = await readDisplayPreference(2)
      if (!active()) return
      bluePageHidden.value = Boolean(saved)
      if (saved !== next) throw new Error(copy.value.settings.readbackMismatch)
      toast.success(copy.value.settings.savedVerified)
    })
  } else if (id === 11 && flashPage.value !== null) {
    void runOp(async active => {
      const next = !flashPage.value
      await requestManagement({ action: 'flashPagePreference', value: next })
      await loadDisplayPreferences(active)
      if (!active()) return
      if (flashPage.value !== next) throw new Error(copy.value.settings.readbackMismatch)
      toast.success(copy.value.settings.savedVerified)
    })
  } else if (id === 12 && irPreference.value !== null) {
    const next = irPreference.value ^ 1
    void runOp(async (active) => {
      await writeDisplayPreference(1, next)
      const saved = await readDisplayPreference(1)
      if (!active()) return
      irPreference.value = saved
      if (saved !== next) throw new Error(copy.value.settings.readbackMismatch)
      toast.success(copy.value.settings.savedVerified)
    })
  } else toggleHiddenBit(id)
}

function toggleSpectrumPeak() {
  if (spectrumPeak.value === null) return
  void runOp(async active => {
    const next = spectrumPeak.value ? 0 : 1
    await writeDisplayPreference(0, next)
    const saved = await readDisplayPreference(0)
    if (!active()) return
    spectrumPeak.value = saved
    if (saved !== next) throw new Error(copy.value.settings.readbackMismatch)
    toast.success(copy.value.settings.savedVerified)
  })
}

function movePage(pageId: number, delta: -1 | 1) {
  const row = movableOrderRows.value.findIndex(({ id }) => id === pageId)
  if (row === -1) return
  const from = movableOrderRows.value[row]?.index
  const to = movableOrderRows.value[row + delta]?.index
  if (from === undefined || to === undefined) return
  const next = [...pageOrder.value]
  ;[next[from], next[to]] = [next[to], next[from]]
  pageOrder.value = next
}

function savePageOrder() {
  if (!orderValid.value) return
  const desired = [...pageOrder.value]
  const order = desired.filter(id => id !== 12)
  void runOp(async active => {
    try {
      if (fullPageOrder.value) {
        await requestManagement({ action: 'pageOrder', order: desired })
      } else {
        await requestManagement({ action: 'setPageOrder', order })
        if (!active()) return
        if (irPreference.value !== null) {
          const next = desired.indexOf(12) * 2 + (irPreference.value & 1)
          if (next !== irPreference.value) await writeDisplayPreference(1, next)
        }
      }
    } finally {
      if (active()) {
        await loadDisplayPreferences(active)
        await loadSettingsData(active)
      }
    }
    if (!active()) return
    if (desired.length !== pageOrder.value.length || desired.some((id, index) => pageOrder.value[index] !== id)) throw new Error(copy.value.settings.readbackMismatch)
    toast.success(copy.value.settings.savedVerified)
  })
}

function confirmResetDefaults() {
  confirmResetOpen.value = false
  void runOp(async active => {
    const hadPeak = spectrumPeak.value !== null
    const hadIr = irPreference.value !== null
    const hadBlue = bluePageHidden.value !== null
    const hadFlash = flashPage.value !== null
    const saved = decodeWords(await requestManagement({ action: 'resetSettings' }), 25)
    try {
      if (active() && hadPeak) await writeDisplayPreference(0, 0)
      if (active() && hadIr) await writeDisplayPreference(1, 10)
      if (active() && hadBlue) await writeDisplayPreference(2, 0)
      if (active() && hadFlash) await requestManagement({ action: 'flashPagePreference', value: false })
    } finally {
      if (active()) {
        await loadDisplayPreferences(active)
        await loadSettingsData(active)
      }
    }
    if (!active()) return
    if (saved.some((word, index) => settings.value?.[index] !== word) ||
        (hadPeak && spectrumPeak.value !== 0) || (hadIr && irPreference.value !== 10) ||
        (hadBlue && bluePageHidden.value !== false) ||
        (hadFlash && flashPage.value !== false)) throw new Error(copy.value.settings.readbackMismatch)
    toast.success(copy.value.settings.savedVerified)
  })
}

// Recorder operations
function saveRecorderConfig() {
  void runOp(async (active) => {
    const targetInterval = interval.value
    const targetFlush = flush.value
    await requestManagement({ action: 'configure', interval: targetInterval, flush: targetFlush })
    await loadRecorderData(active)
    if (!active()) return
    if (recorder.value?.[0] !== targetInterval || recorder.value?.[1] !== targetFlush) {
      throw new Error(copy.value.settings.readbackMismatch)
    }
    toast.success(copy.value.settings.recorderSaved)
  })
}

async function fetchAllRecorderRows(active: () => boolean) {
  const records: {
    bootId: number
    firstSlotMs: number
    sampleIndex: number
    intervalSeconds: number
    gainMilli: number
    integrationUs: number
    channels: number[]
  }[] = []
  let batch = 0
  let row = 0
  let secondHalf = false
  const expected = decodeWords(await requestManagement({ action: 'recorderStatus' }), 13)
  while (active()) {
    const data = await requestManagement({ action: 'readPage', batch, row, secondHalf })
    const header = decodeWords(data, 18)
    const count = header[12]
    if (count > 4 || data.byteLength !== 72 + count * 36) {
      throw new Error('Invalid recorder page length')
    }
    for (let frame = 0; frame < count; frame += 1) {
      records.push({
        bootId: header[13],
        firstSlotMs: header[14],
        sampleIndex: frame + (secondHalf ? 4 : 0),
        intervalSeconds: header[15],
        gainMilli: header[16],
        integrationUs: header[17],
        channels: Array.from({ length: 18 }, (_, i) => data.getUint16(72 + frame * 36 + i * 2, true)),
      })
    }
    if (records.length > expected[3]) throw new Error('Records changed during download')
    if (header[11]) break
    const sameCursor = batch === header[9] && row === header[10]
    if (sameCursor && (secondHalf || count !== 4)) throw new Error('Recorder cursor did not advance')
    secondHalf = sameCursor
    batch = header[9]
    row = header[10]
  }
  if (!active()) return null
  const finalStatus = decodeWords(await requestManagement({ action: 'recorderStatus' }), 13)
  if (!active()) return null
  if (records.length !== expected[3] || finalStatus[3] !== expected[3] || finalStatus[2] !== expected[2]) {
    throw new Error('Records changed during download')
  }
  return records
}

function downloadRecorder(format: 'json' | 'csv') {
  void runOp(async (active) => {
    const records = await fetchAllRecorderRows(active)
    if (!records) return
    if (format === 'json') {
      downloadTextFile(
        'tinyspec-records.json',
        JSON.stringify({ schema: 'tinyspec.recorder.v1', records }, null, 2),
        'application/json',
      )
    } else {
      const header = [
        'boot_id', 'first_slot_ms', 'sample_index', 'interval_s', 'gain_milli', 'integration_us',
        ...Array.from({ length: 18 }, (_, i) => `ch${i}`),
      ].join(',')
      const lines = records.map(r =>
        [r.bootId, r.firstSlotMs, r.sampleIndex, r.intervalSeconds, r.gainMilli, r.integrationUs, ...r.channels].join(','),
      )
      downloadTextFile('tinyspec-records.csv', [header, ...lines].join('\n'), 'text/csv;charset=utf-8')
    }
    toast.success(copy.value.settings.downloadedCount(records.length))
  })
}

function confirmStartRecording() {
  confirmStartOpen.value = false
  void runOp(async (active) => {
    await requestManagement({ action: 'start' })
    if (!active()) return
    recordingAccepted.value = true
    toast.success(copy.value.settings.recordingAccepted)
  })
}

// Wi-Fi operations
function scanWifi() {
  void runOp(async active => {
    wifiScanResults.value = null
    wifiScanning.value = true
    try {
      await requestManagement({ action: 'wifiScan' })
      if (!active()) return
      const deadline = Date.now() + 12000
      let first: ReturnType<typeof decodeWifiScanResult> | undefined
      while (active() && Date.now() < deadline) {
        await new Promise(resolve => setTimeout(resolve, 350))
        if (!active()) return
        try {
          first = decodeWifiScanResult(await requestManagement({ action: 'wifiScan', index: 0 }))
          break
        } catch (cause) {
          if (String(cause) !== 'Runtime query rejected (7)') throw cause
        }
      }
      if (!active()) return
      if (!first) throw new Error(copy.value.settings.wifiScanTimeout)
      const networks = new Map<string, WifiScanNetwork>()
      for (let index = 0; index < first.stored; index++) {
        if (!active()) return
        const result = index === 0 ? first : decodeWifiScanResult(await requestManagement({ action: 'wifiScan', index }))
        if (result.stored !== first.stored || result.total !== first.total) throw new Error(copy.value.settings.wifiScanChanged)
        const network = result.network
        const previous = networks.get(network.ssid)
        if (network.ssid && (!previous || network.rssiDbm > previous.rssiDbm)) networks.set(network.ssid, network)
      }
      if (active()) {
        wifiScanTotal.value = first.total
        wifiScanResults.value = [...networks.values()].sort((a, b) => b.rssiDbm - a.rssiDbm)
      }
    } finally {
      if (active()) wifiScanning.value = false
    }
  }, true)
}

function selectWifiNetwork(network: WifiScanNetwork) {
  wifiSsid.value = network.ssid
  wifiPassword.value = ''
}

function refreshWifi() {
  void runOp(loadWifiData, true)
}

function saveWifi() {
  if (!wifiSsid.value) return
  void runOp(async (active) => {
    try {
      await requestManagement({
        action: 'saveWifiProfile',
        ssid: wifiSsid.value,
        password: wifiPassword.value,
      })
      await loadWifiData(active)
      if (active()) {
        wifiSsid.value = ''
        toast.success(copy.value.settings.wifiSavedToast)
      }
    } finally {
      wifiPassword.value = ''
    }
  }, true)
}

function removeWifi(profile: WifiProfile) {
  void runOp(async (active) => {
    await requestManagement({ action: 'removeWifiProfile', ssid: profile.bytes })
    await loadWifiData(active)
  }, true)
}

function forgetSavedWifi() {
  void runOp(async (active) => {
    await requestManagement({ action: 'forgetWifi' })
    await loadWifiData(active)
    if (active()) toast.success(copy.value.settings.wifiForgottenToast)
  }, true)
}

function connectSavedWifi() {
  void runOp(async (active) => {
    await requestManagement({ action: 'connectSavedWifi' })
    if (active()) toast.success(copy.value.settings.wifiConnectToast)
  }, true)
}

const recorderPercent = computed(() => {
  if (!recorder.value || !recorder.value[5]) return 0
  return Math.min(100, Math.round((recorder.value[3] / recorder.value[5]) * 100))
})

watch(connected, (isConn) => {
  generation += 1
  busy.value = false
  if (!isConn) {
    supported.value = 0
    settings.value = null
    fullPageOrder.value = false
    irPreference.value = null
    spectrumPeak.value = null
    flashPage.value = null
    bluePageHidden.value = null
    runtimeFlags.value = 0
    wifiScanResults.value = null
    wifiScanning.value = false
    recorder.value = null
    wifiResult.value = null
    wifiStatus.value = null
    wifiPassword.value = ''
    wifiSsid.value = ''
    wifiError.value = ''
    error.value = ''
  } else {
    recordingAccepted.value = false
    loadAll()
  }
})

onActivated(() => {
  if (connected.value) {
    loadAll()
  }
})
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.settings }}</h1>
        <p>{{ copy.viewDescriptions.settings }}</p>
      </div>
      <div v-if="connected" class="panel-actions">
        <button type="button" class="btn" :disabled="busy" @click="loadAll">
          <RefreshCw :size="14" :class="{ spin: busy }" aria-hidden="true" />
          {{ busy ? copy.settings.reading : copy.settings.refresh }}
        </button>
      </div>
    </div>

    <section class="panel">
      <header class="panel-header">
        <h2 class="panel-title">{{ copy.settings.localDisplayGroup }}</h2>
      </header>
      <div class="panel-body">
        <div class="setting-row">
          <div class="setting-info">
            <strong id="nir-setting-label">{{ copy.settings.fields.nearInfrared.title }}</strong>
            <span>{{ copy.settings.fields.nearInfrared.desc }}</span>
          </div>
          <button
            type="button"
            role="switch"
            class="switch"
            aria-labelledby="nir-setting-label"
            :aria-checked="showNir"
            @click="showNir = !showNir"
          ><span class="switch-thumb"></span></button>
        </div>
      </div>
    </section>

    <EmptyDeviceState v-if="!connected" />

    <template v-else>
      <div class="settings-tabs">
        <div class="segmented" role="tablist">
          <button
            type="button"
            role="tab"
            :aria-selected="activeTab === 'display'"
            @click="activeTab = 'display'"
          >
            <SlidersHorizontal :size="13" aria-hidden="true" />
            {{ copy.settings.tabs.display }}
          </button>
          <button
            type="button"
            role="tab"
            :aria-selected="activeTab === 'recorder'"
            @click="activeTab = 'recorder'"
          >
            <HardDrive :size="13" aria-hidden="true" />
            {{ copy.settings.tabs.recorder }}
          </button>
          <button
            type="button"
            role="tab"
            :aria-selected="activeTab === 'wifi'"
            @click="activeTab = 'wifi'"
          >
            <Wifi :size="13" aria-hidden="true" />
            {{ copy.settings.tabs.wifi }}
          </button>
          <button
            type="button"
            role="tab"
            :aria-selected="activeTab === 'rtc'"
            @click="activeTab = 'rtc'"
          >
            <Clock :size="13" aria-hidden="true" />
            {{ copy.rtc.tab }}
          </button>
          <button
            type="button"
            role="tab"
            :aria-selected="activeTab === 'ha'"
            @click="activeTab = 'ha'"
          >
            <Home :size="13" aria-hidden="true" />
            {{ copy.ha.tab }}
          </button>
        </div>
      </div>

      <div v-if="error" class="banner banner-danger" role="alert">{{ error }}</div>

      <!-- TAB 1: DISPLAY & BEHAVIOR -->
      <template v-if="activeTab === 'display'">
        <div v-if="!hasSettings && !busy" class="banner banner-warning">
          {{ copy.settings.unsupportedSettings }}
        </div>

        <template v-if="hasSettings">
          <div class="split-equal">
            <!-- Screen & Readouts -->
            <section class="panel">
              <header class="panel-header">
                <h2 class="panel-title">{{ copy.settings.displayGroup }}</h2>
                <button
                  type="button"
                  class="btn btn-xs btn-danger"
                  :disabled="busy"
                  @click="confirmResetOpen = true"
                >
                  <RotateCcw :size="12" aria-hidden="true" />
                  {{ copy.settings.resetDefaults }}
                </button>
              </header>
              <div class="panel-body setting-list">
                <!-- Language -->
                <div v-if="isFieldSupported(9)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.language.title }}</strong>
                    <span>{{ copy.settings.fields.language.desc }}</span>
                  </div>
                  <div class="segmented">
                    <button
                      type="button"
                      :disabled="busy"
                      :aria-pressed="fieldValue(9) === 0"
                      @click="setEnumField(9, 0)"
                    >{{ copy.settings.langOptions[0] }}</button>
                    <button
                      type="button"
                      :disabled="busy"
                      :aria-pressed="fieldValue(9) === 1"
                      @click="setEnumField(9, 1)"
                    >{{ copy.settings.langOptions[1] }}</button>
                  </div>
                </div>

                <!-- Ra Source -->
                <div v-if="isFieldSupported(8)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.raSource.title }}</strong>
                    <span>{{ copy.settings.fields.raSource.desc }}</span>
                  </div>
                  <div class="segmented">
                    <button
                      type="button"
                      :disabled="busy"
                      :aria-pressed="fieldValue(8) === 0"
                      @click="setEnumField(8, 0)"
                    >{{ copy.settings.raOptions[0] }}</button>
                    <button
                      type="button"
                      :disabled="busy"
                      :aria-pressed="fieldValue(8) === 1"
                      @click="setEnumField(8, 1)"
                    >{{ copy.settings.raOptions[1] }}</button>
                  </div>
                </div>

                <!-- Startup Page -->
                <div v-if="isFieldSupported(5)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.startupPage.title }}</strong>
                    <span>{{ copy.settings.fields.startupPage.desc }}</span>
                  </div>
                  <div class="inline-action">
                    <select
                      :value="startupPage"
                      class="select"
                      :disabled="busy"
                      @change="changeStartupPage"
                    >
                      <option
                        v-for="id in startupOptions"
                        :key="id"
                        :value="id"
                      >{{ id === 8 ? copy.settings.resumeLastPage : copy.instrumentPages[id] }}</option>
                    </select>
                  </div>
                </div>

                <div v-if="spectrumPeak !== null" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.spectrumPeak.title }}</strong>
                    <span>{{ copy.settings.fields.spectrumPeak.desc }}</span>
                  </div>
                  <button type="button" role="switch" class="switch" :disabled="busy" :aria-checked="Boolean(spectrumPeak)" @click="toggleSpectrumPeak"><span class="switch-thumb"></span></button>
                </div>

                <!-- Boolean switches -->
                <div v-if="isFieldSupported(0)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.batteryPct.title }}</strong>
                    <span>{{ copy.settings.fields.batteryPct.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(0))"
                    @click="toggleBoolField(0)"
                  ><span class="switch-thumb"></span></button>
                </div>

                <div v-if="isFieldSupported(1)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.blueRatio.title }}</strong>
                    <span>{{ copy.settings.fields.blueRatio.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(1))"
                    @click="toggleBoolField(1)"
                  ><span class="switch-thumb"></span></button>
                </div>
              </div>
            </section>

            <!-- Backlight, Controls & Sleep -->
            <section class="panel">
              <header class="panel-header">
                <h2 class="panel-title">{{ copy.settings.interactionGroup }}</h2>
              </header>
              <div class="panel-body setting-list">
                <div v-if="isFieldSupported(2)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.autoBacklight.title }}</strong>
                    <span>{{ copy.settings.fields.autoBacklight.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(2))"
                    @click="toggleBoolField(2)"
                  ><span class="switch-thumb"></span></button>
                </div>

                <form
                  v-if="isFieldSupported(3)"
                  class="setting-row setting-row-stack"
                  @submit.prevent="saveSettingsAction({ action: 'setField', field: 3, value: manualBacklight })"
                >
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.manualBacklight.title }}</strong>
                    <span>{{ copy.settings.fields.manualBacklight.desc }}</span>
                  </div>
                  <div class="slider-row">
                    <input
                      v-model.number="manualBacklight"
                      type="range"
                      min="10"
                      max="1000"
                      step="10"
                      class="range"
                      :disabled="busy"
                    />
                    <input
                      v-model.number="manualBacklight"
                      type="number"
                      min="10"
                      max="1000"
                      class="input num-input mono"
                      :disabled="busy"
                    />
                    <button type="submit" class="btn btn-sm" :disabled="busy">{{ copy.settings.apply }}</button>
                  </div>
                </form>

                <form
                  v-if="isFieldSupported(4)"
                  class="setting-row"
                  @submit.prevent="saveIdleTimeout"
                >
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.idleTimeout.title }}</strong>
                    <span>{{ copy.settings.fields.idleTimeout.desc }}</span>
                  </div>
                  <div class="inline-action">
                    <input
                      v-model.number="idleTimeout"
                      type="number"
                      min="0"
                      max="3600"
                      class="input num-input mono"
                      :disabled="busy"
                    />
                    <button type="submit" class="btn btn-sm" :disabled="busy">{{ copy.settings.apply }}</button>
                  </div>
                </form>

                <form
                  v-if="isFieldSupported(7)"
                  class="setting-row"
                  @submit.prevent="saveSettingsAction({ action: 'setField', field: 7, value: holdWindow })"
                >
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.holdWindow.title }}</strong>
                    <span>{{ copy.settings.fields.holdWindow.desc }}</span>
                  </div>
                  <div class="inline-action">
                    <input
                      v-model.number="holdWindow"
                      type="number"
                      min="500"
                      max="10000"
                      class="input num-input mono"
                      :disabled="busy"
                    />
                    <button type="submit" class="btn btn-sm" :disabled="busy">{{ copy.settings.apply }}</button>
                  </div>
                </form>

                <div v-if="isFieldSupported(6)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.doubleClickMonitor.title }}</strong>
                    <span>{{ copy.settings.fields.doubleClickMonitor.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(6))"
                    @click="toggleBoolField(6)"
                  ><span class="switch-thumb"></span></button>
                </div>

                <div v-if="isFieldSupported(13)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.batteryBootConfirm.title }}</strong>
                    <span>{{ copy.settings.fields.batteryBootConfirm.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(13))"
                    @click="toggleBoolField(13)"
                  ><span class="switch-thumb"></span></button>
                </div>
              </div>
            </section>
          </div>

          <!-- Pages Visibility & Reordering -->
          <section class="panel">
            <header class="panel-header">
              <div class="panel-title-group">
                <h2 class="panel-title">{{ copy.settings.pagesGroup }}</h2>
                <p class="panel-subtitle">{{ copy.settings.fields.pageOrder.desc }}</p>
              </div>
              <button
                type="button"
                class="btn btn-primary btn-sm"
                :disabled="busy || !orderValid"
                @click="savePageOrder"
              >
                {{ copy.settings.saveOrder }}
              </button>
            </header>
            <div class="panel-body split-equal">
              <!-- Hidden Pages Bitmask Visual Chips -->
              <div class="sub-block">
                <div class="setting-info">
                  <strong>{{ copy.settings.fields.hiddenPages.title }}</strong>
                  <span>{{ copy.settings.fields.hiddenPages.desc }}</span>
                </div>
                <div class="chip-grid">
                  <button
                    v-for="id in visibilityPageIds"
                    :key="id"
                    type="button"
                    class="page-chip"
                    :data-hidden="visibilityState(id) === true"
                    :disabled="busy || visibilityState(id) === null"
                    :aria-pressed="visibilityState(id) ?? undefined"
                    @click="togglePageVisibility(id)"
                  >
                    <span>{{ id === 3 ? copy.settings.connectionPage : copy.instrumentPages[id] }}</span>
                    <small>{{ visibilityState(id) === null ? copy.settings.pageManagedByFirmware : visibilityState(id) ? copy.settings.hidden : copy.settings.visible }}</small>
                  </button>
                </div>
                <p v-if="uvProbeNoResponse" class="muted">{{ copy.settings.uvProbeNoResponse }}</p>
              </div>

              <!-- Reorderable Page Order List -->
              <div class="sub-block">
                <div class="setting-info">
                  <strong>{{ copy.settings.fields.pageOrder.title }}</strong>
                  <span>{{ copy.settings.fields.pageOrder.desc }}</span>
                </div>
                <ol class="order-list">
                  <li v-for="({ id: pageId, index }, idx) in orderRows" :key="pageId" class="order-item">
                    <span class="order-pos mono">{{ idx + 1 }}</span>
                    <span class="order-name">
                      {{ pageId === 3 ? copy.settings.connectionPage : copy.instrumentPages[pageId] }}
                    </span>
                    <small v-if="index === -1" class="order-fixed">{{ copy.settings.pageManagedByFirmware }}</small>
                    <div v-else class="order-btns">
                      <button
                        type="button"
                        class="btn btn-xs btn-ghost"
                        :disabled="busy || pageId === movableOrderRows[0]?.id"
                        :aria-label="copy.settings.moveUp"
                        @click="movePage(pageId, -1)"
                      ><ArrowUp :size="13" /></button>
                      <button
                        type="button"
                        class="btn btn-xs btn-ghost"
                        :disabled="busy || pageId === movableOrderRows[movableOrderRows.length - 1]?.id"
                        :aria-label="copy.settings.moveDown"
                        @click="movePage(pageId, 1)"
                      ><ArrowDown :size="13" /></button>
                    </div>
                  </li>
                </ol>
              </div>
            </div>
          </section>
        </template>
      </template>

      <!-- TAB 2: AUTONOMOUS RECORDER -->
      <template v-else-if="activeTab === 'recorder'">
        <div v-if="!hasRecorder && !busy" class="banner banner-warning">
          {{ copy.settings.unsupportedRecorder }}
        </div>

        <template v-if="hasRecorder && recorder">
          <div v-if="recordingAccepted" class="banner banner-success" role="status">
            {{ copy.settings.recordingAccepted }}
          </div>

          <section class="panel">
            <header class="panel-header">
              <div class="panel-title-group">
                <h2 class="panel-title">{{ copy.settings.recorderStatusTitle }}</h2>
                <p class="panel-subtitle mono">
                  {{ copy.settings.storageUsed }}: {{ formatNumber(recorder[3], 0) }} / {{ formatNumber(recorder[5], 0) }} ({{ recorderPercent }}%)
                </p>
              </div>
              <div class="panel-actions">
                <button type="button" class="btn btn-sm" :disabled="busy" @click="downloadRecorder('csv')">
                  <Download :size="13" aria-hidden="true" />
                  {{ copy.settings.downloadCsv }}
                </button>
                <button type="button" class="btn btn-sm" :disabled="busy" @click="downloadRecorder('json')">
                  <Download :size="13" aria-hidden="true" />
                  {{ copy.settings.downloadJson }}
                </button>
                <button
                  type="button"
                  class="btn btn-sm btn-soft"
                  :disabled="busy || recordingAccepted"
                  @click="confirmStartOpen = true"
                >
                  <BatteryCharging :size="14" aria-hidden="true" />
                  {{ copy.settings.startRecording }}
                </button>
              </div>
            </header>

            <div class="panel-body view-stack">
              <div class="storage-bar">
                <div class="storage-fill" :style="{ width: `${recorderPercent}%` }"></div>
              </div>

              <form class="form-inline" @submit.prevent="saveRecorderConfig">
                <label class="field">
                  <span class="field-label">{{ copy.settings.recorderInterval }}</span>
                  <input v-model.number="interval" type="number" :min="settings?.[0] === 3 ? 1 : 5" max="86400" required class="input mono" :disabled="busy" />
                </label>
                <label class="field">
                  <span class="field-label">{{ copy.settings.recorderFlush }}</span>
                  <input v-model.number="flush" type="number" min="1" max="8" required class="input mono" :disabled="busy" />
                </label>
                <button type="submit" class="btn btn-primary" :disabled="busy">
                  {{ copy.settings.saveRecorder }}
                </button>
              </form>
            </div>
          </section>
        </template>
      </template>

      <!-- TAB 3: WI-FI PROFILES -->
      <template v-else-if="activeTab === 'wifi'">
        <div v-if="wifiError" class="banner banner-danger" role="alert">{{ wifiError }}</div>

        <div class="split-equal">
          <section class="panel">
            <header class="panel-header">
              <div class="panel-title-group">
                <h2 class="panel-title">
                  {{ copy.settings.wifiSavedTitle }}
                  <span v-if="wifiResult?.mode === 'multi'" class="badge mono">{{ wifiProfiles.length }} / 3</span>
                </h2>
                <p class="panel-subtitle">
                  {{ wifiResult?.mode === 'single' ? copy.settings.wifiSingleSub : copy.settings.wifiSavedSub }}
                </p>
              </div>
              <div class="panel-actions">
                <button type="button" class="btn btn-xs" :disabled="busy" @click="refreshWifi">
                  <RefreshCw :size="12" :class="{ spin: busy }" aria-hidden="true" />
                </button>
                <button
                  v-if="hasSavedWifi"
                  type="button"
                  class="btn btn-sm btn-soft"
                  :disabled="busy"
                  @click="connectSavedWifi"
                >
                  {{ copy.settings.wifiConnectSaved }}
                </button>
                <button
                  v-if="wifiResult?.mode === 'multi' && wifiProfiles.length"
                  type="button"
                  class="btn btn-xs btn-danger"
                  :disabled="busy"
                  @click="forgetSavedWifi"
                >
                  <Trash2 :size="12" aria-hidden="true" />
                  {{ copy.settings.wifiForgetAll }}
                </button>
              </div>
            </header>
            <div class="panel-body view-stack">
              <template v-if="wifiResult?.mode === 'multi'">
                <div v-if="wifiProfiles.length" class="wifi-list">
                  <div v-for="(profile, idx) in wifiProfiles" :key="profile.bytes.join(',')" class="wifi-card">
                    <span class="order-pos mono">{{ idx + 1 }}</span>
                    <strong class="wifi-ssid">{{ profile.name }}</strong>
                    <button
                      type="button"
                      class="btn btn-xs btn-danger"
                      :disabled="busy"
                      @click="removeWifi(profile)"
                    >
                      <Trash2 :size="12" aria-hidden="true" />
                      {{ copy.settings.wifiRemove }}
                    </button>
                  </div>
                </div>
                <p v-else class="panel-subtitle">{{ copy.settings.wifiEmpty }}</p>
              </template>

              <template v-else-if="wifiResult?.mode === 'single'">
                <div class="wifi-card wifi-card-single">
                  <span
                    class="badge"
                    :class="wifiResult.saved ? 'badge-success' : ''"
                  >{{ wifiResult.saved ? copy.settings.wifiSingleSaved : copy.settings.wifiSingleUnsaved }}</span>
                  <strong class="wifi-ssid wifi-ssid-wrap">
                    {{ wifiStatus?.connected && wifiStatus.ssid ? wifiStatus.ssid : copy.settings.wifiCredentialHidden }}
                  </strong>
                  <button
                    v-if="wifiResult.saved"
                    type="button"
                    class="btn btn-xs btn-danger"
                    :disabled="busy"
                    @click="forgetSavedWifi"
                  >
                    <Trash2 :size="12" aria-hidden="true" />
                    {{ copy.settings.wifiForget }}
                  </button>
                </div>
              </template>

              <p v-else-if="!busy && !wifiError" class="panel-subtitle">{{ copy.settings.wifiEmpty }}</p>

              <dl v-if="wifiStatus" class="kv-list wifi-status-kv">
                <div class="kv-row">
                  <dt>{{ copy.settings.wifiStaState }}</dt>
                  <dd>
                    {{ wifiStatus.hasIp ? copy.settings.wifiHasIp : wifiStatus.connected ? copy.settings.wifiAssociated : copy.settings.wifiDisconnected }}
                  </dd>
                </div>
                <div v-if="wifiStatus.ssid" class="kv-row">
                  <dt>{{ copy.settings.wifiCurrentSsid }}</dt>
                  <dd>{{ wifiStatus.ssid }}</dd>
                </div>
                <div v-if="wifiStatus.hasIp" class="kv-row">
                  <dt>{{ copy.settings.wifiIpAddress }}</dt>
                  <dd class="mono">{{ wifiStatus.ip }}</dd>
                </div>
                <div v-if="wifiStatus.connected" class="kv-row">
                  <dt>{{ copy.settings.wifiRssi }}</dt>
                  <dd class="mono">{{ wifiStatus.rssiDbm }} dBm · CH {{ wifiStatus.channel }}</dd>
                </div>
              </dl>
            </div>
          </section>

          <section class="panel">
            <header class="panel-header">
              <h2 class="panel-title">{{ copy.settings.wifiAddTitle }}</h2>
              <button type="button" class="btn btn-sm" :disabled="busy || !(runtimeFlags & 8)" @click="scanWifi">
                <RefreshCw :size="14" :class="{ spin: wifiScanning }" />
                {{ wifiScanning ? copy.settings.wifiScanning : copy.settings.wifiScan }}
              </button>
            </header>
            <form class="panel-body view-stack" @submit.prevent="saveWifi">
              <p v-if="!(runtimeFlags & 8)" class="muted">{{ copy.settings.wifiScanUnsupported }}</p>
              <div v-if="wifiScanResults !== null" class="view-stack">
                <p class="muted">{{ wifiScanResults.length ? `${copy.settings.wifiScanFound} ${wifiScanResults.length} / ${wifiScanTotal}` : copy.settings.wifiScanEmpty }}</p>
                <button v-for="network in wifiScanResults" :key="network.ssid" type="button" class="btn wifi-scan-result" :disabled="busy" :aria-pressed="wifiSsid === network.ssid" @click="selectWifiNetwork(network)">
                  <span>{{ network.ssid }}</span>
                  <small>{{ network.rssiDbm }} dBm · CH {{ network.channel }} · {{ network.auth === 0 ? copy.settings.wifiOpen : copy.settings.wifiSecured }}</small>
                </button>
              </div>
              <label class="field">
                <span class="field-label">{{ copy.settings.wifiSsid }}</span>
                <input
                  v-model="wifiSsid"
                  class="input"
                  maxlength="32"
                  required
                  autocomplete="off"
                  :disabled="busy"
                />
              </label>
              <label class="field">
                <span class="field-label">{{ copy.settings.wifiPassword }}</span>
                <input
                  v-model="wifiPassword"
                  type="password"
                  class="input"
                  maxlength="63"
                  autocomplete="new-password"
                  :disabled="busy"
                />
              </label>
              <div v-if="wifiListFull" class="banner banner-warning">
                {{ copy.settings.wifiLimitHint }}
              </div>
              <div>
                <button type="submit" class="btn btn-primary" :disabled="busy || !wifiSsid || wifiListFull">
                  <Plus :size="14" aria-hidden="true" />
                  {{ copy.settings.wifiSave }}
                </button>
              </div>
            </form>
          </section>
        </div>
      </template>
      <RtcSettings
        v-else-if="activeTab === 'rtc'"
        :has-saved-wifi="wifiResult === null ? null : hasSavedWifi"
        :wifi-status="wifiStatus"
      />
      <HaSettings
        v-else-if="activeTab === 'ha'"
        :supported="runtimeFlags"
      />
    </template>

    <ConfirmDialog
      :open="confirmResetOpen"
      :title="copy.settings.resetConfirmTitle"
      :body="copy.settings.resetConfirmBody"
      danger
      @cancel="confirmResetOpen = false"
      @confirm="confirmResetDefaults"
    />

    <ConfirmDialog
      :open="confirmStartOpen"
      :title="copy.settings.startConfirmTitle"
      :body="copy.settings.startConfirmBody"
      @cancel="confirmStartOpen = false"
      @confirm="confirmStartRecording"
    />
  </div>
</template>

<style scoped>
.settings-tabs {
  display: flex;
  align-items: center;
}

.settings-tabs .segmented {
  flex-wrap: wrap;
}

.setting-list {
  display: flex;
  flex-direction: column;
}

.setting-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 14px;
  padding: 11px 0;
  border-bottom: 1px solid var(--border-subtle);
}

.setting-row:first-child {
  padding-top: 0;
}

.setting-row:last-child {
  border-bottom: 0;
  padding-bottom: 0;
}

.setting-row-stack {
  flex-direction: column;
  align-items: stretch;
  gap: 8px;
}

.setting-info {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.setting-info strong {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}

.setting-info span {
  font-size: 11.5px;
  color: var(--text-muted);
}

.inline-action {
  display: flex;
  align-items: center;
  gap: 6px;
  flex: none;
}

.num-input {
  width: 82px;
}

.slider-row {
  display: flex;
  align-items: center;
  gap: 10px;
}

.range {
  flex: 1;
  accent-color: var(--accent);
}

.sub-block {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.chip-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 6px;
}

.wifi-scan-result {
  height: auto;
  min-height: 36px;
  padding: 8px 12px;
  line-height: 1.35;
  justify-content: space-between;
  text-align: left;
  white-space: normal;
  overflow-wrap: anywhere;
}

.wifi-scan-result[aria-pressed="true"] {
  background: var(--accent-soft);
  border-color: var(--accent-border);
  color: var(--accent);
}

.page-chip {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  padding: 8px 10px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
  color: var(--text-primary);
  font-size: 12.5px;
  cursor: pointer;
  text-align: left;
  transition: border-color 0.14s ease, background-color 0.14s ease;
}

.page-chip:hover:not(:disabled) {
  border-color: var(--border-strong);
}

.page-chip small {
  font-size: 11px;
  color: var(--success);
}

.page-chip[data-hidden="true"] {
  background: var(--warning-soft);
  border-color: var(--warning-border);
  color: var(--warning);
}

.page-chip[data-hidden="true"] small {
  color: var(--warning);
}

.order-list {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.order-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 6px 8px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
}

.order-pos {
  width: 22px;
  height: 22px;
  border-radius: var(--radius-xs);
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  display: grid;
  place-items: center;
  font-size: 11.5px;
  font-weight: 650;
  color: var(--text-secondary);
  flex: none;
}

.order-name {
  flex: 1;
  font-size: 13px;
  font-weight: 560;
}

.order-fixed {
  font-size: 11px;
  color: var(--text-muted);
}

.order-btns {
  display: flex;
  gap: 2px;
}

.storage-bar {
  height: 10px;
  border-radius: var(--radius-pill);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
  overflow: hidden;
}

.storage-fill {
  height: 100%;
  background: var(--accent);
  transition: width 0.25s ease;
}

.form-inline {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 12px;
}

.wifi-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.wifi-card {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 9px 10px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
}

.wifi-card-single {
  flex-wrap: wrap;
}

.wifi-card .badge,
.wifi-card .btn {
  flex: none;
}

.wifi-ssid {
  flex: 1;
  min-width: 0;
  font-size: 13px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.wifi-ssid-wrap {
  min-width: 140px;
  white-space: normal;
  overflow: visible;
  text-overflow: clip;
  line-height: 1.4;
}
</style>
