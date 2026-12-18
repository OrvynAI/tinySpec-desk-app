import { computed, ref, watch } from 'vue'
import {
  connectTinySpec,
  disconnectTinySpec,
  isDesktopRuntime,
  readDevicePower,
  readFlickerWaveform,
  readLiveMetric,
  readLiveSpectrum,
  requestManagement,
  requestSamplingWindow,
  SAMPLING_MASK,
  scanTinySpec,
  setDevicePage,
  type ColorMetricData,
  type ConnectedDevice,
  type DeviceCandidate,
  type DevicePower,
  type FlickerMetricData,
  type LiveMetric,
  type LiveSpectrum,
  type LiveWaveform,
  type MetricKind,
  type UltravioletMetricData,
  type AmbientLightMetricData,
} from '../services/desktop'
import { useI18n } from './useI18n'
import { useToast } from './useToast'

export type ViewId =
  | 'spectrum'
  | 'quality'
  | 'cie'
  | 'flicker'
  | 'uv'
  | 'plant'
  | 'settings'
  | 'updates'
  | 'diagnostics'

export type ConnectionPhase = 'idle' | 'connecting' | 'connected' | 'disconnecting' | 'lost'

const ALL_METRICS: MetricKind[] = ['color', 'illuminance', 'ultraviolet', 'flicker', 'ambientLight']
const AUTO_SYNC_KEY = 'tinyspec.autoSyncPage'

export const VIEW_TO_DEVICE_PAGE: Partial<Record<ViewId, number>> = {
  spectrum: 0,
  cie: 1,
  uv: 4,
  flicker: 5,
  quality: 7,
  plant: 8,
}

const storedAutoSync = typeof localStorage !== 'undefined' ? localStorage.getItem(AUTO_SYNC_KEY) : null
const autoSyncPage = ref<boolean>(storedAutoSync === 'true')
watch(autoSyncPage, (val) => {
  if (typeof localStorage !== 'undefined') localStorage.setItem(AUTO_SYNC_KEY, String(val))
})

const backgroundWindowSupported = ref<boolean | null>(null)
let lastWindowMask = 0
let nextWindowRenewAt = 0

function desiredSamplingMask(view: ViewId): number {
  const base = SAMPLING_MASK.SPECTRUM | SAMPLING_MASK.UV | SAMPLING_MASK.ALS
  if (view === 'flicker') return base | SAMPLING_MASK.FLICKER
  if (view === 'plant') return base | SAMPLING_MASK.PLANT
  return base
}

const activeView = ref<ViewId>('spectrum')
const drawerOpen = ref(false)
const phase = ref<ConnectionPhase>('idle')
const scanning = ref(false)
const scanned = ref(false)
const devices = ref<DeviceCandidate[]>([])
const scanErrors = ref<string[]>([])
const selectedId = ref('')
const lastConnectedId = ref('')
const instrument = ref<ConnectedDevice | undefined>()
const connectionError = ref('')

const pageBusy = ref(false)
const syncingPage = ref(false)
const lastSyncedPage = ref<number | null>(null)
const remotePageSupported = ref<boolean | null>(null)
let pendingSyncPromise: Promise<boolean> | null = null
let pendingSyncTarget: number | null = null

const power = ref<DevicePower | undefined>()
const powerState = ref<'loading' | 'unsupported' | 'error' | 'ready'>('loading')
let powerSupported: boolean | undefined
let nextPowerRead = 0

const spectrum = ref<LiveSpectrum | undefined>()
const heldFrame = ref<LiveSpectrum | undefined>()
const stale = ref(false)
const metrics = ref<Partial<Record<MetricKind, LiveMetric>>>({})
const metricTimes: Partial<Record<MetricKind, { timestamp: number; at: number }>> = {}

const waveform = ref<LiveWaveform | undefined>()
const waveformBusy = ref(false)
const waveformError = ref('')

let pollTimer: ReturnType<typeof setTimeout> | undefined
let scanTimer: ReturnType<typeof setInterval> | undefined
let pollingGeneration = 0
let lastFrameAt = 0
let metricCursor = 0
let lifecycleStarted = false

const connected = computed(() => phase.value === 'connected')
const busy = computed(() => phase.value === 'connecting' || phase.value === 'disconnecting')
const visibleFrame = computed(() => heldFrame.value ?? spectrum.value)
const selectedDevice = computed(() => devices.value.find(item => item.id === selectedId.value))

const connectedWifiIp = computed<string | null>(() => {
  if (!connected.value || instrument.value?.transport !== 'Wi-Fi') return null
  const id = lastConnectedId.value
  if (!id.startsWith('wifi:')) return null
  const endpoint = id.slice(5)
  return endpoint.split(':')[0] || null
})

const spectrumPoints = computed<[number, number][]>(() => visibleFrame.value?.relativeSpectrum?.points ?? [])

const rawPoints = computed<[number, number][]>(() => {
  const frame = visibleFrame.value
  if (!frame) return []
  return frame.wavelengthNm.map((nm, index) => [nm, frame.counts[index]])
})

const peakWavelengthNm = computed<number | null>(() => {
  const pts = spectrumPoints.value
  if (!pts.length) return null
  let bestNm = pts[0][0]
  let bestVal = pts[0][1]
  for (const [nm, val] of pts) {
    if (val > bestVal) {
      bestVal = val
      bestNm = nm
    }
  }
  return bestVal > 0 ? bestNm : null
})

function sampleOf(kind: MetricKind): Extract<LiveMetric, { state: 'sample' }> | undefined {
  const entry = metrics.value[kind]
  return entry?.state === 'sample' && entry.data.kind === kind ? entry : undefined
}

const colorFrame = computed(() => sampleOf('color'))
const colorData = computed<ColorMetricData | undefined>(() => {
  const data = colorFrame.value?.data
  return data?.kind === 'color' ? data : undefined
})

const illuminanceLux = computed<number | null>(() => {
  if (colorData.value?.tcsLux != null) return colorData.value.tcsLux
  const data = sampleOf('illuminance')?.data
  return data?.kind === 'illuminance' ? data.lux : null
})

const illuminanceSource = computed<'tcs' | 'ltr' | null>(() => {
  if (colorData.value?.tcsLux != null) return 'tcs'
  const data = sampleOf('illuminance')?.data
  if (data?.kind === 'illuminance' && data.lux != null) return 'ltr'
  return null
})

const alsData = computed<AmbientLightMetricData | undefined>(() => {
  const data = sampleOf('ambientLight')?.data
  return data?.kind === 'ambientLight' ? data : undefined
})

const uvFrame = computed(() => sampleOf('ultraviolet'))
const uvData = computed<UltravioletMetricData | undefined>(() => {
  const data = uvFrame.value?.data
  return data?.kind === 'ultraviolet' ? data : undefined
})

const flickerFrame = computed(() => sampleOf('flicker'))
const flickerData = computed<FlickerMetricData | undefined>(() => {
  const data = flickerFrame.value?.data
  return data?.kind === 'flicker' ? data : undefined
})

function stopPolling() {
  pollingGeneration += 1
  if (pollTimer !== undefined) {
    clearTimeout(pollTimer)
    pollTimer = undefined
  }
  instrument.value = undefined
  power.value = undefined
  powerState.value = 'loading'
  powerSupported = undefined
  nextPowerRead = 0
  spectrum.value = undefined
  heldFrame.value = undefined
  stale.value = false
  metrics.value = {}
  for (const kind of ALL_METRICS) delete metricTimes[kind]
  metricCursor = 0
  waveform.value = undefined
  waveformBusy.value = false
  waveformError.value = ''
  lastSyncedPage.value = null
  remotePageSupported.value = null
  syncingPage.value = false
  pendingSyncPromise = null
  pendingSyncTarget = null
  backgroundWindowSupported.value = null
  lastWindowMask = 0
  nextWindowRenewAt = 0
}

function nextMetricKind(): MetricKind {
  // Prioritize the metric directly relevant to the active view every alternate cycle.
  const priorityMap: Partial<Record<ViewId, MetricKind>> = {
    cie: 'color',
    quality: 'color',
    diagnostics: 'color',
    uv: 'ultraviolet',
    flicker: 'flicker',
  }
  const priority = priorityMap[activeView.value]
  if (priority && metricCursor % 2 === 0) {
    metricCursor = (metricCursor + 1) % (ALL_METRICS.length * 2)
    return priority
  }
  const kind = ALL_METRICS[Math.floor(metricCursor / 2) % ALL_METRICS.length]
  metricCursor = (metricCursor + 1) % (ALL_METRICS.length * 2)
  return kind
}

async function pollPower(generation: number) {
  if (powerSupported === false) return
  try {
    if (powerSupported === undefined) {
      const capabilities = await requestManagement({ action: 'capabilities' })
      if (generation !== pollingGeneration) return
      powerSupported = Boolean(capabilities.getUint32(0, true) & 4)
      if (!powerSupported) {
        powerState.value = 'unsupported'
        return
      }
    }
    const sample = await readDevicePower()
    if (generation !== pollingGeneration) return
    power.value = sample
    powerState.value = 'ready'
  } catch {
    if (generation !== pollingGeneration) return
    power.value = undefined
    powerState.value = powerSupported ? 'error' : 'unsupported'
    powerSupported ??= false
  } finally {
    if (generation === pollingGeneration) {
      nextPowerRead = powerSupported ? performance.now() + 15_000 : Infinity
    }
  }
}

async function pollMetric(generation: number) {
  const kind = nextMetricKind()
  try {
    const metric = await readLiveMetric(kind)
    if (generation !== pollingGeneration) return
    const now = performance.now()
    const previous = metricTimes[kind]
    if (metric.state === 'sample') {
      if (previous?.timestamp !== metric.timestampMs) {
        metricTimes[kind] = { timestamp: metric.timestampMs, at: now }
        metrics.value = { ...metrics.value, [kind]: metric }
      } else if (now - previous.at > 7000) {
        metrics.value = { ...metrics.value, [kind]: { state: 'sensorError', code: -6 } }
      } else {
        metrics.value = { ...metrics.value, [kind]: metric }
      }
    } else if (metric.state !== 'sensorError' || metric.code !== -6 || !previous || now - previous.at > 7000) {
      metrics.value = { ...metrics.value, [kind]: metric }
    }
  } catch (cause) {
    if (generation !== pollingGeneration) return
    const copyMap = { ...metrics.value }
    delete copyMap[kind]
    metrics.value = copyMap
    console.error('read live metric', kind, cause)
  }
}

async function renewBackgroundWindow(generation: number, forceMask?: number) {
  if (backgroundWindowSupported.value === false) return false
  const mask = forceMask ?? desiredSamplingMask(activeView.value)
  const now = performance.now()
  if (forceMask === undefined && mask === lastWindowMask && now < nextWindowRenewAt) {
    return false
  }
  try {
    await requestSamplingWindow(mask, 50)
    if (generation !== pollingGeneration) return false
    backgroundWindowSupported.value = true
    const changed = mask !== lastWindowMask
    lastWindowMask = mask
    nextWindowRenewAt = performance.now() + 2200
    return changed
  } catch (cause) {
    if (generation !== pollingGeneration) return false
    const msg = String(cause)
    if (msg.includes('unavailable') || msg.includes('Unsupported') || msg.includes('rejected (5)')) {
      backgroundWindowSupported.value = false
    } else {
      // Transient status 7 (e.g., active flash session); back off briefly.
      nextWindowRenewAt = performance.now() + 1000
    }
    return false
  }
}

async function ensureBackgroundSampling(extraMask = 0): Promise<boolean> {
  if (!connected.value) return false
  const mask = desiredSamplingMask(activeView.value) | extraMask
  return renewBackgroundWindow(pollingGeneration, mask)
}

async function pollLoop(generation: number) {
  try {
    await renewBackgroundWindow(generation)
    if (generation !== pollingGeneration) return
    const frame = await readLiveSpectrum()
    if (generation !== pollingGeneration) return
    if (frame) {
      spectrum.value = frame
      lastFrameAt = performance.now()
    }
    stale.value = performance.now() - lastFrameAt >= 7000
    await pollMetric(generation)
    if (generation !== pollingGeneration) return
    if (performance.now() >= nextPowerRead) {
      await pollPower(generation)
    }
    if (generation !== pollingGeneration) return
    pollTimer = setTimeout(() => void pollLoop(generation), 240)
  } catch (cause) {
    if (generation !== pollingGeneration) return
    stopPolling()
    phase.value = 'lost'
    console.error('read live spectrum', cause)
  }
}

async function scan(silent = false) {
  if (!isDesktopRuntime()) {
    scanned.value = true
    return
  }
  if (scanning.value || connected.value || busy.value) return
  scanning.value = true
  if (!silent) connectionError.value = ''
  const previous = selectedId.value
  try {
    const result = await scanTinySpec()
    // Guard against race if user connected while scanning finished
    if (connected.value || busy.value) return
    devices.value = result.devices
    scanErrors.value = result.errors
    selectedId.value =
      devices.value.find(item => item.id === previous)?.id
      ?? devices.value.find(item => item.id === lastConnectedId.value)?.id
      ?? (devices.value[0]?.id ?? '')
    scanned.value = true
  } catch (cause) {
    if (!silent) {
      devices.value = []
      selectedId.value = ''
      scanErrors.value = []
      connectionError.value = String(cause)
    }
  } finally {
    scanning.value = false
  }
}

async function connect(targetId?: string) {
  const id = targetId ?? selectedId.value
  if (!id || busy.value || connected.value) return
  selectedId.value = id
  stopPolling()
  connectionError.value = ''
  phase.value = 'connecting'
  const toast = useToast()
  const { copy } = useI18n()
  try {
    const info = await connectTinySpec(id)
    instrument.value = info
    lastConnectedId.value = id
    phase.value = 'connected'
    lastFrameAt = performance.now()
    drawerOpen.value = false
    toast.success(`${copy.value.connection.connected}: ${info.model} (${info.transport})`)
    void pollLoop(pollingGeneration)
  } catch (cause) {
    phase.value = 'idle'
    connectionError.value = String(cause)
  }
}

async function disconnect() {
  if (!connected.value && phase.value !== 'lost') return
  stopPolling()
  connectionError.value = ''
  phase.value = 'disconnecting'
  try {
    await disconnectTinySpec()
  } catch (cause) {
    connectionError.value = String(cause)
  } finally {
    phase.value = 'idle'
    void scan(true)
  }
}

function toggleHold() {
  if (!spectrum.value && !heldFrame.value) return
  heldFrame.value = heldFrame.value ? undefined : spectrum.value
}

async function switchInstrumentPage(pageIndex: number, silent = false): Promise<boolean> {
  if (!connected.value || pageBusy.value) return false
  const toast = useToast()
  const { copy } = useI18n()
  pageBusy.value = true
  const wirelessSwitch =
    (instrument.value?.transport === 'Wi-Fi' && pageIndex === 6) ||
    (instrument.value?.transport === 'BLE' && pageIndex === 3)
  try {
    await setDevicePage(pageIndex)
    lastSyncedPage.value = pageIndex
    remotePageSupported.value = true
    if (!silent) {
      toast.success(`${copy.value.connection.pageAccepted} (${copy.value.instrumentPages[pageIndex]})`)
    }
    return true
  } catch (cause) {
    const failure = String(cause)
    if (!silent) {
      if (wirelessSwitch && !failure.startsWith('Runtime query rejected')) {
        toast.warning(copy.value.connection.pageLinkUncertain)
      } else {
        toast.error(failure)
      }
    } else if (failure.includes('Unsupported') || failure.includes('rejected (5)')) {
      remotePageSupported.value = false
    }
    return false
  } finally {
    pageBusy.value = false
  }
}

/**
 * Automatically switches the connected instrument to the page corresponding to `view`.
 * Returns `true` if a page switch was actually sent to the instrument, `false` if already synced or skipped.
 */
async function ensureViewDevicePage(view: ViewId = activeView.value): Promise<boolean> {
  if (!connected.value || !autoSyncPage.value || remotePageSupported.value === false) return false
  const target = VIEW_TO_DEVICE_PAGE[view]
  if (target === undefined) return false
  if (lastSyncedPage.value === target && !pendingSyncPromise) return false
  if (pendingSyncPromise && pendingSyncTarget === target) {
    return pendingSyncPromise
  }
  const previousSync = pendingSyncPromise
  const generation = pollingGeneration
  pendingSyncTarget = target
  syncingPage.value = true
  const run = (async () => {
    try {
      if (previousSync) {
        await previousSync.catch(() => false)
      }
      if (!connected.value || generation !== pollingGeneration || activeView.value !== view) {
        return false
      }
      if (lastSyncedPage.value === target) return false
      return await switchInstrumentPage(target, true)
    } finally {
      if (pendingSyncTarget === target) {
        pendingSyncPromise = null
        pendingSyncTarget = null
        syncingPage.value = false
      }
    }
  })()
  pendingSyncPromise = run
  return run
}

watch(
  [activeView, connected, autoSyncPage],
  ([view, isConn, enabled]) => {
    if (!isConn) return
    nextWindowRenewAt = 0
    void renewBackgroundWindow(pollingGeneration, desiredSamplingMask(view))
    if (enabled && VIEW_TO_DEVICE_PAGE[view] !== undefined) {
      void ensureViewDevicePage(view)
    }
  },
)

async function captureWaveform() {
  if (!connected.value || waveformBusy.value) return
  const generation = pollingGeneration
  const { copy } = useI18n()
  waveformBusy.value = true
  waveformError.value = ''
  try {
    const result = await readFlickerWaveform()
    if (generation !== pollingGeneration) return
    waveform.value = result ?? undefined
    if (!result) {
      waveformError.value = copy.value.flicker.noWaveform
    }
  } catch (cause) {
    if (generation !== pollingGeneration) return
    waveformError.value = String(cause)
  } finally {
    if (generation === pollingGeneration) waveformBusy.value = false
  }
}

function startLifecycle() {
  if (lifecycleStarted) return
  lifecycleStarted = true
  void scan(false)
  scanTimer = setInterval(() => {
    if ((phase.value === 'idle' || phase.value === 'lost') && !scanning.value) {
      void scan(true)
    }
  }, 15_000)
}

function stopLifecycle() {
  if (scanTimer !== undefined) {
    clearInterval(scanTimer)
    scanTimer = undefined
  }
  stopPolling()
  lifecycleStarted = false
}

export function useInstrument() {
  return {
    activeView,
    drawerOpen,
    phase,
    scanning,
    scanned,
    devices,
    scanErrors,
    selectedId,
    lastConnectedId,
    selectedDevice,
    instrument,
    connectionError,
    connected,
    busy,
    connectedWifiIp,
    power,
    powerState,
    spectrum,
    heldFrame,
    visibleFrame,
    stale,
    spectrumPoints,
    rawPoints,
    peakWavelengthNm,
    metrics,
    colorFrame,
    colorData,
    illuminanceLux,
    illuminanceSource,
    alsData,
    uvFrame,
    uvData,
    flickerFrame,
    flickerData,
    waveform,
    waveformBusy,
    waveformError,
    pageBusy,
    autoSyncPage,
    syncingPage,
    lastSyncedPage,
    backgroundWindowSupported,
    scan,
    connect,
    disconnect,
    toggleHold,
    switchInstrumentPage,
    ensureViewDevicePage,
    ensureBackgroundSampling,
    captureWaveform,
    startLifecycle,
    stopLifecycle,
  }
}
