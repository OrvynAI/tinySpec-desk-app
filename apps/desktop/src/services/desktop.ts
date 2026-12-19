import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'

export interface DeviceCandidate {
  id: string
  name: string
  transport: 'BLE' | 'Wi-Fi' | 'USB'
  serial: string | null
}

export interface ConnectedDevice {
  model: string
  serialNumber: string | null
  firmwareVersion: string | null
  protocolVersion: number
  transport: DeviceCandidate['transport']
}

export interface DevicePower {
  mv: number | null
  percent: number | null
  usb: boolean
  charging: boolean
}

export type ManagementAction =
  | { action: 'capabilities' | 'settings' | 'resetSettings' | 'recorderStatus' | 'power' | 'start' | 'wifiProfiles' | 'wifiStatus' | 'forgetWifi' | 'connectSavedWifi' }
  | { action: 'rtcStatus'; deviceId: string }
  | { action: 'rtcSync'; deviceId: string; serial: string; automatic: boolean }
  | { action: 'rtcConfigure'; deviceId: string; serial: string; sources: number; interval: number }
  | { action: 'rtcTimezone'; deviceId: string; serial?: string; offsetMinutes?: number }
  | { action: 'saveWifiProfile'; ssid: string; password: string }
  | { action: 'removeWifiProfile'; ssid: number[] }
  | { action: 'flashControl'; op: number; config?: number[] }
  | { action: 'wifiScan'; index?: number }
  | { action: 'flashPagePreference'; value?: boolean }
  | { action: 'displayPreference'; kind: number; value?: number }
  | { action: 'setField'; field: number; value: number }
  | { action: 'setPageOrder'; order: number[] }
  | { action: 'pageOrder'; order?: number[] }
  | { action: 'configure'; interval: number; flush: number }
  | { action: 'readPage'; batch: number; row: number; secondHalf: boolean }
  | { action: 'plantReadPage'; deviceId: string; serial: string; batch: number; row: number }
  | { action: 'startPlantRecording'; deviceId: string; serial: string }

export interface LiveSpectrum {
  timestampMs: number
  integrationUs: number
  gainMilli: number
  flags: number
  wavelengthNm: number[]
  counts: number[]
  relativeSpectrum?: { algorithm: string; modelId?: number | null; calibrationId?: number | null; points: [number, number][] } | null
}

export type MetricKind = 'color' | 'illuminance' | 'ultraviolet' | 'flicker' | 'ambientLight'

export type ColorMetricData = {
  kind: 'color'
  cctK: number | null
  xy: [number, number] | null
  ra: number | null
  raDirect: boolean
  raDiagnostic: boolean
  calibrationId: number | null
  tcsLux: number | null
  selectedCounts?: number | null
  planckDistanceMicro?: number | null
  referenceDistanceMicro?: number | null
  referenceK?: number | null
  diagnosticStatus?: number | null
}

export type IlluminanceMetricData = {
  kind: 'illuminance'
  lux: number | null
}

export type AmbientLightMetricData = {
  kind: 'ambientLight'
  counts: number
  integrationUs: number
  gainMilli: number
}

export type UltravioletMetricData = {
  kind: 'ultraviolet'
  counts: number
  integrationUs: number
  gainMilli: number
  equivalentCounts?: number | null
  daylightUvi?: number | null
}

export type FlickerMetricData = {
  kind: 'flicker'
  frequencyHz: number | null
  modulationPercent: number | null
  status: number | null
  legacyStatus: number | null
  sampleRateHz?: number | null
  sampleCount?: number | null
  windowUs?: number | null
  peakEnergyPercent?: number | null
}

export type MetricData =
  | ColorMetricData
  | IlluminanceMetricData
  | AmbientLightMetricData
  | UltravioletMetricData
  | FlickerMetricData

export type LiveMetric =
  | { state: 'sample'; timestampMs: number; flags: number; data: MetricData }
  | { state: 'sensorError'; code: number }
  | { state: 'unsupported' }

export interface LiveWaveform {
  timestampMs: number
  counts: number[]
}

export type RuntimeQueryKind =
  | 'spectrum'
  | 'quality'
  | 'plant'
  | 'samplingStatus'
  | 'runtime'
  | 'app'
  | 'identity'
  | 'description'
  | 'boot'
  | 'board'
  | 'metrics'
  | 'backlight'
  | 'model'
  | 'settings'
  | 'raw'
  | 'uv'
  | 'ambient'
  | 'calibration'
  | 'usb'
  | 'key'

export interface SdkRelease {
  tag: string
  name: string | null
  publishedAt: string | null
  releaseUrl: string
  runtimeVersion: string
  runtimeSha256: string
  appVersion: number
  minRuntimeApi: string
  apiVersion: number
  bootProfileId: number
  profile: number
  packageBytes: number
  packageSha256: string
}

export interface UsbUpdateTarget {
  path: string
  usbSerial: string | null
  deviceSerial: string | null
  mode: 'runtime' | 'iap' | 'unknown'
  version: string | null
  bootProfileId: number | null
  apiVersion: number | null
  ramBase: number | null
  appValid: boolean | null
  appRunning: boolean | null
  appVersion: number | null
  iapProtectionReady: boolean | null
  iapProtectionPending: boolean | null
  iapProtectionError: number | null
  iapProtectionStatus: number | null
  inUseBySession: boolean
}

export interface RuntimeInstallResult {
  runtimeVersion: string
  apiVersion: number
  ramBase: number
  usbPath: string
  appPreserved: boolean
}

export interface FirmwareUpdateProgress {
  transport: 'USB' | 'Wi-Fi' | 'BLE'
  target: 'runtime' | 'app'
  stage: 'verifying' | 'downloading' | 'enteringIap' | 'erasing' | 'writing' | 'committing' | 'restarting'
  sentBytes: number
  totalBytes: number
}

export interface RepositoryStatus {
  name: string
  release: SdkRelease | null
  error: string | null
}

export interface QualityCacheData {
  timestampMs: number
  calibrationId: number
  ra: number | null
  ri: (number | null)[]
  meanRi: number | null
  duv: number | null
  eml: number | null
  cs: number | null
  ppfd: number | null
}

export interface PlantCacheData {
  timestampMs: number
  modelId: number | null
  calibrationId: number | null
  points: [number, number][]
  ppfd: number | null
  eppfd: number | null
  fr: number | null
  bluePct: number | null
  greenPct: number | null
  redPct: number | null
  rbRatio: number | null
  dli: number | null
}

export interface InstrumentSpectrumData {
  timestampMs: number
  modelId: number | null
  calibrationId: number | null
  points: [number, number][]
}

export interface SamplingStatusData {
  timestampMs: number
  appMask: number
  externalMask: number
  flashFlags: number
  cacheTimesMs: {
    flash: number | null
    spectrum: number | null
    uv: number | null
    als: number | null
    flicker: number | null
  }
}

export interface WifiProfile {
  name: string
  bytes: number[]
}

export type WifiProfilesResult =
  | { mode: 'multi'; profiles: WifiProfile[] }
  | { mode: 'single'; saved: boolean }

export interface WifiStationStatus {
  mode: number
  connected: boolean
  hasIp: boolean
  scanning: boolean
  channel: number
  auth: number
  clients: number
  rssiDbm: number
  reason: number
  ssid: string
  ip: string
  netmask: string
  gateway: string
}

export interface BlueLightReading {
  state: 'ok' | 'low' | 'saturated' | 'coverage' | 'invalid' | 'range'
  band: number | null
  sliderPosition: number | null
  hPercent: number | null
  lux: number | null
  eThrLux: number | null
  kBvWPerLm: number | null
  eBWPerM2: number | null
  blueSharePercent: number | null
  timestampMs: number
  sameFrame: boolean
  frameDeltaMs: number
  calibrationId: number
  modelId: number
  points: [number, number][]
}

export interface IrDetectionSnapshot {
  highSpeed: boolean
  timestampMs: number
  integrationUs: number
  gainMilli: number
  flags: number
  nirCounts: number
  visCounts: number
  ready: boolean
  detected: boolean
  clipped: boolean
  deviceIrExclusive: boolean
  stale: boolean
  strength: number
  background: number
  peak: number
  history: number[]
}

export interface GlassSampleMeta {
  lux: number
  timestampMs: number
  modelId: number
  calibrationId: number
  nirCounts: number
  uvCounts: number | null
  uvValid: boolean
}

export interface GlassMetrics {
  vltPercent: number
  irr855Percent: number | null
  uvrPercent: number | null
  blrPercent: number | null
  deltaUv: number
  scaleRatio: number
}

export interface GlassMeasurementSnapshot {
  stage: 'reference' | 'live'
  sampleState: 'ok' | 'waiting' | 'saturated' | 'mismatch' | 'invalid' | 'modelChanged'
  uvAvailable: boolean
  reference: GlassSampleMeta | null
  live: GlassSampleMeta | null
  metrics: GlassMetrics | null
  referencePoints: [number, number][]
  livePoints: [number, number][]
}

export const FLASH_OP = {
  READ: 0,
  START: 1,
  STOP: 2,
  RESET: 3,
  CONFIGURE: 4,
} as const

export const FLASH_FLAG = {
  RUNNING: 1,
  BASELINE_READY: 2,
  CONVERGED: 4,
  RESULT_VALID: 8,
  ESTIMATED: 16,
  FAULT: 32,
  OUTCOME_MASK: 15 << 6,
  OUTCOME_ACCEPTED: 1 << 6,
  OUTCOME_SATURATED: 2 << 6,
  OUTCOME_WEAK: 3 << 6,
  OUTCOME_LONG: 4 << 6,
  OUTCOME_GAP: 5 << 6,
  OUTCOME_ENERGY: 6 << 6,
  OUTCOME_COLOR: 7 << 6,
  OUTCOME_STOPPED: 8 << 6,
  SAT_CHIP: 1 << 10,
  SAT_THRESHOLD: 1 << 11,
  SAT_ANALOG: 1 << 12,
  SAT_DIGITAL: 1 << 13,
  SHORT_STEP: 1 << 14,
  RECOVERING: 1 << 15,
} as const

export interface FlashReading {
  flags: number
  detected: number
  valid: number
  invalid: number
  selected: number
  gainMilli: number
  deviationPpm: number | null
  timestampMs: number
  cctK: number | null
  x: number | null
  y: number | null
  duv: number | null
  error: number
  exposureLuxSec: number | null
  milliluxSeconds: number
  revision: number
}

export interface FlashConfig {
  baselineFrames: number
  settleFrames: number
  baselineAlphaPpm: number
  triggerCounts: number
  triggerRelativePpm: number
  noiseMultiplier: number
  releaseRatioPpm: number
  quietFrames: number
  maxEventFrames: number
  minEnergyCounts: number
  clusterPpm: number
  convergencePpm: number
  minSamples: number
  saturationCounts: number
  gainLowCounts: number
  gainHighCounts: number
  initialGain: number
  minGain: number
  maxGain: number
  maxGapMs: number
  shapeTolerancePpm: number
  clusterSupport: number
  windowSamples: number
}

export const DEFAULT_FLASH_CONFIG: FlashConfig = {
  baselineFrames: 16,
  settleFrames: 3,
  baselineAlphaPpm: 31250,
  triggerCounts: 24,
  triggerRelativePpm: 150000,
  noiseMultiplier: 6,
  releaseRatioPpm: 200000,
  quietFrames: 2,
  maxEventFrames: 32,
  minEnergyCounts: 40,
  clusterPpm: 80000,
  convergencePpm: 20000,
  minSamples: 3,
  saturationCounts: 3500,
  gainLowCounts: 300,
  gainHighCounts: 2800,
  initialGain: 1,
  minGain: 0,
  maxGain: 12,
  maxGapMs: 40,
  shapeTolerancePpm: 100000,
  clusterSupport: 2,
  windowSamples: 16,
}

export const isDesktopRuntime = () => isTauri()

export async function scanTinySpec(): Promise<{ devices: DeviceCandidate[]; errors: string[] }> {
  if (!isTauri()) return { devices: [], errors: [] }
  return invoke<{ devices: DeviceCandidate[]; errors: string[] }>('scan_tinyspec')
}

export const SAMPLING_MASK = {
  SPECTRUM: 1,
  UV: 2,
  ALS: 4,
  FLICKER: 8,
  PLANT: 16,
} as const

export const connectTinySpec = (id: string) => invoke<ConnectedDevice>('connect_tinyspec', { id })
export const disconnectTinySpec = () => invoke<void>('disconnect_tinyspec')
export const setDevicePage = (page: number) => invoke<number[]>('set_device_page', { page })
export const requestSamplingWindow = (mask: number, duration100ms: number) =>
  invoke<void>('request_sampling_window', { mask, duration100ms })
export const readLiveSpectrum = () => invoke<LiveSpectrum | null>('read_live_spectrum')
export const readLiveMetric = (kind: MetricKind) => invoke<LiveMetric>('read_live_metric', { kind })
export const readFlickerWaveform = () => invoke<LiveWaveform | null>('read_flicker_waveform')
export const readBlueLightScreening = () => invoke<BlueLightReading>('read_blue_light_screening')
export const readGlassMeasurement = (action?: 'capture' | 'reset') =>
  invoke<GlassMeasurementSnapshot>('read_glass_measurement', { action: action ?? null })
export const readIrDetection = (resetMode?: 'all' | 'peak') =>
  invoke<IrDetectionSnapshot>('read_ir_detection', { resetMode: resetMode ?? null })
export const checkSdkReleases = () => invoke<RepositoryStatus[]>('check_sdk_releases')

export const openSdkReleases = (source: string) => invoke<void>('open_sdk_releases', { source })
export const listUsbUpdateTargets = () => invoke<UsbUpdateTarget[]>('list_usb_update_targets')
export const installSdkRuntimeUsb = (payload: {
  source: string
  sdkTag: string
  runtimeSha256: string
  usbPath: string
}) => invoke<RuntimeInstallResult>('install_sdk_runtime_usb', payload)
export const installSdkAppUsb = (payload: {
  source: string
  sdkTag: string
  packageSha256: string
  usbPath: string
}) => invoke<number>('install_sdk_app_usb', payload)
export const installSdkAppWifi = (payload: {
  source: string
  sdkTag: string
  packageSha256: string
  wifiIp: string
}) => invoke<number>('install_sdk_app_wifi', payload)
export const installSdkAppBle = (payload: {
  source: string
  sdkTag: string
  packageSha256: string
  bleId: string
}) => invoke<number>('install_sdk_app_ble', payload)

export async function onFirmwareUpdateProgress(
  handler: (progress: FirmwareUpdateProgress) => void,
): Promise<UnlistenFn> {
  if (!isTauri()) return () => {}
  return listen<FirmwareUpdateProgress>('firmware-update-progress', event => handler(event.payload))
}

export async function requestManagement(action: ManagementAction): Promise<DataView> {
  const bytes = await invoke<number[]>('manage_tinyspec', { action })
  return new DataView(Uint8Array.from(bytes).buffer)
}

export const RTC_SOURCE = {
  USB: 1,
  BLE: 2,
  WIFI: 4,
  NTP: 8,
  BOOT_NTP: 16,
  APP_BOOT_SCREEN: 32,
} as const

export interface RtcStatus {
  valid: boolean
  sources: number
  interval: number
  utcMs: number
  lastSyncMs: number
  offsetMs: number | null
  driftPpm: number
  estimatedErrorMs: number | null
  samples: number
  source: number
}

export function decodeRtcStatus(data: DataView): RtcStatus | null {
  if (data.byteLength === 0) return null
  if (data.byteLength !== 56 || data.getUint32(0, true) !== 1) throw new Error('Invalid RTC status')
  const word = (offset: number) => data.getUint32(offset, true)
  const time = (offset: number) => Number(data.getBigInt64(offset, true))
  return {
    valid: word(4) === 1, sources: word(8), interval: word(12),
    utcMs: time(16), lastSyncMs: time(24),
    offsetMs: data.getBigInt64(32, true) === -(1n << 63n) ? null : time(32),
    driftPpm: data.getInt32(40, true), estimatedErrorMs: word(44) === 0xffffffff ? null : word(44),
    samples: word(48), source: word(52),
  }
}

export function decodeRtcTimezone(data: DataView): number | null {
  if (data.byteLength === 0) return null
  if (data.byteLength !== 4) throw new Error('Invalid RTC timezone length')
  const offset = data.getInt32(0, true)
  if (offset < -720 || offset > 840) throw new Error('Invalid RTC timezone offset')
  return offset
}

export async function readDevicePower(): Promise<DevicePower> {
  const data = await requestManagement({ action: 'power' })
  const mv = data.getUint32(4, true)
  const percent = data.getUint32(8, true)
  const flags = data.getUint32(12, true)
  return {
    mv: (flags & 8) && mv !== 0xffffffff ? mv : null,
    percent: (flags & 8) && percent <= 100 ? percent : null,
    usb: Boolean(flags & 1),
    charging: Boolean(flags & 2),
  }
}

const SAMPLING_QUERIES = new Set<RuntimeQueryKind>([
  'spectrum', 'quality', 'model', 'plant', 'raw', 'uv', 'ambient',
])

const EXPECTED_QUERY_LENGTHS: Partial<Record<RuntimeQueryKind, number>> = {
  spectrum: 964,
  quality: 96,
  plant: 904,
  samplingStatus: 36,
}

export async function queryDeviceRaw(
  query: RuntimeQueryKind,
  wifiIp: string | null = null,
  signal?: AbortSignal,
): Promise<DataView> {
  const isSampling = SAMPLING_QUERIES.has(query)
  for (let attempt = 0; ; attempt++) {
    if (signal?.aborted) throw new Error('Aborted')
    try {
      const bytes = await invoke<number[]>('query_device', { query, wifiIp })
      if (signal?.aborted) throw new Error('Aborted')
      const expected = EXPECTED_QUERY_LENGTHS[query]
      if (expected && bytes.length !== expected) {
        throw new Error(`Unexpected firmware response length (${bytes.length} != ${expected})`)
      }
      return new DataView(Uint8Array.from(bytes).buffer)
    } catch (cause) {
      if (!isSampling || String(cause) !== 'Runtime query rejected (7)') throw cause
      if (attempt >= 3) throw new Error('Sampling temporarily unavailable (status 7)')
      await new Promise(resolve => setTimeout(resolve, 200 * (attempt + 1)))
    }
  }
}

export function decodeWords(data: DataView, count: number): number[] {
  if (data.byteLength < count * 4) throw new Error('Invalid response length')
  return Array.from({ length: count }, (_, index) => data.getUint32(index * 4, true))
}

export function decodeQualityCache(data: DataView): QualityCacheData {
  if (data.byteLength !== 96) throw new Error('Invalid light quality cache length')
  const word = (i: number) => data.getUint32(i * 4, true)
  const signed = (i: number, bit: number, scale: number) =>
    (mask & bit) ? data.getInt32(i * 4, true) / scale : null
  const mask = word(2)
  return {
    timestampMs: word(0),
    calibrationId: word(3),
    ra: signed(18, 1, 1000),
    ri: Array.from({ length: 14 }, (_, idx) => signed(4 + idx, 1, 1000)),
    meanRi: signed(19, 1, 1000),
    duv: signed(20, 2, 1e6),
    eml: (mask & 4) ? word(21) / 1000 : null,
    cs: (mask & 8) ? word(22) / 1e6 : null,
    ppfd: (mask & 16) ? word(23) / 1000 : null,
  }
}

export function decodePlantCache(data: DataView): PlantCacheData {
  if (data.byteLength !== 904) throw new Error('Invalid plant light cache length')
  const word = (i: number) => data.getUint32(i * 4, true)
  const hasSpectrum = Boolean(word(2))
  const mask = word(217)
  const points: [number, number][] = hasSpectrum
    ? Array.from({ length: 401 }, (_, idx) => [380 + idx, data.getUint16(64 + idx * 2, true) / 65535])
    : []
  return {
    timestampMs: word(0),
    modelId: hasSpectrum ? word(4) : null,
    calibrationId: hasSpectrum ? word(3) : null,
    points,
    ppfd: (mask & 2) ? word(218) / 1000 : null,
    eppfd: (mask & 2) ? word(219) / 1000 : null,
    fr: (mask & 2) ? word(220) / 1000 : null,
    bluePct: (mask & 1) ? word(221) / 10 : null,
    greenPct: (mask & 1) ? word(222) / 10 : null,
    redPct: (mask & 1) ? word(223) / 10 : null,
    rbRatio: (mask & 1) ? word(224) / 1000 : null,
    dli: (mask & 2) ? word(225) / 1000 : null,
  }
}

export function decodeInstrumentSpectrum(data: DataView): InstrumentSpectrumData {
  if (data.byteLength !== 964) throw new Error('Invalid instrument spectrum cache length')
  const word = (i: number) => data.getUint32(i * 4, true)
  const valid = Boolean(word(26))
    && word(0) === 1 && word(5) === 18
    && word(1) === word(24) && word(2) === word(29) && word(3) === word(30)
    && ((word(4) | word(25)) & 1) === 0
  const points: [number, number][] = valid
    ? Array.from({ length: 401 }, (_, idx) => [380 + idx, data.getUint16(96 + 64 + idx * 2, true) / 65535])
    : []
  return {
    timestampMs: word(24),
    modelId: valid ? word(28) : null,
    calibrationId: valid ? word(27) : null,
    points,
  }
}

export function decodeSamplingStatus(data: DataView): SamplingStatusData {
  if (data.byteLength !== 36) throw new Error('Invalid sampling status length')
  const word = (i: number) => data.getUint32(i * 4, true)
  const ts = (i: number) => {
    const val = word(i)
    return val === 0 ? null : val
  }
  return {
    timestampMs: word(0),
    appMask: word(1),
    externalMask: word(2),
    flashFlags: word(3),
    cacheTimesMs: {
      flash: ts(4),
      spectrum: ts(5),
      uv: ts(6),
      als: ts(7),
      flicker: ts(8),
    },
  }
}

export function decodeWifiProfiles(data: DataView): WifiProfilesResult {
  const bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
  if (bytes.length === 2 && bytes[0] === 0xfe) {
    return { mode: 'single', saved: Boolean(bytes[1]) }
  }
  if (!bytes.length || bytes[0] > 3) throw new Error('Invalid Wi-Fi profile response')
  const profiles: WifiProfile[] = []
  let offset = 1
  for (let i = 0; i < bytes[0]; i++) {
    const length = bytes[offset++]
    if (!length || length > 32 || offset + length > bytes.length) {
      throw new Error('Invalid Wi-Fi profile response')
    }
    const ssid = bytes.subarray(offset, offset + length)
    profiles.push({
      name: new TextDecoder().decode(ssid),
      bytes: Array.from(ssid),
    })
    offset += length
  }
  if (offset !== bytes.length) throw new Error('Invalid Wi-Fi profile response')
  return { mode: 'multi', profiles }
}

export interface WifiScanNetwork {
  ssid: string
  rssiDbm: number
  channel: number
  auth: number
}

export function decodeWifiScanResult(data: DataView) {
  const status = decodeWifiStatus(data)
  const total = data.getUint32(16, true)
  const stored = data.getUint32(20, true)
  if (stored > 16 || stored > total) throw new Error('Invalid Wi-Fi scan result count')
  const length = data.getUint32(32, true)
  const bytes = new Uint8Array(data.buffer, data.byteOffset + 56, length)
  let ssid = ''
  try {
    ssid = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
  } catch {
    // Cannot safely prefill non-UTF-8 SSIDs into the text provisioning form.
  }
  return { total, stored, network: { ssid, rssiDbm: status.rssiDbm, channel: status.channel, auth: status.auth } }
}

export function decodeWifiStatus(data: DataView): WifiStationStatus {
  if (data.byteLength !== 112) throw new Error('Invalid Wi-Fi status length')
  const u32 = (i: number) => data.getUint32(i * 4, true)
  const i32 = (i: number) => data.getInt32(i * 4, true)
  const ssidLen = u32(8)
  if (ssidLen > 32) throw new Error('Invalid Wi-Fi SSID length')
  const bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
  const ssid = new TextDecoder().decode(bytes.subarray(56, 56 + ssidLen))
  const ipv4 = (offset: number) =>
    `${bytes[offset]}.${bytes[offset + 1]}.${bytes[offset + 2]}.${bytes[offset + 3]}`
  return {
    mode: u32(0),
    connected: Boolean(u32(1)),
    hasIp: Boolean(u32(2)),
    scanning: Boolean(u32(3)),
    channel: u32(6),
    auth: u32(7),
    clients: u32(9),
    rssiDbm: i32(10),
    reason: i32(13),
    ssid,
    ip: ipv4(100),
    netmask: ipv4(104),
    gateway: ipv4(108),
  }
}

export function encodeFlashConfig(cfg: FlashConfig): number[] {
  const words = [
    cfg.baselineFrames,
    cfg.settleFrames,
    cfg.baselineAlphaPpm,
    cfg.triggerCounts,
    cfg.triggerRelativePpm,
    cfg.noiseMultiplier,
    cfg.releaseRatioPpm,
    cfg.quietFrames,
    cfg.maxEventFrames,
    cfg.minEnergyCounts,
    cfg.clusterPpm,
    cfg.convergencePpm,
    cfg.minSamples,
    cfg.saturationCounts,
    cfg.gainLowCounts,
    cfg.gainHighCounts,
    cfg.initialGain,
    cfg.minGain,
    cfg.maxGain,
    cfg.maxGapMs,
    cfg.shapeTolerancePpm,
    cfg.clusterSupport,
    cfg.windowSamples,
  ]
  const buf = new ArrayBuffer(words.length * 4)
  const view = new DataView(buf)
  words.forEach((value, idx) => view.setUint32(idx * 4, Math.max(0, Math.round(value)) >>> 0, true))
  return Array.from(new Uint8Array(buf))
}

export function decodeFlashReading(data: DataView): FlashReading {
  if (data.byteLength !== 60) throw new Error('Invalid flash reading length')
  const u32 = (i: number) => data.getUint32(i * 4, true)
  const i32 = (i: number) => data.getInt32(i * 4, true)
  const flags = u32(0)
  const validResult = Boolean(flags & FLASH_FLAG.RESULT_VALID)
  const devRaw = u32(6)
  const milliluxSeconds = u32(13)
  return {
    flags,
    detected: u32(1),
    valid: u32(2),
    invalid: u32(3),
    selected: u32(4),
    gainMilli: u32(5),
    deviationPpm: devRaw === 0xffffffff ? null : devRaw,
    timestampMs: u32(7),
    cctK: validResult && u32(8) > 0 && u32(8) !== 0xffffffff ? u32(8) : null,
    x: validResult ? u32(9) / 1e6 : null,
    y: validResult ? u32(10) / 1e6 : null,
    duv: validResult ? i32(11) / 1e6 : null,
    error: i32(12),
    exposureLuxSec: validResult ? milliluxSeconds / 1000 : null,
    milliluxSeconds,
    revision: u32(14),
  }
}

export async function flashControl(op: number, config?: FlashConfig): Promise<FlashReading> {
  const view = await requestManagement({
    action: 'flashControl',
    op,
    config: config ? encodeFlashConfig(config) : undefined,
  })
  return decodeFlashReading(view)
}

export async function readDisplayPreference(kind: 0 | 1 | 2): Promise<number> {
  const view = await requestManagement({ action: 'displayPreference', kind })
  return view.getUint8(0)
}

export async function writeDisplayPreference(kind: 0 | 1 | 2, value: number): Promise<number> {
  const view = await requestManagement({ action: 'displayPreference', kind, value })
  return view.getUint8(0)
}

export function downloadTextFile(filename: string, content: string, mimeType: string) {
  const blob = new Blob([content], { type: mimeType })
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a')
  link.href = url
  link.download = filename
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}
