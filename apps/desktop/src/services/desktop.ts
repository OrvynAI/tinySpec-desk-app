import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWebview, type DragDropEvent } from '@tauri-apps/api/webview'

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
  | { action: 'rtcEnabled'; deviceId: string; serial?: string; enabled?: boolean }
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
  | { action: 'haMonitorStatus' | 'haLiveStatus' | 'mqttStatus' | 'mqttReset' | 'mqttDiagnostics' | 'connectionStatus' }
  | { action: 'haMonitorConfigure'; intervalS: number }
  | { action: 'haMonitorSetArmed'; armed: boolean }
  | { action: 'haLiveSet'; enabled: boolean }
  | {
      action: 'mqttConfigure'
      broker: string
      port: number
      intervalS: number
      username: string
      password: string
      caPem?: string
      compact: boolean
      tls?: boolean
    }
  | { action: 'mqttSetEnabled'; enabled: boolean }
  | { action: 'mqttSetMode'; compact: boolean }
  | { action: 'mqttSleepStatus' }
  | { action: 'mqttSleepConfigure'; enabled: boolean; intervalS: number }
  | { action: 'connectionSet'; link: number; compact: boolean }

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

export interface ReleaseLayoutSummary {
  layout: string
  bootProfileId: number
  packageBytes: number
}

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
  layouts?: ReleaseLayoutSummary[]
}

export type FlashLayout = 'legacy' | 'ble-v2' | 'unknown'

export interface UsbUpdateTarget {
  path: string
  usbSerial: string | null
  deviceSerial: string | null
  mode: 'runtime' | 'iap' | 'unknown'
  layout: FlashLayout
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

export interface BleIapTarget {
  id: string
  name: string
  mode: 'runtime' | 'iap'
}

export interface ConnectedFirmwareInfo {
  mode: 'runtime' | 'iap' | 'unknown'
  layout: 'legacy' | 'ble-v2' | 'unknown'
  runtimeVersion: string | null
  bootProfileId: number | null
  apiVersion: number | null
  ramBase: number | null
  appValid: boolean | null
  appRunning: boolean | null
  appVersion: number | null
}

export interface RuntimeInstallResult {
  layout: string
  runtimeVersion: string
  apiVersion: number
  ramBase: number
  usbPath: string
  appPreserved: boolean
}

export interface BleRuntimeInstallResult {
  layout: string
  runtimeVersion: string
  bytes: number
  bootIndicationReceived: boolean
  runtimeStarted: boolean
  appValid: boolean
  appRunning: boolean
}

export interface FirmwareUpdateProgress {
  transport: 'USB' | 'Wi-Fi' | 'BLE' | 'BLE-IAP'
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

export type LocalizedText =
  | string
  | {
      'zh-CN'?: string
      zh?: string
      en?: string
      [locale: string]: string | undefined
    }

export interface AppChangelogEntry {
  category: string
  title: LocalizedText
  details: LocalizedText
  scope: LocalizedText
  validation: LocalizedText
}

export interface AppChangelog {
  summary: LocalizedText
  changes: AppChangelogEntry[]
  knownIssues: LocalizedText[]
  upgradeNotes: LocalizedText[]
}

export interface AppUpdateRelease {
  version: string
  publishedAt: string | null
  notes: LocalizedText | null
  changelog: AppChangelog | null
  filename: string
  url: string
  size: number | null
  sha256: string
}

export interface AppUpdateSourceStatus {
  name: string
  status: string
}

export interface AppUpdateCheckResult {
  currentVersion: string
  target: string
  updateAvailable: boolean
  source: string | null
  release: AppUpdateRelease | null
  checkedSources: AppUpdateSourceStatus[]
}

export interface AppUpdateProgress {
  stage: 'downloading' | 'verifying' | 'installing'
  downloadedBytes: number
  totalBytes: number
}

export interface AppUpdateInstallResult {
  mode: 'autoRestarting' | 'openedInstaller'
  version: string
  installerPath: string
}

export interface LocalPackageVariantInfo {
  layout: string
  release: SdkRelease
  runtimeBytes: number | null
  hasRuntimeBinary: boolean
  hasAppBinary: boolean
  compatibleBootProfiles: number[]
  legacyIdentityProfiles: Record<string, number>
  ramBase: number
}

export interface LocalSdkPackageInfo {
  fileName: string
  archiveFormat: 'zip' | 'tar.gz' | 'tar' | 'folder'
  packageKind: 'sdk' | 'bundle'
  detectedRoot: string
  release: SdkRelease
  runtimeBytes: number | null
  hasRuntimeBinary: boolean
  hasAppBinary: boolean
  checksumsVerified: boolean
  compatibleBootProfiles: number[]
  legacyIdentityProfiles: Record<string, number>
  ramBase: number
  variants: LocalPackageVariantInfo[]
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
export const DEVICE_PAGE_RELEASE = 0xfd
export const DEVICE_PAGE_STANDBY = 0xfe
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
export const checkAppUpdate = () => invoke<AppUpdateCheckResult>('check_app_update')
export const downloadAndInstallAppUpdate = (params: {
  version: string
  url: string
  sha256: string
  size: number | null
  filename: string
}) => invoke<AppUpdateInstallResult>('download_and_install_app_update', params)
export const checkCosRelease = () => invoke<RepositoryStatus>('check_cos_release')
export const checkSdkReleases = () => invoke<RepositoryStatus[]>('check_sdk_releases')

export const openSdkReleases = (source: string) => invoke<void>('open_sdk_releases', { source })
export const openSdkArchiveDownload = (source: string, tag?: string | null) =>
  invoke<void>('open_sdk_archive_download', { source, tag: tag ?? null })
export const importLocalSdkPackage = (fileName: string, bytes: Uint8Array) =>
  invoke<LocalSdkPackageInfo>('import_local_sdk_package', bytes, {
    headers: { 'x-file-name': encodeURIComponent(fileName) },
  })
export const importLocalSdkPaths = (paths: string[]) =>
  invoke<LocalSdkPackageInfo>('import_local_sdk_paths', { paths })
export const getLocalSdkPackage = () =>
  isTauri() ? invoke<LocalSdkPackageInfo | null>('get_local_sdk_package') : Promise.resolve(null)
export const clearLocalSdkPackage = () => invoke<void>('clear_local_sdk_package')

export async function onNativeFileDrop(
  handler: (event: DragDropEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauri()) return () => {}
  return getCurrentWebview().onDragDropEvent(event => handler(event.payload))
}

const LOCAL_SDK_FOLDER_TARGETS = [
  'sdk.json',
  'SHA256SUMS.json',
  'firmware/runtime-build.json',
  'firmware/app-package.json',
  'firmware/tinyspec_runtime.bin',
  'firmware/hello.xapp',
  'firmware/legacy/runtime-build.json',
  'firmware/legacy/app-package.json',
  'firmware/legacy/tinyspec_runtime.bin',
  'firmware/legacy/hello.xapp',
  'firmware/ble-v2/runtime-build.json',
  'firmware/ble-v2/app-package.json',
  'firmware/ble-v2/tinyspec_runtime.bin',
  'firmware/ble-v2/hello.xapp',
]

export function isLocalSdkTargetPath(relativePath: string): boolean {
  const normalized = relativePath.replace(/\\/g, '/').replace(/^\/+/, '')
  if (!normalized || normalized.startsWith('__MACOSX/')) return false
  const base = normalized.split('/').pop() ?? ''
  if (base.startsWith('._')) return false
  return LOCAL_SDK_FOLDER_TARGETS.some(
    suffix => normalized === suffix || normalized.endsWith(`/${suffix}`),
  )
}

export function packLocalSdkFolderBundle(entries: { path: string; bytes: Uint8Array }[]): Uint8Array {
  const encoder = new TextEncoder()
  const encoded = entries.map(entry => ({
    pathBytes: encoder.encode(entry.path),
    dataBytes: entry.bytes,
  }))
  let total = 8 + 4
  for (const item of encoded) {
    total += 4 + item.pathBytes.byteLength + 4 + item.dataBytes.byteLength
  }
  const out = new Uint8Array(total)
  const view = new DataView(out.buffer)
  out.set(encoder.encode('XSDKBUN1'), 0)
  view.setUint32(8, encoded.length, true)
  let offset = 12
  for (const item of encoded) {
    view.setUint32(offset, item.pathBytes.byteLength, true)
    offset += 4
    out.set(item.pathBytes, offset)
    offset += item.pathBytes.byteLength
    view.setUint32(offset, item.dataBytes.byteLength, true)
    offset += 4
    out.set(item.dataBytes, offset)
    offset += item.dataBytes.byteLength
  }
  return out
}

export const listUsbUpdateTargets = () => invoke<UsbUpdateTarget[]>('list_usb_update_targets')
export const listBleIapTargets = () => invoke<BleIapTarget[]>('list_ble_iap_targets')
export const installSdkRuntimeUsb = (payload: {
  source: string
  sdkTag: string
  runtimeSha256: string
  usbPath: string
}) => invoke<RuntimeInstallResult>('install_sdk_runtime_usb', payload)
export const installSdkRuntimeBleIap = (payload: {
  source: string
  sdkTag: string
  runtimeSha256: string
  bleIapId: string
}) => invoke<BleRuntimeInstallResult>('install_sdk_runtime_ble_iap', payload)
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

export async function onAppUpdateProgress(
  handler: (progress: AppUpdateProgress) => void,
): Promise<UnlistenFn> {
  if (!isTauri()) return () => {}
  return listen<AppUpdateProgress>('app-update-progress', event => handler(event.payload))
}

export interface ConnectionLostEvent {
  reason: 'lost' | 'revoked' | 'released'
  message: string
}

export async function onInstrumentConnectionLost(
  handler: (event: ConnectionLostEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauri()) return () => {}
  return listen<ConnectionLostEvent>('instrument-connection-lost', event => handler(event.payload))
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
    source: word(52),
  }
}

export function decodeRtcTimezone(data: DataView): number | null {
  if (data.byteLength === 0) return null
  if (data.byteLength !== 4) throw new Error('Invalid RTC timezone length')
  const offset = data.getInt32(0, true)
  if (offset < -720 || offset > 840) throw new Error('Invalid RTC timezone offset')
  return offset
}

export function decodeRtcEnabled(data: DataView): boolean | null {
  if (data.byteLength === 0) return null
  if (data.byteLength !== 1 || data.getUint8(0) > 1) throw new Error('Invalid RTC enabled response')
  return data.getUint8(0) === 1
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

function decodeAsciiCString(data: DataView, start: number, end: number): string | null {
  if (data.byteLength < end) return null
  const chars: string[] = []
  for (let offset = start; offset < end; offset++) {
    const byte = data.getUint8(offset)
    if (byte === 0) break
    if (byte < 0x20 || byte > 0x7e) return null
    chars.push(String.fromCharCode(byte))
  }
  return chars.length ? chars.join('') : null
}

export function decodeConnectedFirmwareInfo(
  runtime: DataView | null,
  identity: DataView | null,
  app: DataView | null,
): ConnectedFirmwareInfo {
  let mode: ConnectedFirmwareInfo['mode'] = 'unknown'
  let layout: ConnectedFirmwareInfo['layout'] = 'unknown'
  let runtimeVersion: string | null = null
  let bootProfileId: number | null = null
  let apiVersion: number | null = null
  let ramBase: number | null = null
  let appValid: boolean | null = null
  let appRunning: boolean | null = null
  let appVersion: number | null = null

  if (runtime && runtime.byteLength === 60 && runtime.getUint8(0) === 1) {
    const modeByte = runtime.getUint8(1)
    mode = modeByte === 1 ? 'iap' : modeByte === 2 ? 'runtime' : 'unknown'
    runtimeVersion = decodeAsciiCString(runtime, 28, 60)

    if (identity && identity.byteLength === 44) {
      bootProfileId = identity.getUint32(8, true)
      const runtimeRegion = identity.getUint32(24, true)
      const appOffset = identity.getUint32(28, true)
      const appRegion = identity.getUint32(32, true)
      apiVersion = identity.getUint32(36, true)
      ramBase = identity.getUint32(40, true)

      const iapAddr = modeByte === 1 ? runtime.getUint32(4, true) : runtime.getUint32(12, true)
      const iapSize = modeByte === 1 ? runtime.getUint32(8, true) : runtime.getUint32(16, true)
      const runtimeAddr = modeByte === 1 ? runtime.getUint32(12, true) : runtime.getUint32(4, true)
      if (iapAddr === 0x10000) {
        if (
          iapSize === 0x70000
          && runtimeAddr === 0x90000
          && runtimeRegion === 0x200000
          && appOffset === 0x200000
          && appRegion === 0x170000
        ) {
          layout = 'ble-v2'
        } else if (
          iapSize === 0x30000
          && runtimeAddr === 0x60000
          && runtimeRegion === 0x180000
          && appOffset === 0x180000
          && appRegion === 0x220000
        ) {
          layout = 'legacy'
        }
      }
    }
  } else if (identity && identity.byteLength === 44) {
    bootProfileId = identity.getUint32(8, true)
    apiVersion = identity.getUint32(36, true)
    ramBase = identity.getUint32(40, true)
  }

  if (app && app.byteLength === 28) {
    appValid = app.getUint8(0) !== 0
    appRunning = app.getUint8(1) !== 0
    appVersion = appValid ? app.getUint32(16, true) : null
  }

  return {
    mode,
    layout,
    runtimeVersion,
    bootProfileId,
    apiVersion,
    ramBase,
    appValid,
    appRunning,
    appVersion,
  }
}

export async function inspectConnectedFirmware(): Promise<ConnectedFirmwareInfo> {
  const runtime = await queryDeviceRaw('runtime').catch(() => null)
  const identity = await queryDeviceRaw('identity').catch(() => null)
  const app = await queryDeviceRaw('app').catch(() => null)
  return decodeConnectedFirmwareInfo(runtime, identity, app)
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

export type HaDataMode = 'compact' | 'full'
export type ConnectionLink = 'off' | 'ble' | 'mqtt'

export interface HaMonitorStatus {
  intervalS: number
  armed: boolean
}

export interface HaLiveStatus {
  enabled: boolean
}

export interface MqttStatus {
  version: number
  enabled: boolean
  connected: boolean
  passwordSaved: boolean
  caSaved: boolean
  mode: HaDataMode
  tls: boolean
  broker: string
  port: number
  intervalS: number
}

export interface MqttDiagnostics {
  tlsError: number
  tlsStack: number
  certificateVerifyFlags: number
  workerStage: number
}

export interface ConnectionStatus {
  version: number
  mqtt: MqttStatus
  wifi: {
    available: boolean
    mode: number
    connected: boolean
    hasIp: boolean
    ip: string
    rssiDbm: number | null
    reason: number | null
  }
  ble: {
    ready: boolean
    advertising: boolean
    connected: boolean
    bthomeEnabled: boolean | null
  }
  deviceMs: number
}

export interface ConnectionSetResult {
  accepted: boolean
  link: ConnectionLink
  mode: HaDataMode
  reconnectRequired: boolean
}

export function decodeHaMonitorStatus(view: DataView): HaMonitorStatus {
  if (view.byteLength !== 3) throw new Error('Invalid HA monitor status response')
  return {
    intervalS: view.getUint16(0, true),
    armed: view.getUint8(2) === 1,
  }
}

export function decodeHaLiveStatus(view: DataView): HaLiveStatus {
  if (view.byteLength !== 1) throw new Error('Invalid HA live status response')
  return { enabled: view.getUint8(0) === 1 }
}

export function decodeMqttStatus(view: DataView, offset = 0): MqttStatus {
  if (view.byteLength < offset + 72) {
    throw new Error('Unsupported MQTT configuration response')
  }
  const version = view.getUint8(offset)
  if (version !== 2 && version !== 3) {
    throw new Error('Unsupported MQTT configuration response')
  }
  const flags = view.getUint8(offset + 3)
  const validFlags = version === 3 ? 15 : 7
  if ((flags & ~validFlags) !== 0) {
    throw new Error('Unsupported MQTT configuration response')
  }
  const hostBytes = new Uint8Array(view.buffer, view.byteOffset + offset + 8, 64)
  const nul = hostBytes.indexOf(0)
  const broker = new TextDecoder('ascii').decode(nul >= 0 ? hostBytes.subarray(0, nul) : hostBytes)
  return {
    version,
    enabled: view.getUint8(offset + 1) === 1,
    connected: view.getUint8(offset + 2) === 1,
    passwordSaved: Boolean(flags & 1),
    caSaved: Boolean(flags & 2),
    mode: flags & 4 ? 'compact' : 'full',
    tls: (flags & 8) === 0,
    broker,
    port: view.getUint16(offset + 4, true),
    intervalS: view.getUint16(offset + 6, true),
  }
}

export function decodeMqttDiagnostics(view: DataView): MqttDiagnostics {
  if (view.byteLength !== 16) throw new Error('Invalid MQTT diagnostics response')
  return {
    tlsError: view.getInt32(0, true),
    tlsStack: view.getInt32(4, true),
    certificateVerifyFlags: view.getInt32(8, true),
    workerStage: view.getInt32(12, true),
  }
}

export function decodeConnectionStatus(view: DataView): ConnectionStatus {
  if (view.byteLength !== 96 || view.getUint8(72) !== 1) {
    throw new Error('Unsupported connection status response')
  }
  const mqtt = decodeMqttStatus(view, 0)
  const avail = view.getUint8(73)
  const wifiOk = Boolean(avail & 1)
  const bleOk = Boolean(avail & 2)
  const liveOk = Boolean(avail & 4)
  const wifiFlags = view.getUint8(75)
  const bleFlags = view.getUint8(76)
  const ip = `${view.getUint8(80)}.${view.getUint8(81)}.${view.getUint8(82)}.${view.getUint8(83)}`
  return {
    version: 1,
    mqtt,
    wifi: {
      available: wifiOk,
      mode: view.getUint8(74),
      connected: Boolean(wifiFlags & 1),
      hasIp: Boolean(wifiFlags & 2),
      ip,
      rssiDbm: wifiOk ? view.getInt32(84, true) : null,
      reason: wifiOk ? view.getInt32(88, true) : null,
    },
    ble: {
      ready: bleOk && Boolean(bleFlags & 1),
      advertising: bleOk && Boolean(bleFlags & 2),
      connected: bleOk && Boolean(bleFlags & 4),
      bthomeEnabled: liveOk ? view.getUint8(77) === 1 : null,
    },
    deviceMs: view.getUint32(92, true),
  }
}

export async function readHaMonitorStatus(): Promise<HaMonitorStatus> {
  return decodeHaMonitorStatus(await requestManagement({ action: 'haMonitorStatus' }))
}

export async function configureHaMonitor(intervalS: number): Promise<HaMonitorStatus> {
  return decodeHaMonitorStatus(await requestManagement({ action: 'haMonitorConfigure', intervalS }))
}

export async function setHaMonitorArmed(armed: boolean): Promise<HaMonitorStatus> {
  return decodeHaMonitorStatus(await requestManagement({ action: 'haMonitorSetArmed', armed }))
}

export async function readHaLiveStatus(): Promise<HaLiveStatus> {
  return decodeHaLiveStatus(await requestManagement({ action: 'haLiveStatus' }))
}

export async function setHaLiveEnabled(enabled: boolean): Promise<HaLiveStatus> {
  return decodeHaLiveStatus(await requestManagement({ action: 'haLiveSet', enabled }))
}

export async function readMqttStatus(): Promise<MqttStatus> {
  return decodeMqttStatus(await requestManagement({ action: 'mqttStatus' }))
}

export async function configureMqtt(params: {
  broker: string
  port: number
  intervalS: number
  username: string
  password: string
  caPem?: string
  compact: boolean
  tls?: boolean
}): Promise<MqttStatus> {
  return decodeMqttStatus(await requestManagement({ action: 'mqttConfigure', ...params }))
}

export async function setMqttEnabled(enabled: boolean): Promise<MqttStatus> {
  return decodeMqttStatus(await requestManagement({ action: 'mqttSetEnabled', enabled }))
}

export async function setMqttMode(compact: boolean): Promise<MqttStatus> {
  return decodeMqttStatus(await requestManagement({ action: 'mqttSetMode', compact }))
}

export async function resetMqtt(): Promise<MqttStatus> {
  return decodeMqttStatus(await requestManagement({ action: 'mqttReset' }))
}

export async function readMqttDiagnostics(): Promise<MqttDiagnostics> {
  return decodeMqttDiagnostics(await requestManagement({ action: 'mqttDiagnostics' }))
}

export interface MqttSleepStatus {
  enabled: boolean
  intervalS: number
}

export function decodeMqttSleepStatus(view: DataView): MqttSleepStatus | null {
  if (view.byteLength === 0) return null
  if (view.byteLength !== 4 || view.getUint8(0) !== 1 || view.getUint8(1) > 1) {
    throw new Error('Unsupported MQTT sleep response; update Runtime')
  }
  const intervalS = view.getUint16(2, true)
  if (intervalS < 15 || intervalS > 3600) {
    throw new Error('Unsupported MQTT sleep response; update Runtime')
  }
  return { enabled: view.getUint8(1) === 1, intervalS }
}

export async function readMqttSleepStatus(): Promise<MqttSleepStatus | null> {
  return decodeMqttSleepStatus(await requestManagement({ action: 'mqttSleepStatus' }))
}

export async function configureMqttSleep(enabled: boolean, intervalS: number): Promise<MqttSleepStatus> {
  const decoded = decodeMqttSleepStatus(
    await requestManagement({ action: 'mqttSleepConfigure', enabled, intervalS }),
  )
  if (!decoded) throw new Error('Unsupported MQTT sleep response; update Runtime')
  return decoded
}

export async function readConnectionStatus(): Promise<ConnectionStatus> {
  return decodeConnectionStatus(await requestManagement({ action: 'connectionStatus' }))
}

export interface DeviceCalibrationData {
  version: number
  factors: number[]
}

export function decodeDeviceCalibration(data: DataView): DeviceCalibrationData | null {
  if (data.byteLength !== 56) return null
  const version = data.getUint32(0, true)
  if (version !== 1) return null
  const factors = Array.from({ length: 13 }, (_, i) => data.getUint32(4 + i * 4, true))
  return { version, factors }
}

export interface ReconstructedSpectrumFrame {
  algorithm: string
  modelId: number
  calibrationApplied: boolean
  points: [number, number][]
  peakNm: number
  directRa: number | null
  lux: number | null
  cctK: number | null
  duv: number | null
  xy: [number, number] | null
}

export interface ReconstructedSummaryItem {
  peakNm: number | null
  directRa: number | null
  lux: number | null
  cctK: number | null
  duv: number | null
}

export async function reconstructSpectrumFrame(params: {
  channels: number[]
  channelLayout: 'raw18' | 'ordered12'
  gainMilli: number
  integrationUs: number
  calibrationFactors?: number[] | null
}): Promise<ReconstructedSpectrumFrame> {
  if (!isDesktopRuntime()) {
    throw new Error('Host spectrum reconstruction requires the Tauri desktop runtime')
  }
  return invoke<ReconstructedSpectrumFrame>('reconstruct_spectrum_frame', {
    request: {
      channels: params.channels.map(v => Math.max(0, Math.min(65535, Math.round(v)))),
      channelLayout: params.channelLayout,
      gainMilli: params.gainMilli,
      integrationUs: params.integrationUs,
      calibrationFactors: params.calibrationFactors ?? null,
    },
  })
}

export async function reconstructSpectrumSummaryBatch(params: {
  channelLayout: 'raw18' | 'ordered12'
  calibrationFactors?: number[] | null
  frames: { channels: number[]; gainMilli: number; integrationUs: number }[]
}): Promise<ReconstructedSummaryItem[] | null> {
  if (!isDesktopRuntime()) return null
  return invoke<ReconstructedSummaryItem[]>('reconstruct_spectrum_summary_batch', {
    request: {
      channelLayout: params.channelLayout,
      calibrationFactors: params.calibrationFactors ?? null,
      frames: params.frames.map(f => ({
        channels: f.channels.map(v => Math.max(0, Math.min(65535, Math.round(v)))),
        gainMilli: f.gainMilli,
        integrationUs: f.integrationUs,
      })),
    },
  })
}

export interface RecorderDownloadProgress {
  kind: 'spectrum' | 'plant'
  loaded: number
  total: number
}

export async function onRecorderDownloadProgress(
  handler: (progress: RecorderDownloadProgress) => void,
): Promise<UnlistenFn> {
  if (!isDesktopRuntime()) return () => {}
  return listen<RecorderDownloadProgress>('recorder-download-progress', (event) => {
    handler(event.payload)
  })
}

export async function downloadSpectrumRecordsNative(): Promise<{
  status: {
    intervalSeconds: number
    flushSamples: number
    batches: number
    records: number
    capacity: number
    retentionSeconds: number
    lastError: number
  }
  records: {
    bootId: number
    firstSlotMs: number
    sampleIndex: number
    timestampMs: number
    elapsedMs: number
    intervalSeconds: number
    gainMilli: number
    integrationUs: number
    channels: number[]
  }[]
} | null> {
  if (!isDesktopRuntime()) return null
  return invoke('download_spectrum_records')
}

export async function downloadPlantRecordsNative(
  deviceId: string,
  serial: string,
): Promise<{
  status: {
    records: number
    capacity: number
    retentionSeconds: number
    batches: number
    lastError: number
  }
  samples: {
    sessionId: number
    elapsedMs: number
    timestampMs: number
    ppfd: number
    dose: number
    modelId: number
    calibrationId: number
  }[]
} | null> {
  if (!isDesktopRuntime()) return null
  return invoke('download_plant_records', { deviceId, serial })
}

export async function setConnectionRoute(link: ConnectionLink, mode: HaDataMode): Promise<ConnectionSetResult> {
  const linkCode = link === 'off' ? 0 : link === 'ble' ? 1 : 2
  const view = await requestManagement({ action: 'connectionSet', link: linkCode, compact: mode === 'compact' })
  return {
    accepted: view.byteLength >= 1 && view.getUint8(0) === 1,
    link,
    mode,
    reconnectRequired: view.byteLength >= 4 && view.getUint8(3) === 1,
  }
}
