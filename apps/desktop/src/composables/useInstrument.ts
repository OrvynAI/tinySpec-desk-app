import { computed, ref, watch } from 'vue'
import {
  connectTinySpec,
  disconnectTinySpec,
  isDesktopRuntime,
  onInstrumentConnectionLost,
  readDevicePower,
  decodeRtcEnabled,
  decodeRtcStatus,
  decodeRtcTimezone,
  type ConnectionLostEvent,
  type RtcStatus,
  type ManagementAction,
  readFlickerWaveform,
  readLiveMetric,
  readLiveSpectrum,
  requestManagement,
  requestSamplingWindow,
  SAMPLING_MASK,
  scanTinySpec,
  DEVICE_PAGE_RELEASE,
  DEVICE_PAGE_STANDBY,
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
  | 'glass'
  | 'blueLight'
  | 'flicker'
  | 'flash'
  | 'ir'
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
  glass: 9,
  blueLight: 10,
  flash: 11,
  // IR uses a dynamically selected page once its sampling source is known.
  ir: 0,
}

const storedAutoSync = typeof localStorage !== 'undefined' ? localStorage.getItem(AUTO_SYNC_KEY) : null
const autoSyncPage = ref<boolean>(storedAutoSync === 'true')
watch(autoSyncPage, (val) => {
  if (typeof localStorage !== 'undefined') localStorage.setItem(AUTO_SYNC_KEY, String(val))
})

const backgroundWindowSupported = ref<boolean | null>(null)
const flashSessionActive = ref(false)
const recorderDownloadActive = ref(false)
const pollingSuspended = computed(() => flashSessionActive.value || recorderDownloadActive.value)
let lastWindowMask = 0
let nextWindowRenewAt = 0

// The spectrum overview displays the additional live metric cards. Other pages
// only request the sensor modes used by their own measurements.
const PAGE_SAMPLING: Record<ViewId, { mask: number; spectrum?: boolean; metrics?: MetricKind[] }> = {
  spectrum: { mask: SAMPLING_MASK.SPECTRUM | SAMPLING_MASK.UV | SAMPLING_MASK.ALS | SAMPLING_MASK.FLICKER, spectrum: true, metrics: ALL_METRICS },
  quality: { mask: SAMPLING_MASK.SPECTRUM, metrics: ['color'] },
  cie: { mask: SAMPLING_MASK.SPECTRUM, metrics: ['color'] },
  glass: { mask: SAMPLING_MASK.SPECTRUM | SAMPLING_MASK.UV },
  blueLight: { mask: SAMPLING_MASK.SPECTRUM },
  flicker: { mask: SAMPLING_MASK.FLICKER, metrics: ['flicker'] },
  flash: { mask: 0 },
  // IR renews its own device-side lease through the waveform query.
  ir: { mask: 0 },
  uv: { mask: SAMPLING_MASK.UV, metrics: ['ultraviolet'] },
  plant: { mask: SAMPLING_MASK.PLANT },
  settings: { mask: 0 },
  updates: { mask: 0 },
  diagnostics: { mask: SAMPLING_MASK.SPECTRUM, metrics: ['color'] },
}

// Runtime 0x63 expiry is per sensor bit, so renew short leases. A page
// change stops extending the previous page's demand even on older firmware.
const WINDOW_DURATION_100MS = 20
const WINDOW_RENEW_MS = 750
let pendingWindow: Promise<boolean> | undefined
let samplingViewRevision = 0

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
const irHighSpeedSupported = ref<boolean | null>(null)
let pendingSyncPromise: Promise<boolean> | null = null
let pendingSyncTarget: number | null = null
let standbyRequestedForGeneration = -1

const power = ref<DevicePower | undefined>()
const powerState = ref<'loading' | 'unsupported' | 'error' | 'ready'>('loading')
let powerSupported: boolean | undefined
let nextPowerRead = 0
const rtc = ref<RtcStatus | null | undefined>()
const rtcEnabled = ref<boolean | null | undefined>()
const rtcTimezone = ref<number | null | undefined>()
const rtcError = ref('')
const rtcBusy = ref(false)
let nextRtcRead = 0
let rtcOperation = 0

async function loadRtcEnabled(generation: number) {
  if (!connected.value || rtcEnabled.value !== undefined) return
  try {
    const enabled = decodeRtcEnabled(await requestManagement({ action: 'rtcEnabled', deviceId: lastConnectedId.value }))
    if (generation === pollingGeneration) rtcEnabled.value = enabled
  } catch {
    if (generation === pollingGeneration) rtcEnabled.value = null
  }
}

async function loadRtcTimezone(generation: number) {
  if (!connected.value || rtcTimezone.value !== undefined) return
  try {
    const tz = decodeRtcTimezone(await requestManagement({ action: 'rtcTimezone', deviceId: lastConnectedId.value }))
    if (generation === pollingGeneration) rtcTimezone.value = tz
  } catch {
    if (generation === pollingGeneration) rtcTimezone.value = null
  }
}

async function operateRtc(action: ManagementAction) {
  if (!connected.value || rtcBusy.value) return
  const generation = pollingGeneration
  const operation = ++rtcOperation
  rtcBusy.value = true
  rtcError.value = ''
  try {
    const status = decodeRtcStatus(await requestManagement(action))
    if (generation === pollingGeneration) rtc.value = status
  } catch (cause) {
    if (generation !== pollingGeneration) return
    if (handleTransportFailure(cause)) return
    rtcError.value = String(cause)
  } finally {
    if (operation === rtcOperation) rtcBusy.value = false
  }
}

async function setRtcTimezone(offsetMinutes: number) {
  if (!connected.value || rtcBusy.value) return
  const generation = pollingGeneration
  const operation = ++rtcOperation
  rtcBusy.value = true
  rtcError.value = ''
  try {
    const saved = decodeRtcTimezone(
      await requestManagement({
        action: 'rtcTimezone',
        deviceId: lastConnectedId.value,
        serial: instrument.value?.serialNumber ?? '',
        offsetMinutes,
      }),
    )
    if (generation === pollingGeneration) rtcTimezone.value = saved
  } catch (cause) {
    if (generation !== pollingGeneration) return
    if (handleTransportFailure(cause)) return
    rtcError.value = String(cause)
  } finally {
    if (operation === rtcOperation) rtcBusy.value = false
  }
}

async function setRtcEnabled(enabled: boolean) {
  if (!connected.value || rtcBusy.value) return
  const generation = pollingGeneration
  const operation = ++rtcOperation
  rtcBusy.value = true
  rtcError.value = ''
  try {
    const saved = decodeRtcEnabled(
      await requestManagement({
        action: 'rtcEnabled',
        deviceId: lastConnectedId.value,
        serial: instrument.value?.serialNumber ?? '',
        enabled,
      }),
    )
    if (generation !== pollingGeneration) return
    rtcEnabled.value = saved
    const status = decodeRtcStatus(
      await requestManagement({ action: 'rtcStatus', deviceId: lastConnectedId.value }),
    )
    if (generation === pollingGeneration) {
      rtc.value = status
      if (saved === true) nextRtcRead = 0
    }
  } catch (cause) {
    if (generation !== pollingGeneration) return
    if (handleTransportFailure(cause)) return
    rtcError.value = String(cause)
  } finally {
    if (operation === rtcOperation) rtcBusy.value = false
  }
}

function syncRtc() {
  return operateRtc({ action: 'rtcSync', deviceId: lastConnectedId.value, serial: instrument.value?.serialNumber ?? '', automatic: false })
}

function configureRtc(sources: number, interval: number) {
  return operateRtc({ action: 'rtcConfigure', deviceId: lastConnectedId.value, serial: instrument.value?.serialNumber ?? '', sources, interval })
}

async function pollRtc() {
  if (!isDesktopRuntime() || rtc.value === null || rtcBusy.value || pollingSuspended.value || performance.now() < nextRtcRead) return
  nextRtcRead = performance.now() + 10000
  if (rtc.value === undefined) {
    await operateRtc({ action: 'rtcStatus', deviceId: lastConnectedId.value })
    if (rtc.value) {
      await loadRtcEnabled(pollingGeneration)
      await loadRtcTimezone(pollingGeneration)
      if (rtcEnabled.value !== false) nextRtcRead = 0
    } else if (rtc.value === null) {
      rtcEnabled.value = null
      rtcTimezone.value = null
    }
  } else if (rtcEnabled.value === false) {
    await operateRtc({ action: 'rtcStatus', deviceId: lastConnectedId.value })
  } else {
    await operateRtc({ action: 'rtcSync', deviceId: lastConnectedId.value, serial: instrument.value?.serialNumber ?? '', automatic: true })
  }
}
let nextWifiActivity = 0
const SESSION_HEARTBEAT_INTERVAL_MS = 2000

const spectrum = ref<LiveSpectrum | undefined>()
const heldFrame = ref<LiveSpectrum | undefined>()
const stale = ref(false)
const metrics = ref<Partial<Record<MetricKind, LiveMetric>>>({})
const metricTimes: Partial<Record<MetricKind, { timestamp: number; at: number }>> = {}

const waveform = ref<LiveWaveform | undefined>()
const waveformBusy = ref(false)
const waveformError = ref('')
const WAVEFORM_REFRESH_MS = 1000
let nextWaveformRead = 0

let pollTimer: ReturnType<typeof setTimeout> | undefined
let scanTimer: ReturnType<typeof setInterval> | undefined
let unlistenConnectionLost: (() => void) | undefined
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
    if ((nm - 380) % 8 !== 0) continue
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
  nextRtcRead = 0
  rtcOperation++
  rtcBusy.value = false
  rtc.value = undefined
  rtcEnabled.value = undefined
  rtcTimezone.value = undefined
  rtcError.value = ''
  nextWifiActivity = 0
  spectrum.value = undefined
  heldFrame.value = undefined
  stale.value = false
  metrics.value = {}
  for (const kind of ALL_METRICS) delete metricTimes[kind]
  metricCursor = 0
  waveform.value = undefined
  waveformBusy.value = false
  waveformError.value = ''
  nextWaveformRead = 0
  lastSyncedPage.value = null
  remotePageSupported.value = null
  irHighSpeedSupported.value = null
  syncingPage.value = false
  pendingSyncPromise = null
  pendingSyncTarget = null
  backgroundWindowSupported.value = null
  flashSessionActive.value = false
  recorderDownloadActive.value = false
  lastWindowMask = 0
  nextWindowRenewAt = 0
  pendingWindow = undefined
}

function isRemoteRevokedError(cause: unknown): boolean {
  return String(cause).includes('rejected (8)')
}

function isLinkLostError(cause: unknown): boolean {
  const msg = String(cause).toLowerCase()
  return (
    msg.includes('broken pipe') ||
    msg.includes('no active device') ||
    msg.includes('usb session closed') ||
    msg.includes('usb query timed out') ||
    msg.includes('bluetooth read timed out') ||
    msg.includes('bluetooth write timed out') ||
    msg.includes('device not configured') ||
    msg.includes('input/output error') ||
    msg.includes('deadline has elapsed') ||
    msg.includes('not connected') ||
    msg.includes('disconnected') ||
    msg.includes('connection reset') ||
    msg.includes('connection refused') ||
    msg.includes('connection aborted') ||
    msg.includes('disappeared')
  )
}

function handleConnectionLost(reason: ConnectionLostEvent['reason'], cause?: unknown) {
  if (reason === 'revoked') {
    void handleRemoteRevoked()
    return
  }
  if (!connected.value && phase.value !== 'connecting') return
  stopPolling()
  if (reason === 'released') {
    connectionError.value = ''
    phase.value = 'idle'
    return
  }
  phase.value = 'lost'
  const toast = useToast()
  const { copy } = useI18n()
  toast.warning?.(copy.value.connection.lostToast)
  if (cause !== undefined) {
    console.error('instrument connection lost', cause)
  }
  void disconnectTinySpec().catch(() => {})
  void scan(true)
}

function handleTransportFailure(cause: unknown): boolean {
  if (isRemoteRevokedError(cause)) {
    handleConnectionLost('revoked', cause)
    return true
  }
  if (isLinkLostError(cause)) {
    handleConnectionLost('lost', cause)
    return true
  }
  return false
}

async function handleRemoteRevoked() {
  if (!connected.value && phase.value !== 'lost') return
  stopPolling()
  connectionError.value = ''
  phase.value = 'disconnecting'
  const toast = useToast()
  const { copy } = useI18n()
  try {
    await disconnectTinySpec().catch(() => {})
  } finally {
    phase.value = 'idle'
    toast.warning?.(copy.value.connection.remoteRevokedToast)
    void scan(true)
  }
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
  } catch (cause) {
    if (generation !== pollingGeneration) return
    if (handleTransportFailure(cause)) return
    power.value = undefined
    powerState.value = powerSupported ? 'error' : 'unsupported'
    powerSupported ??= false
  } finally {
    if (generation === pollingGeneration) {
      nextPowerRead = powerSupported ? performance.now() + 15_000 : Infinity
    }
  }
}

async function pollMetric(generation: number, kind: MetricKind, revision: number) {
  try {
    const metric = await readLiveMetric(kind)
    if (generation !== pollingGeneration || revision !== samplingViewRevision) return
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
    if (generation !== pollingGeneration || revision !== samplingViewRevision) return
    if (handleTransportFailure(cause)) return
    const copyMap = { ...metrics.value }
    delete copyMap[kind]
    metrics.value = copyMap
    console.error('read live metric', kind, cause)
  }
}

async function renewBackgroundWindow(generation: number, view: ViewId): Promise<boolean> {
  if (generation !== pollingGeneration || view !== activeView.value ||
      backgroundWindowSupported.value === false || pollingSuspended.value) return false
  const mask = PAGE_SAMPLING[view].mask
  if (!mask) return false
  // Page-specific readers share the same lease with the main polling loop.
  // Wait for an existing request before deciding whether another is needed.
  if (pendingWindow) {
    await pendingWindow
    return renewBackgroundWindow(generation, view)
  }
  if (mask === lastWindowMask && performance.now() < nextWindowRenewAt) return false
  const revision = samplingViewRevision
  const request = (async () => {
    try {
      await requestSamplingWindow(mask, WINDOW_DURATION_100MS)
      if (generation !== pollingGeneration || revision !== samplingViewRevision) return false
      backgroundWindowSupported.value = true
      const changed = mask !== lastWindowMask
      lastWindowMask = mask
      nextWindowRenewAt = performance.now() + WINDOW_RENEW_MS
      return changed
    } catch (cause) {
      if (generation !== pollingGeneration || revision !== samplingViewRevision) return false
      if (handleTransportFailure(cause)) return false
      const msg = String(cause)
      if (msg.includes('unavailable') || msg.includes('Unsupported') || msg.includes('rejected (5)')) {
        backgroundWindowSupported.value = false
      } else {
        nextWindowRenewAt = performance.now() + 1000
      }
      return false
    }
  })()
  pendingWindow = request
  try {
    return await request
  } finally {
    if (pendingWindow === request) pendingWindow = undefined
  }
}

async function ensureBackgroundSampling(view: ViewId): Promise<boolean> {
  if (!connected.value || view !== activeView.value) return false
  return renewBackgroundWindow(pollingGeneration, view)
}

async function pollLoop(generation: number) {
  const view = activeView.value
  const revision = samplingViewRevision
  const plan = PAGE_SAMPLING[view]
  const pageCurrent = () => generation === pollingGeneration && revision === samplingViewRevision
  try {
    // Keep control sessions alive and detect disconnects on non-measurement views
    // (e.g. Settings/Updates/Flash). When measurement polling is active, traffic
    // already refreshes the device session timer and surfaces link loss.
    const transport = instrument.value?.transport
    const hasMeasurementPoll = pageCurrent() && !pollingSuspended.value &&
      Boolean(plan.spectrum || plan.metrics?.length)
    if (
      (transport === 'Wi-Fi' || transport === 'USB' || transport === 'BLE') &&
      !pollingSuspended.value &&
      performance.now() >= nextWifiActivity
    ) {
      nextWifiActivity = performance.now() + SESSION_HEARTBEAT_INTERVAL_MS
      if (!hasMeasurementPoll) {
        try {
          await requestManagement({ action: 'capabilities' })
        } catch (cause) {
          if (generation !== pollingGeneration) return
          if (handleTransportFailure(cause)) return
          // Retry on the next interval. Older firmware may reject this query.
        }
        if (generation !== pollingGeneration) return
      }
    }
    if (pageCurrent() && !pollingSuspended.value) {
      await renewBackgroundWindow(generation, view)
      if (pageCurrent() && plan.spectrum) {
        const frame = await readLiveSpectrum()
        if (pageCurrent()) {
          if (frame) {
            if (frame.timestampMs !== spectrum.value?.timestampMs) {
              lastFrameAt = performance.now()
            }
            spectrum.value = frame
          }
          stale.value = performance.now() - lastFrameAt >= 7000
        }
      }
      if (pageCurrent() && plan.metrics?.length) {
        const kind = plan.metrics[metricCursor % plan.metrics.length]
        metricCursor = (metricCursor + 1) % plan.metrics.length
        await pollMetric(generation, kind, revision)
      }
      if (pageCurrent() && view === 'flicker' && performance.now() >= nextWaveformRead) {
        await captureWaveform()
      }
    }
    if (generation !== pollingGeneration) return
    if (performance.now() >= nextPowerRead) await pollPower(generation)
    if (generation === pollingGeneration) await pollRtc()
    if (generation !== pollingGeneration) return
    pollTimer = setTimeout(() => void pollLoop(generation), pageCurrent() ? 240 : 0)
  } catch (cause) {
    if (generation !== pollingGeneration) return
    if (isRemoteRevokedError(cause)) {
      handleConnectionLost('revoked', cause)
      return
    }
    if (!pageCurrent() && !isLinkLostError(cause)) {
      pollTimer = setTimeout(() => void pollLoop(generation), 0)
      return
    }
    handleConnectionLost('lost', cause)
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
  const transport = instrument.value?.transport
  const shouldRelease =
    connected.value &&
    remotePageSupported.value !== false &&
    (transport === 'Wi-Fi' || transport === 'BLE' || transport === 'USB')
  stopPolling()
  connectionError.value = ''
  phase.value = 'disconnecting'
  try {
    if (shouldRelease) {
      await setDevicePage(DEVICE_PAGE_RELEASE).catch(() => {})
    }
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
    standbyRequestedForGeneration = -1
    remotePageSupported.value = true
    if (!silent) {
      toast.success(`${copy.value.connection.pageAccepted} (${copy.value.instrumentPages[pageIndex]})`)
    }
    return true
  } catch (cause) {
    if (isRemoteRevokedError(cause)) {
      handleConnectionLost('revoked', cause)
      return false
    }
    const failure = String(cause)
    if (isLinkLostError(cause)) {
      if (!silent && wirelessSwitch && !failure.startsWith('Runtime query rejected')) {
        stopPolling()
        phase.value = 'lost'
        toast.warning?.(copy.value.connection.pageLinkUncertain)
        void disconnectTinySpec().catch(() => {})
        void scan(true)
      } else {
        handleConnectionLost('lost', cause)
      }
      return false
    }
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
  const target = view === 'ir'
    ? irHighSpeedSupported.value === null ? undefined : irHighSpeedSupported.value ? 12 : 0
    : VIEW_TO_DEVICE_PAGE[view]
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

watch(activeView, (view) => {
  samplingViewRevision += 1
  metricCursor = 0
  lastWindowMask = 0
  nextWindowRenewAt = 0
  nextWaveformRead = 0
  stale.value = false
  if (view === 'spectrum') lastFrameAt = performance.now()
}, { flush: 'sync' })

async function enterDeviceStandby(): Promise<void> {
  if (!connected.value || autoSyncPage.value || remotePageSupported.value === false) return
  const transport = instrument.value?.transport
  if (transport !== 'Wi-Fi' && transport !== 'BLE' && transport !== 'USB') return
  const generation = pollingGeneration
  if (standbyRequestedForGeneration === generation) return
  standbyRequestedForGeneration = generation
  lastSyncedPage.value = null
  try {
    await setDevicePage(DEVICE_PAGE_STANDBY)
  } catch {
    // Older firmware without remote standby (status 4) or transient bus busy: ignore silently.
  }
}

watch(
  [activeView, connected, autoSyncPage, irHighSpeedSupported],
  ([view, isConn, enabled]) => {
    if (!isConn) {
      standbyRequestedForGeneration = -1
      return
    }
    if (enabled && VIEW_TO_DEVICE_PAGE[view] !== undefined) {
      standbyRequestedForGeneration = -1
      void ensureViewDevicePage(view)
    } else if (!enabled) {
      void enterDeviceStandby()
    }
  },
)

async function captureWaveform() {
  if (!connected.value || activeView.value !== 'flicker' || waveformBusy.value || flashSessionActive.value) return
  const generation = pollingGeneration
  const revision = samplingViewRevision
  const { copy } = useI18n()
  waveformBusy.value = true
  try {
    const result = await readFlickerWaveform()
    if (generation !== pollingGeneration || revision !== samplingViewRevision) return
    if (result) {
      waveform.value = result
      waveformError.value = ''
    } else {
      waveform.value = undefined
      waveformError.value = copy.value.flicker.noWaveform
    }
  } catch (cause) {
    if (generation !== pollingGeneration || revision !== samplingViewRevision) return
    if (handleTransportFailure(cause)) return
    waveform.value = undefined
    waveformError.value = String(cause)
  } finally {
    if (generation === pollingGeneration) waveformBusy.value = false
    if (generation === pollingGeneration && revision === samplingViewRevision) {
      nextWaveformRead = performance.now() + WAVEFORM_REFRESH_MS
    }
  }
}

function startLifecycle() {
  if (lifecycleStarted) return
  lifecycleStarted = true
  if (typeof onInstrumentConnectionLost === 'function') {
    void onInstrumentConnectionLost((event) => {
      handleConnectionLost(event.reason, event.message)
    }).then((unlisten) => {
      if (lifecycleStarted) {
        unlistenConnectionLost = unlisten
      } else {
        unlisten()
      }
    })
  }
  void scan(false)
  scanTimer = setInterval(() => {
    if ((phase.value === 'idle' || phase.value === 'lost') && !scanning.value) {
      void scan(true)
    }
  }, 15_000)
}

function stopLifecycle() {
  if (unlistenConnectionLost) {
    unlistenConnectionLost()
    unlistenConnectionLost = undefined
  }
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
    rtc,
    rtcEnabled,
    rtcTimezone,
    rtcBusy,
    rtcError,
    syncRtc,
    configureRtc,
    setRtcEnabled,
    setRtcTimezone,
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
    flashSessionActive,
    recorderDownloadActive,
    scan,
    connect,
    disconnect,
    toggleHold,
    switchInstrumentPage,
    ensureViewDevicePage,
    irHighSpeedSupported,
    ensureBackgroundSampling,
    captureWaveform,
    startLifecycle,
    stopLifecycle,
  }
}
