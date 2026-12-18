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
  | { action: 'capabilities' | 'settings' | 'resetSettings' | 'recorderStatus' | 'power' | 'start' | 'wifiProfiles' | 'connectSavedWifi' }
  | { action: 'saveWifiProfile'; ssid: string; password: string }
  | { action: 'removeWifiProfile'; ssid: number[] }
  | { action: 'setField'; field: number; value: number }
  | { action: 'setPageOrder'; order: number[] }
  | { action: 'configure'; interval: number; flush: number }
  | { action: 'readPage'; batch: number; row: number; secondHalf: boolean }

export interface LiveSpectrum {
  timestampMs: number
  integrationUs: number
  gainMilli: number
  flags: number
  wavelengthNm: number[]
  counts: number[]
  relativeSpectrum?: { algorithm: string; points: [number, number][] } | null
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
export const checkSdkReleases = () => invoke<RepositoryStatus[]>('check_sdk_releases')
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

export function decodeWifiProfiles(data: DataView): WifiProfile[] {
  const bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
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
  return profiles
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
