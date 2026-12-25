<script setup lang="ts">
import {
  Bluetooth,
  CheckCircle2,
  DownloadCloud,
  ExternalLink,
  FolderOpen,
  Layers,
  Lock,
  Package,
  RefreshCw,
  Trash2,
  Upload,
  Usb,
  Wifi,
} from '@lucide/vue'
import { computed, onActivated, onMounted, onUnmounted, ref, watch } from 'vue'
import ConfirmDialog from '../components/ConfirmDialog.vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useToast } from '../composables/useToast'
import { useUpdates } from '../composables/useUpdates'
import {
  checkSdkReleases,
  clearLocalSdkPackage,
  getLocalSdkPackage,
  importLocalSdkPackage,
  importLocalSdkPaths,
  inspectConnectedFirmware,
  installSdkAppBle,
  installSdkAppUsb,
  installSdkAppWifi,
  installSdkRuntimeBleIap,
  installSdkRuntimeUsb,
  isDesktopRuntime,
  isLocalSdkTargetPath,
  listBleIapTargets,
  listUsbUpdateTargets,
  onFirmwareUpdateProgress,
  onNativeFileDrop,
  openSdkArchiveDownload,
  openSdkReleases,
  packLocalSdkFolderBundle,
  type BleIapTarget,
  type ConnectedFirmwareInfo,
  type FirmwareUpdateProgress,
  type LocalPackageVariantInfo,
  type LocalSdkPackageInfo,
  type RepositoryStatus,
  type UsbUpdateTarget,
} from '../services/desktop'

type UpdateTransport = 'usb' | 'wifi' | 'ble'
type PendingAction =
  | { kind: 'usb-runtime' }
  | { kind: 'usb-app' }
  | { kind: 'usb-both' }
  | { kind: 'wifi-app' }
  | { kind: 'ble-app' }
  | { kind: 'ble-iap-runtime' }
  | { kind: 'ble-both' }

const { copy, formatFixed, formatNumber } = useI18n()
const toast = useToast()
const {
  connected,
  connectedWifiIp,
  devices,
  instrument,
  lastConnectedId,
  disconnect,
} = useInstrument()
const {
  cosFirmwareStatus,
  checkingCosFirmware,
  firmwareReminder,
  checkCosFirmwareNow,
} = useUpdates()

const cosSource = {
  name: 'COS',
  url: 'https://tinspec-1391837347.cos.ap-guangzhou.myqcloud.com/firmware/latest.json',
}

const mirrorSources = [
  { name: 'Gitee', url: 'https://gitee.com/orvyn/tinySpec/releases' },
  { name: 'GitHub', url: 'https://github.com/OrvynAI/tinySpec/releases' },
]

const sources = [cosSource, ...mirrorSources]

const results = ref<RepositoryStatus[]>([])
const checking = ref(false)
const checkError = ref('')
const selectedSource = ref(cosSource.name)

watch(
  cosFirmwareStatus,
  (status) => {
    if (!status) return
    results.value = [
      status,
      ...results.value.filter(item => item.name !== cosSource.name),
    ]
    if (status.release && selectedSource.value !== 'Local') {
      selectedSource.value = cosSource.name
    }
  },
  { immediate: true },
)

const localPackage = ref<LocalSdkPackageInfo | null>(null)
const importingLocal = ref(false)
const localError = ref('')
const dragActive = ref(false)
const archiveInput = ref<HTMLInputElement | null>(null)
const folderInput = ref<HTMLInputElement | null>(null)

const connectedTransport = computed<UpdateTransport | null>(() => {
  if (!connected.value || !instrument.value) return null
  if (instrument.value.transport === 'USB') return 'usb'
  if (instrument.value.transport === 'Wi-Fi') return 'wifi'
  if (instrument.value.transport === 'BLE') return 'ble'
  return null
})

const transport = ref<UpdateTransport>(connectedTransport.value ?? 'usb')

const wifiIp = ref(connectedWifiIp.value ?? '192.168.4.1')
const usbTargets = ref<UsbUpdateTarget[]>([])
const scanningUsb = ref(false)
const selectedUsbPath = ref('')
const scannedBleTargets = ref<BleIapTarget[]>([])
const scanningBle = ref(false)
const selectedBleId = ref('')
const connectedFwInfo = ref<ConnectedFirmwareInfo | null>(null)
const inspectingConnected = ref(false)

const installing = ref(false)
const installMessage = ref('')
const installSuccess = ref(false)
const progress = ref<FirmwareUpdateProgress | null>(null)
const pendingAction = ref<PendingAction | null>(null)

let unlistenProgress: (() => void) | null = null
let unlistenDrop: (() => void) | null = null
let activeMounted = true
let inspectGeneration = 0

watch(connectedWifiIp, (ip) => {
  if (ip) wifiIp.value = ip
})

watch(
  connectedTransport,
  (active) => {
    if (active) {
      transport.value = active
    }
  },
  { immediate: true },
)

async function refreshConnectedFirmware() {
  const gen = ++inspectGeneration
  if (!connected.value || !isDesktopRuntime()) {
    connectedFwInfo.value = null
    inspectingConnected.value = false
    return
  }
  inspectingConnected.value = true
  try {
    const info = await inspectConnectedFirmware()
    if (gen === inspectGeneration && activeMounted) {
      connectedFwInfo.value = info
    }
  } catch {
    if (gen === inspectGeneration && activeMounted) {
      connectedFwInfo.value = null
    }
  } finally {
    if (gen === inspectGeneration && activeMounted) {
      inspectingConnected.value = false
    }
  }
}

watch(
  [connected, lastConnectedId],
  ([isConnected]) => {
    if (isConnected) {
      void refreshConnectedFirmware()
    } else {
      inspectGeneration++
      connectedFwInfo.value = null
      inspectingConnected.value = false
      if (transport.value === 'usb' && !usbTargets.value.length) {
        void refreshUsb()
      }
    }
  },
  { immediate: true },
)

const bleTargets = computed<BleIapTarget[]>(() => {
  const merged = new Map<string, BleIapTarget>()
  for (const item of scannedBleTargets.value) {
    merged.set(item.id, item)
  }
  for (const item of devices.value) {
    if (item.transport === 'BLE' && !merged.has(item.id)) {
      merged.set(item.id, {
        id: item.id,
        name: item.name,
        mode: 'runtime',
      })
    }
  }
  return Array.from(merged.values())
})

watch(
  bleTargets,
  (list) => {
    if (!list.length) {
      selectedBleId.value = ''
      return
    }
    if (!list.some(item => item.id === selectedBleId.value)) {
      selectedBleId.value = list[0].id
    }
  },
  { immediate: true },
)

const activeUsbPath = computed(() => {
  if (connectedTransport.value === 'usb' && lastConnectedId.value.startsWith('usb:')) {
    return lastConnectedId.value.slice(4)
  }
  return selectedUsbPath.value
})

const activeWifiIp = computed(() => {
  if (connectedTransport.value === 'wifi' && connectedWifiIp.value) {
    return connectedWifiIp.value
  }
  return wifiIp.value.trim()
})

const activeBleId = computed(() => {
  if (connectedTransport.value === 'ble' && lastConnectedId.value.startsWith('ble:')) {
    return lastConnectedId.value
  }
  return selectedBleId.value
})

const selectedUsbTarget = computed(() =>
  usbTargets.value.find(item => item.path === activeUsbPath.value) ?? null,
)

const selectedBleTarget = computed(() =>
  bleTargets.value.find(item => item.id === activeBleId.value) ?? null,
)

const activeTargetInfo = computed(() => {
  if (connectedTransport.value !== null && connectedFwInfo.value) {
    return {
      mode: connectedFwInfo.value.mode,
      layout: connectedFwInfo.value.layout,
      version: connectedFwInfo.value.runtimeVersion ?? instrument.value?.firmwareVersion ?? null,
      bootProfileId: connectedFwInfo.value.bootProfileId,
      apiVersion: connectedFwInfo.value.apiVersion,
      appValid: connectedFwInfo.value.appValid,
      appVersion: connectedFwInfo.value.appVersion,
    }
  }
  if (transport.value === 'usb' && selectedUsbTarget.value) {
    return {
      mode: selectedUsbTarget.value.mode,
      layout: selectedUsbTarget.value.layout,
      version: selectedUsbTarget.value.version,
      bootProfileId: selectedUsbTarget.value.bootProfileId,
      apiVersion: selectedUsbTarget.value.apiVersion,
      appValid: selectedUsbTarget.value.appValid,
      appVersion: selectedUsbTarget.value.appVersion,
    }
  }
  if (transport.value === 'ble' && selectedBleTarget.value) {
    return {
      mode: selectedBleTarget.value.mode,
      layout: selectedBleTarget.value.mode === 'iap' ? 'ble-v2' : 'unknown',
      version: null,
      bootProfileId: null,
      apiVersion: null,
      appValid: null,
      appVersion: null,
    }
  }
  return null
})

const iapProtectionBlocked = computed(() => {
  if (connectedTransport.value !== null) return false
  const target = selectedUsbTarget.value
  if (!target || target.mode !== 'iap') return false
  return target.iapProtectionReady === false && target.iapProtectionPending === false
})

function sourceStatus(name: string) {
  return results.value.find(item => item.name === name)
}

function describeError(code: string | null) {
  if (code === 'noUpdates') return copy.value.updates.errors.noUpdates
  if (code === 'missing') return copy.value.updates.errors.missing
  if (code === 'rateLimited') return copy.value.updates.errors.rateLimited
  if (code === 'metadata') return copy.value.updates.errors.metadata
  return copy.value.updates.errors.network
}

function sourceDisplayName(name: string) {
  return name === 'COS' ? copy.value.updates.cosName : name
}

function selectPreferredRemoteSource() {
  if (selectedSource.value === 'Local') return
  const preferred = sources.find(source => Boolean(sourceStatus(source.name)?.release))
  if (preferred) {
    selectedSource.value = preferred.name
  } else if (!sources.some(source => source.name === selectedSource.value)) {
    selectedSource.value = cosSource.name
  }
}

const activeRelease = computed(() =>
  selectedSource.value === 'Local'
    ? localPackage.value?.release ?? null
    : sourceStatus(selectedSource.value)?.release ?? null,
)

const canInstallRuntime = computed(() =>
  selectedSource.value === 'Local'
    ? Boolean(localPackage.value?.hasRuntimeBinary)
    : Boolean(activeRelease.value),
)

const canInstallApp = computed(() =>
  selectedSource.value === 'Local'
    ? Boolean(localPackage.value?.hasAppBinary)
    : Boolean(activeRelease.value),
)

const canInstallBleIapRuntime = computed(() => {
  if (!canInstallRuntime.value) return false
  if (selectedSource.value === 'Local') {
    const variants = localPackage.value?.variants ?? []
    return variants.some(v => v.layout === 'ble-v2' && v.hasRuntimeBinary)
  }
  const rel = activeRelease.value
  if (!rel) return false
  if (rel.layouts && rel.layouts.length > 0) {
    return rel.layouts.some(item => item.layout === 'ble-v2')
  }
  return false
})

const localMissingBleV2Runtime = computed(() => {
  if (selectedSource.value === 'Local') {
    return Boolean(localPackage.value) && !canInstallBleIapRuntime.value
  }
  return Boolean(activeRelease.value) && !canInstallBleIapRuntime.value
})

function isVariantBootProfileCompatible(deviceBoot: number, variant: LocalPackageVariantInfo): boolean {
  if (deviceBoot === variant.release.bootProfileId) return true
  if (variant.compatibleBootProfiles.includes(deviceBoot)) return true
  const mapped = variant.legacyIdentityProfiles[String(deviceBoot)]
  if (mapped != null) {
    return mapped === variant.release.bootProfileId || variant.compatibleBootProfiles.includes(mapped)
  }
  return false
}

function parseRuntimeRevision(version: string | null | undefined): number | null {
  if (!version) return null
  const match = /^r(\d+)/i.exec(version.trim())
  return match ? Number(match[1]) : null
}

function isRuntimeApiCompatible(
  deviceApi: number | null | undefined,
  minRuntimeApi: string | null | undefined,
): boolean {
  if (deviceApi == null || !minRuntimeApi) return true
  const required = Number(minRuntimeApi)
  if (!Number.isFinite(required)) return true
  return deviceApi >= required
}

const targetSupportsBleReturn = computed(() => {
  const rel = activeRelease.value
  if (!rel || !canInstallBleIapRuntime.value) return false
  return (parseRuntimeRevision(rel.runtimeVersion) ?? 0) >= 91
})

const bleCanFlashRuntime = computed(() => {
  if (transport.value !== 'ble') return false
  if (connectedTransport.value === 'ble') {
    const info = connectedFwInfo.value
    if (!info) return false
    return info.layout === 'ble-v2' && (parseRuntimeRevision(info.runtimeVersion) ?? 0) >= 91
  }
  const target = selectedBleTarget.value
  if (!target) return false
  if (target.mode === 'iap') return true
  return targetSupportsBleReturn.value
})

const bleIsIapRecovery = computed(() =>
  connectedTransport.value === null && selectedBleTarget.value?.mode === 'iap',
)

const updatePlan = computed<{
  action: PendingAction['kind'] | null
  summary: string | null
  warning: string | null
  blockedReason: string | null
}>(() => {
  const rel = activeRelease.value
  if (!rel) {
    return { action: null, summary: null, warning: null, blockedReason: null }
  }

  if (transport.value === 'usb') {
    if (!activeUsbPath.value || iapProtectionBlocked.value) {
      return { action: null, summary: null, warning: null, blockedReason: null }
    }
    if (canInstallRuntime.value && canInstallApp.value) {
      return {
        action: 'usb-both',
        summary: copy.value.updates.planRuntimeAndApp(rel.runtimeVersion, rel.appVersion, 'USB'),
        warning: null,
        blockedReason: null,
      }
    }
    if (canInstallRuntime.value) {
      return {
        action: 'usb-runtime',
        summary: copy.value.updates.planRuntimeOnly(rel.runtimeVersion, 'USB'),
        warning: null,
        blockedReason: null,
      }
    }
    if (canInstallApp.value && activeTargetInfo.value?.mode !== 'iap') {
      return {
        action: 'usb-app',
        summary: copy.value.updates.planAppOnly(rel.appVersion, 'USB'),
        warning: null,
        blockedReason: null,
      }
    }
    return { action: null, summary: null, warning: null, blockedReason: null }
  }

  if (transport.value === 'ble') {
    if (!activeBleId.value) {
      return { action: null, summary: null, warning: null, blockedReason: null }
    }
    const info = connectedTransport.value === 'ble' ? connectedFwInfo.value : null
    if (bleIsIapRecovery.value || (connectedTransport.value === 'ble' && bleCanFlashRuntime.value)) {
      if (targetSupportsBleReturn.value && canInstallApp.value) {
        return {
          action: 'ble-both',
          summary: copy.value.updates.planRuntimeAndApp(rel.runtimeVersion, rel.appVersion, 'BLE (ble-v2)'),
          warning: null,
          blockedReason: null,
        }
      }
      if (targetSupportsBleReturn.value) {
        return {
          action: 'ble-iap-runtime',
          summary: copy.value.updates.planRuntimeOnly(rel.runtimeVersion, 'BLE (ble-v2)'),
          warning: null,
          blockedReason: null,
        }
      }
      if (bleIsIapRecovery.value) {
        return {
          action: null,
          summary: null,
          warning: null,
          blockedReason: copy.value.updates.bleIapMissingLayoutHint,
        }
      }
      if (canInstallApp.value) {
        return {
          action: 'ble-app',
          summary: copy.value.updates.planAppOnly(rel.appVersion, 'BLE'),
          warning: copy.value.updates.bleIapMissingLayoutHint,
          blockedReason: null,
        }
      }
      return { action: null, summary: null, warning: null, blockedReason: null }
    }

    if (connectedTransport.value === 'ble') {
      if (info && !isRuntimeApiCompatible(info.apiVersion, rel.minRuntimeApi)) {
        return {
          action: null,
          summary: null,
          warning: null,
          blockedReason: copy.value.updates.bleApiIncompatibleHint(
            info.runtimeVersion ?? '—',
            rel.runtimeVersion,
          ),
        }
      }
      if (canInstallApp.value) {
        return {
          action: 'ble-app',
          summary: copy.value.updates.planAppOnly(rel.appVersion, 'BLE'),
          warning: copy.value.updates.bleLegacyRuntimeHint,
          blockedReason: null,
        }
      }
      return { action: null, summary: null, warning: null, blockedReason: null }
    }

    // Unconnected scanned BLE Runtime target
    if (targetSupportsBleReturn.value && canInstallApp.value) {
      return {
        action: 'ble-both',
        summary: copy.value.updates.planRuntimeAndApp(rel.runtimeVersion, rel.appVersion, 'BLE (ble-v2)'),
        warning: null,
        blockedReason: null,
      }
    }
    if (canInstallApp.value) {
      return {
        action: 'ble-app',
        summary: copy.value.updates.planAppOnly(rel.appVersion, 'BLE'),
        warning: localMissingBleV2Runtime.value ? copy.value.updates.bleIapMissingLayoutHint : null,
        blockedReason: null,
      }
    }
    return { action: null, summary: null, warning: null, blockedReason: null }
  }

  // Wi-Fi
  if (!activeWifiIp.value) {
    return { action: null, summary: null, warning: null, blockedReason: null }
  }
  const info = connectedTransport.value === 'wifi' ? connectedFwInfo.value : null
  const canBleV2 = info?.layout === 'ble-v2'
  if (info && !isRuntimeApiCompatible(info.apiVersion, rel.minRuntimeApi)) {
    return {
      action: null,
      summary: null,
      warning: null,
      blockedReason: copy.value.updates.wifiApiIncompatibleHint(
        info.runtimeVersion ?? '—',
        rel.runtimeVersion,
        canBleV2,
      ),
    }
  }
  if (canInstallApp.value) {
    return {
      action: 'wifi-app',
      summary: copy.value.updates.planAppOnly(rel.appVersion, 'Wi-Fi'),
      warning: copy.value.updates.wifiRuntimeHint(canBleV2),
      blockedReason: null,
    }
  }
  return { action: null, summary: null, warning: null, blockedReason: null }
})

function findMatchingVariant(
  target: { layout: string; bootProfileId: number | null },
  pkg: LocalSdkPackageInfo,
): LocalPackageVariantInfo | null {
  const variants = pkg.variants.length
    ? pkg.variants
    : [{
        layout: 'legacy',
        release: pkg.release,
        runtimeBytes: pkg.runtimeBytes,
        hasRuntimeBinary: pkg.hasRuntimeBinary,
        hasAppBinary: pkg.hasAppBinary,
        compatibleBootProfiles: pkg.compatibleBootProfiles,
        legacyIdentityProfiles: pkg.legacyIdentityProfiles,
        ramBase: pkg.ramBase,
      }]
  return variants.find((variant) => {
    if (target.layout !== 'unknown' && variant.layout !== target.layout) {
      return false
    }
    if (target.bootProfileId != null && !isVariantBootProfileCompatible(target.bootProfileId, variant)) {
      return false
    }
    return true
  }) ?? null
}

const localCompatibility = computed(() => {
  const pkg = localPackage.value
  if (!pkg) return null
  const dev = activeTargetInfo.value
  if (dev && (dev.bootProfileId != null || dev.version != null || dev.mode === 'iap')) {
    const matched = findMatchingVariant(dev, pkg)
    if (dev.bootProfileId != null && !matched) {
      const supported = (pkg.variants.length ? pkg.variants : [{ layout: 'legacy', release: pkg.release }])
        .map(v => `${v.layout}:${v.release.bootProfileId}`)
        .join(' / ')
      return {
        tone: 'danger' as const,
        message: copy.value.updates.compat.bootMismatch(
          dev.bootProfileId,
          supported,
        ),
      }
    }
    const targetRelease = matched?.release ?? pkg.release
    if (dev.mode === 'iap') {
      return {
        tone: 'warning' as const,
        message: copy.value.updates.compat.usbIapMode(
          targetRelease.runtimeVersion,
          targetRelease.appVersion,
          matched?.layout,
        ),
      }
    }
    if (dev.version && dev.version !== targetRelease.runtimeVersion) {
      const currentApp = dev.appValid && dev.appVersion != null
        ? `v${dev.appVersion}`
        : '—'
      return {
        tone: 'info' as const,
        message: copy.value.updates.compat.usbNeedsBoth(
          dev.version,
          currentApp,
          targetRelease.runtimeVersion,
          targetRelease.appVersion,
        ),
      }
    }
    if (dev.version === targetRelease.runtimeVersion) {
      if (!dev.appValid || dev.appVersion == null || dev.appVersion < targetRelease.appVersion) {
        const currentApp = dev.appValid && dev.appVersion != null
          ? `v${dev.appVersion}`
          : '—'
        return {
          tone: 'success' as const,
          message: copy.value.updates.compat.usbAppUpgrade(
            targetRelease.runtimeVersion,
            currentApp,
            targetRelease.appVersion,
          ),
        }
      }
      return {
        tone: 'warning' as const,
        message: copy.value.updates.compat.usbUpToDate(
          dev.version,
          dev.appVersion,
          targetRelease.appVersion,
        ),
      }
    }
  }
  if (connected.value && instrument.value) {
    return {
      tone: 'info' as const,
      message: copy.value.updates.compat.wirelessConnected(
        instrument.value.transport,
        instrument.value.model,
        connectedFwInfo.value?.layout,
      ),
    }
  }
  return {
    tone: 'info' as const,
    message: copy.value.updates.compat.noDevice,
  }
})

const progressPercent = computed(() => {
  const current = progress.value
  if (!current || current.totalBytes <= 0) return null
  return Math.min(100, Math.round((current.sentBytes / current.totalBytes) * 100))
})

const confirmDialogTitle = computed(() => {
  const action = pendingAction.value
  if (!action) return ''
  if (action.kind === 'usb-runtime') return copy.value.updates.confirmRuntimeTitle
  if (action.kind === 'ble-iap-runtime') return copy.value.updates.confirmBleIapRuntimeTitle
  if (action.kind === 'usb-both') return copy.value.updates.confirmBothTitle
  if (action.kind === 'ble-both') return copy.value.updates.confirmBleBothTitle
  return copy.value.updates.confirmTitle
})

const bleTargetLabel = computed(() => {
  if (connectedTransport.value === 'ble' && instrument.value) {
    return `${instrument.value.model}${instrument.value.serialNumber ? ` (${instrument.value.serialNumber})` : ''}`
  }
  return selectedBleTarget.value?.name ?? activeBleId.value
})

const confirmDialogBody = computed(() => {
  const action = pendingAction.value
  const release = activeRelease.value
  if (!action || !release) return ''
  if (action.kind === 'usb-runtime') {
    return copy.value.updates.confirmRuntimeBody(
      release.tag,
      release.runtimeVersion,
      activeUsbPath.value,
    )
  }
  if (action.kind === 'ble-iap-runtime') {
    return copy.value.updates.confirmBleIapRuntimeBody(
      release.tag,
      release.runtimeVersion,
      bleTargetLabel.value,
    )
  }
  if (action.kind === 'usb-both') {
    return copy.value.updates.confirmBothBody(
      release.tag,
      release.runtimeVersion,
      release.appVersion,
      activeUsbPath.value,
    )
  }
  if (action.kind === 'ble-both') {
    return copy.value.updates.confirmBleBothBody(
      release.tag,
      release.runtimeVersion,
      release.appVersion,
      bleTargetLabel.value,
    )
  }
  if (action.kind === 'usb-app') {
    return copy.value.updates.confirmBody(
      release.tag,
      release.appVersion,
      activeUsbPath.value,
      'USB',
    )
  }
  if (action.kind === 'ble-app') {
    return copy.value.updates.confirmBody(
      release.tag,
      release.appVersion,
      bleTargetLabel.value,
      'BLE',
    )
  }
  return copy.value.updates.confirmBody(
    release.tag,
    release.appVersion,
    activeWifiIp.value,
    'Wi-Fi',
  )
})

async function refreshUsb() {
  if (!isDesktopRuntime() || scanningUsb.value || installing.value) return
  scanningUsb.value = true
  try {
    const found = await listUsbUpdateTargets()
    usbTargets.value = found
    if (!found.some(item => item.path === selectedUsbPath.value)) {
      selectedUsbPath.value = found[0]?.path ?? ''
    }
  } catch (cause) {
    toast.error(String(cause))
  } finally {
    scanningUsb.value = false
  }
}

async function refreshBle() {
  if (!isDesktopRuntime() || scanningBle.value || installing.value) return
  scanningBle.value = true
  try {
    if (connected.value) {
      await disconnect()
    }
    const found = await listBleIapTargets()
    scannedBleTargets.value = found
    if (!found.some(item => item.id === selectedBleId.value)) {
      selectedBleId.value = found[0]?.id ?? ''
    }
  } catch (cause) {
    toast.error(String(cause))
  } finally {
    scanningBle.value = false
  }
}

async function openReleasePage(event: MouseEvent, source: string) {
  if (!isDesktopRuntime()) return
  event.preventDefault()
  try {
    await openSdkReleases(source)
  } catch {
    toast.error(copy.value.updates.openReleasesError)
  }
}

async function downloadFullPackage(source: 'Gitee' | 'GitHub') {
  const tag = sourceStatus(source)?.release?.tag ?? null
  if (!isDesktopRuntime()) {
    const fallback = sources.find(item => item.name === source)?.url
    if (fallback) window.open(fallback, '_blank', 'noopener,noreferrer')
    return
  }
  try {
    await openSdkArchiveDownload(source, tag)
  } catch {
    toast.error(copy.value.updates.openReleasesError)
  }
}

function triggerArchivePicker() {
  if (importingLocal.value || installing.value) return
  archiveInput.value?.click()
}

function triggerFolderPicker() {
  if (importingLocal.value || installing.value) return
  folderInput.value?.click()
}

function applyImportedLocalPackage(info: LocalSdkPackageInfo) {
  localPackage.value = info
  selectedSource.value = 'Local'
  installMessage.value = ''
  toast.success(copy.value.updates.localLoadedToast(info.release.tag))
  if (!connected.value && !usbTargets.value.length) {
    void refreshUsb()
  }
}

async function submitLocalBytes(fileName: string, bytes: Uint8Array) {
  if (!isDesktopRuntime()) {
    localError.value = copy.value.updates.localDesktopOnly
    toast.error(localError.value)
    return
  }
  importingLocal.value = true
  localError.value = ''
  try {
    const info = await importLocalSdkPackage(fileName, bytes)
    applyImportedLocalPackage(info)
  } catch (cause) {
    localError.value = String(cause)
    toast.error(localError.value)
  } finally {
    importingLocal.value = false
  }
}

async function handleNativeDropPaths(paths: string[]) {
  if (!paths.length || importingLocal.value || installing.value) return
  importingLocal.value = true
  localError.value = ''
  try {
    const info = await importLocalSdkPaths(paths)
    applyImportedLocalPackage(info)
  } catch (cause) {
    localError.value = String(cause)
    toast.error(localError.value)
  } finally {
    importingLocal.value = false
  }
}

async function handleArchiveFile(file: File) {
  if (importingLocal.value || installing.value) return
  const buffer = await file.arrayBuffer()
  await submitLocalBytes(file.name, new Uint8Array(buffer))
}

async function onArchiveSelected(event: Event) {
  const input = event.target as HTMLInputElement
  const file = input.files?.[0]
  input.value = ''
  if (!file) return
  await handleArchiveFile(file)
}

async function handleFolderEntries(files: { path: string; file: File }[], fallbackName: string) {
  const matched = files.filter(item => isLocalSdkTargetPath(item.path))
  if (!matched.length) {
    localError.value = copy.value.updates.localFolderEmpty
    toast.error(localError.value)
    return
  }
  const loaded = await Promise.all(
    matched.map(async item => ({
      path: item.path,
      bytes: new Uint8Array(await item.file.arrayBuffer()),
    })),
  )
  const bundle = packLocalSdkFolderBundle(loaded)
  const rootName = matched[0].path.replace(/\\/g, '/').split('/')[0] || fallbackName
  await submitLocalBytes(rootName, bundle)
}

async function onFolderSelected(event: Event) {
  const input = event.target as HTMLInputElement
  const list = input.files ? Array.from(input.files) : []
  input.value = ''
  if (!list.length || importingLocal.value || installing.value) return
  const entries = list.map(file => ({
    path: (file as File & { webkitRelativePath?: string }).webkitRelativePath || file.name,
    file,
  }))
  await handleFolderEntries(entries, 'sdk-folder')
}

interface DropFileEntry {
  isFile: boolean
  isDirectory: boolean
  name: string
  file?: (cb: (file: File) => void, err?: (e: unknown) => void) => void
  createReader?: () => { readEntries: (cb: (entries: DropFileEntry[]) => void, err?: (e: unknown) => void) => void }
}

async function readDroppedDirectory(
  entry: DropFileEntry,
  prefix: string,
  out: { path: string; file: File }[],
  depth = 0,
): Promise<void> {
  if (depth > 4) return
  if (entry.isFile && entry.file) {
    const path = prefix ? `${prefix}/${entry.name}` : entry.name
    if (!isLocalSdkTargetPath(path)) return
    const file = await new Promise<File>((resolve, reject) => entry.file!(resolve, reject))
    out.push({ path, file })
    return
  }
  if (entry.isDirectory && entry.createReader) {
    const nextPrefix = prefix ? `${prefix}/${entry.name}` : entry.name
    const reader = entry.createReader()
    while (true) {
      const batch = await new Promise<DropFileEntry[]>((resolve, reject) =>
        reader.readEntries(resolve, reject),
      )
      if (!batch.length) break
      for (const child of batch) {
        await readDroppedDirectory(child, nextPrefix, out, depth + 1)
      }
    }
  }
}

async function onPackageDrop(event: DragEvent) {
  dragActive.value = false
  if (importingLocal.value || installing.value) return
  const items = event.dataTransfer?.items
  if (items?.length) {
    const firstItem = items[0] as DataTransferItem & { webkitGetAsEntry?: () => DropFileEntry | null }
    const entry = firstItem.webkitGetAsEntry?.()
    if (entry?.isDirectory) {
      importingLocal.value = true
      localError.value = ''
      try {
        const collected: { path: string; file: File }[] = []
        await readDroppedDirectory(entry, '', collected)
        importingLocal.value = false
        await handleFolderEntries(collected, entry.name)
      } catch (cause) {
        importingLocal.value = false
        localError.value = String(cause)
        toast.error(localError.value)
      }
      return
    }
  }
  const file = event.dataTransfer?.files?.[0]
  if (file) {
    await handleArchiveFile(file)
  }
}

async function removeLocalPackage() {
  if (installing.value || importingLocal.value) return
  try {
    if (isDesktopRuntime()) {
      await clearLocalSdkPackage()
    }
  } catch {
    // Ignore cleanup errors if already empty.
  }
  localPackage.value = null
  localError.value = ''
  if (selectedSource.value === 'Local') {
    selectedSource.value = sources[0].name
  }
}

async function checkCos() {
  if (!isDesktopRuntime() || checkingCosFirmware.value || installing.value) return
  await checkCosFirmwareNow()
}

async function check() {
  if (checking.value || installing.value) return
  checking.value = true
  checkError.value = ''
  try {
    const next = await checkSdkReleases()
    results.value = next
    const cosItem = next.find(item => item.name === cosSource.name)
    if (cosItem) {
      cosFirmwareStatus.value = cosItem
    }
    selectPreferredRemoteSource()
  } catch {
    checkError.value = copy.value.updates.checkError
  } finally {
    checking.value = false
  }
}

function requestUnifiedInstall() {
  if (!activeRelease.value || installing.value || !updatePlan.value.action) return
  pendingAction.value = { kind: updatePlan.value.action }
}

async function performInstall() {
  const action = pendingAction.value
  pendingAction.value = null
  const revision = activeRelease.value
  if (!action || !revision || installing.value) return

  const targetUsbPath = activeUsbPath.value
  const targetWifiIp = activeWifiIp.value
  const targetBleId = activeBleId.value

  installing.value = true
  installMessage.value = ''
  installSuccess.value = false
  progress.value = null

  try {
    // Gracefully stop the active live polling session before USB or BLE exclusive flashing.
    if (action.kind !== 'wifi-app' && connected.value) {
      await disconnect()
    }

    if (action.kind === 'wifi-app') {
      const version = await installSdkAppWifi({
        source: selectedSource.value,
        sdkTag: revision.tag,
        packageSha256: revision.packageSha256,
        wifiIp: targetWifiIp,
      })
      installSuccess.value = true
      installMessage.value = copy.value.updates.committed(version)
      toast.success(installMessage.value)
    } else if (action.kind === 'ble-app') {
      const version = await installSdkAppBle({
        source: selectedSource.value,
        sdkTag: revision.tag,
        packageSha256: revision.packageSha256,
        bleId: targetBleId,
      })
      installSuccess.value = true
      installMessage.value = copy.value.updates.committed(version)
      toast.success(installMessage.value)
    } else if (action.kind === 'ble-iap-runtime') {
      const result = await installSdkRuntimeBleIap({
        source: selectedSource.value,
        sdkTag: revision.tag,
        runtimeSha256: revision.runtimeSha256,
        bleIapId: targetBleId,
      })
      installSuccess.value = true
      installMessage.value = copy.value.updates.bleIapRuntimeCommitted(result.runtimeVersion, result.appValid && result.appRunning)
      toast.success(installMessage.value)
    } else if (action.kind === 'ble-both') {
      const runtimeRes = await installSdkRuntimeBleIap({
        source: selectedSource.value,
        sdkTag: revision.tag,
        runtimeSha256: revision.runtimeSha256,
        bleIapId: targetBleId,
      })
      const bleRuntimeId = targetBleId.replace(/^ble(?:-iap)?:/, 'ble:')
      const appVersion = await installSdkAppBle({
        source: selectedSource.value,
        sdkTag: revision.tag,
        packageSha256: revision.packageSha256,
        bleId: bleRuntimeId,
      })
      installSuccess.value = true
      installMessage.value = copy.value.updates.bleBothCommitted(
        runtimeRes.runtimeVersion,
        appVersion,
      )
      toast.success(installMessage.value)
    } else if (action.kind === 'usb-runtime') {
      const result = await installSdkRuntimeUsb({
        source: selectedSource.value,
        sdkTag: revision.tag,
        runtimeSha256: revision.runtimeSha256,
        usbPath: targetUsbPath,
      })
      selectedUsbPath.value = result.usbPath
      installSuccess.value = true
      installMessage.value = copy.value.updates.runtimeCommitted(result.runtimeVersion)
      toast.success(installMessage.value)
      void refreshUsb()
    } else if (action.kind === 'usb-app') {
      const version = await installSdkAppUsb({
        source: selectedSource.value,
        sdkTag: revision.tag,
        packageSha256: revision.packageSha256,
        usbPath: targetUsbPath,
      })
      installSuccess.value = true
      installMessage.value = copy.value.updates.committed(version)
      toast.success(installMessage.value)
      void refreshUsb()
    } else if (action.kind === 'usb-both') {
      const runtimeRes = await installSdkRuntimeUsb({
        source: selectedSource.value,
        sdkTag: revision.tag,
        runtimeSha256: revision.runtimeSha256,
        usbPath: targetUsbPath,
      })
      selectedUsbPath.value = runtimeRes.usbPath
      const appVersion = await installSdkAppUsb({
        source: selectedSource.value,
        sdkTag: revision.tag,
        packageSha256: revision.packageSha256,
        usbPath: runtimeRes.usbPath,
      })
      installSuccess.value = true
      installMessage.value = copy.value.updates.bothCommitted(
        runtimeRes.runtimeVersion,
        appVersion,
      )
      toast.success(installMessage.value)
      void refreshUsb()
    }
  } catch (cause) {
    installMessage.value = String(cause)
    toast.error(installMessage.value)
  } finally {
    installing.value = false
    progress.value = null
  }
}

onMounted(async () => {
  activeMounted = true
  const progressStop = await onFirmwareUpdateProgress((event) => {
    progress.value = event
  })
  if (!activeMounted) {
    progressStop()
    return
  }
  unlistenProgress = progressStop

  const dropStop = await onNativeFileDrop((event) => {
    if (event.type === 'enter' || event.type === 'over') {
      dragActive.value = true
    } else if (event.type === 'leave') {
      dragActive.value = false
    } else if (event.type === 'drop') {
      dragActive.value = false
      void handleNativeDropPaths(event.paths)
    }
  })
  if (!activeMounted) {
    dropStop()
    return
  }
  unlistenDrop = dropStop

  if (!connected.value) {
    void refreshUsb()
  }
  const existing = await getLocalSdkPackage().catch(() => null)
  if (existing) {
    localPackage.value = existing
    selectedSource.value = 'Local'
  }
  void checkCos()
})

onActivated(() => {
  void checkCos()
})

onUnmounted(() => {
  activeMounted = false
  unlistenProgress?.()
  unlistenProgress = null
  unlistenDrop?.()
  unlistenDrop = null
})
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.updates }}</h1>
        <p>{{ copy.viewDescriptions.updates }}</p>
      </div>
      <button
        type="button"
        class="btn btn-primary"
        :disabled="checking || installing"
        @click="check"
      >
        <RefreshCw :size="14" :class="{ spin: checking }" aria-hidden="true" />
        {{ checking ? copy.updates.checking : copy.updates.checkBtn }}
      </button>
    </div>

    <div v-if="checkError" class="banner banner-danger" role="alert">{{ checkError }}</div>

    <!-- Connected Instrument Firmware Update Reminder -->
    <div v-if="firmwareReminder" class="banner banner-warning" role="status">
      <strong>{{ copy.updates.firmwareReminder.bannerTitle(firmwareReminder.tag) }}</strong>
      —
      {{
        copy.updates.firmwareReminder.bannerDetail(
          firmwareReminder.currentRuntime,
          firmwareReminder.currentApp,
          firmwareReminder.runtimeVersion,
          firmwareReminder.appVersion,
        )
      }}
    </div>

    <!-- Primary COS Firmware Source (auto-checked on enter) -->
    <section class="panel" aria-live="polite">
      <header class="panel-header">
        <div class="panel-title">
          <DownloadCloud :size="15" aria-hidden="true" />
          <h2>{{ sourceDisplayName(cosSource.name) }}</h2>
          <span class="badge badge-accent">{{ copy.updates.primaryBadge }}</span>
          <span
            v-if="sourceStatus(cosSource.name)?.release"
            class="badge badge-success mono"
          >
            {{ sourceStatus(cosSource.name)?.release?.tag }}
          </span>
          <span
            v-if="(sourceStatus(cosSource.name)?.release?.layouts?.length ?? 0) > 1"
            class="badge badge-accent mono"
          >
            legacy + ble-v2
          </span>
        </div>
        <a
          :href="cosSource.url"
          @click="openReleasePage($event, cosSource.name)"
          target="_blank"
          rel="noopener noreferrer"
          class="btn btn-xs btn-ghost"
        >
          {{ copy.updates.openIndex }}
          <ExternalLink :size="12" aria-hidden="true" />
        </a>
      </header>

      <div class="panel-body">
        <dl v-if="sourceStatus(cosSource.name)?.release" class="kv-list">
          <div class="kv-row">
            <dt>{{ copy.updates.runtimeVer }}</dt>
            <dd>{{ sourceStatus(cosSource.name)?.release?.runtimeVersion }}</dd>
          </div>
          <div class="kv-row">
            <dt>{{ copy.updates.appVer }}</dt>
            <dd>v{{ sourceStatus(cosSource.name)?.release?.appVersion }}</dd>
          </div>
          <div class="kv-row">
            <dt>{{ copy.updates.minApi }}</dt>
            <dd>{{ sourceStatus(cosSource.name)?.release?.minRuntimeApi }}</dd>
          </div>
          <div class="kv-row">
            <dt>{{ copy.updates.bootProfile }}</dt>
            <dd class="mono">
              <template v-if="(sourceStatus(cosSource.name)?.release?.layouts?.length ?? 0) > 1">
                {{ sourceStatus(cosSource.name)?.release?.layouts?.map(item => `${item.layout}: ${item.bootProfileId}`).join(' · ') }}
              </template>
              <template v-else>
                {{ sourceStatus(cosSource.name)?.release?.bootProfileId }}
              </template>
            </dd>
          </div>
          <div class="kv-row">
            <dt>{{ copy.updates.pkgSize }}</dt>
            <dd>{{ formatNumber((sourceStatus(cosSource.name)?.release?.packageBytes ?? 0) / 1024, 1, ' KB') }}</dd>
          </div>
        </dl>
        <p v-else-if="checkingCosFirmware || checking" class="panel-subtitle">
          {{ copy.updates.checkingCos }}
        </p>
        <p v-else-if="sourceStatus(cosSource.name)" class="panel-subtitle">
          {{ describeError(sourceStatus(cosSource.name)?.error ?? null) }}
        </p>
        <p v-else class="panel-subtitle">
          {{ copy.updates.checkingCos }}
        </p>
      </div>
    </section>

    <!-- Fallback Mirror Cards (Gitee & GitHub) -->
    <div class="split-equal" aria-live="polite">
      <section v-for="source in mirrorSources" :key="source.name" class="panel">
        <header class="panel-header">
          <div class="panel-title">
            <DownloadCloud :size="15" aria-hidden="true" />
            <h2>{{ source.name }}</h2>
            <span
              v-if="sourceStatus(source.name)?.release"
              class="badge badge-success mono"
            >
              {{ sourceStatus(source.name)?.release?.tag }}
            </span>
            <span
              v-if="(sourceStatus(source.name)?.release?.layouts?.length ?? 0) > 1"
              class="badge badge-accent mono"
            >
              legacy + ble-v2
            </span>
          </div>
          <a
            :href="source.url"
            @click="openReleasePage($event, source.name)"
            target="_blank"
            rel="noopener noreferrer"
            class="btn btn-xs btn-ghost"
          >
            {{ copy.updates.openReleases }}
            <ExternalLink :size="12" aria-hidden="true" />
          </a>
        </header>

        <div class="panel-body">
          <dl v-if="sourceStatus(source.name)?.release" class="kv-list">
            <div class="kv-row">
              <dt>{{ copy.updates.runtimeVer }}</dt>
              <dd>{{ sourceStatus(source.name)?.release?.runtimeVersion }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.updates.appVer }}</dt>
              <dd>v{{ sourceStatus(source.name)?.release?.appVersion }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.updates.minApi }}</dt>
              <dd>{{ sourceStatus(source.name)?.release?.minRuntimeApi }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.updates.bootProfile }}</dt>
              <dd class="mono">
                <template v-if="(sourceStatus(source.name)?.release?.layouts?.length ?? 0) > 1">
                  {{ sourceStatus(source.name)?.release?.layouts?.map(item => `${item.layout}: ${item.bootProfileId}`).join(' · ') }}
                </template>
                <template v-else>
                  {{ sourceStatus(source.name)?.release?.bootProfileId }}
                </template>
              </dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.updates.pkgSize }}</dt>
              <dd>{{ formatNumber((sourceStatus(source.name)?.release?.packageBytes ?? 0) / 1024, 1, ' KB') }}</dd>
            </div>
          </dl>
          <p v-else-if="sourceStatus(source.name)" class="panel-subtitle">
            {{ describeError(sourceStatus(source.name)?.error ?? null) }}
          </p>
          <p v-else class="panel-subtitle">
            {{ copy.updates.notChecked }}
          </p>
        </div>
      </section>
    </div>

    <!-- Offline Full Release Package -->
    <section class="panel">
      <header class="panel-header">
        <div class="panel-title-group">
          <div class="panel-title">
            <Package :size="15" aria-hidden="true" />
            <h2>{{ copy.updates.offlineTitle }}</h2>
            <span v-if="localPackage" class="badge badge-success">
              {{ copy.updates.detectedBadge }}
            </span>
          </div>
          <p class="panel-subtitle">{{ copy.updates.offlineSub }}</p>
        </div>
        <div class="panel-actions">
          <button
            type="button"
            class="btn btn-sm"
            :disabled="installing"
            @click="downloadFullPackage('Gitee')"
          >
            <DownloadCloud :size="13" aria-hidden="true" />
            {{ copy.updates.downloadFromGitee }}
            <ExternalLink :size="11" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="btn btn-sm"
            :disabled="installing"
            @click="downloadFullPackage('GitHub')"
          >
            <DownloadCloud :size="13" aria-hidden="true" />
            {{ copy.updates.downloadFromGitHub }}
            <ExternalLink :size="11" aria-hidden="true" />
          </button>
        </div>
      </header>

      <div class="panel-body view-stack">
        <input
          ref="archiveInput"
          type="file"
          class="sr-only"
          accept=".zip,.tar.gz,.tgz,.tar"
          @change="onArchiveSelected"
        />
        <input
          ref="folderInput"
          type="file"
          class="sr-only"
          webkitdirectory
          multiple
          @change="onFolderSelected"
        />

        <div
          class="upload-dropzone"
          :class="{ active: dragActive, compact: Boolean(localPackage), busy: importingLocal }"
          @dragenter.prevent="dragActive = true"
          @dragover.prevent="dragActive = true"
          @dragleave.self="dragActive = false"
          @drop.prevent="onPackageDrop"
        >
          <div class="dropzone-copy">
            <Upload :size="18" class="dropzone-icon" aria-hidden="true" />
            <div class="dropzone-text">
              <strong>{{ importingLocal ? copy.updates.importing : copy.updates.dropTitle }}</strong>
              <p class="panel-subtitle">{{ copy.updates.dropHint }}</p>
            </div>
          </div>
          <div class="dropzone-actions">
            <button
              type="button"
              class="btn btn-primary btn-sm"
              :disabled="importingLocal || installing"
              @click="triggerArchivePicker"
            >
              <Upload :size="13" aria-hidden="true" />
              {{ localPackage ? copy.updates.replaceArchiveBtn : copy.updates.uploadArchiveBtn }}
            </button>
            <button
              type="button"
              class="btn btn-sm"
              :disabled="importingLocal || installing"
              @click="triggerFolderPicker"
            >
              <FolderOpen :size="13" aria-hidden="true" />
              {{ copy.updates.uploadFolderBtn }}
            </button>
            <button
              v-if="localPackage"
              type="button"
              class="btn btn-sm btn-ghost"
              :disabled="importingLocal || installing"
              @click="removeLocalPackage"
            >
              <Trash2 :size="13" aria-hidden="true" />
              {{ copy.updates.clearLocalBtn }}
            </button>
          </div>
        </div>

        <div v-if="localError" class="banner banner-danger" role="alert">
          {{ localError }}
        </div>

        <div v-if="localPackage" class="detected-card" aria-live="polite">
          <div class="detected-checks">
            <span class="badge badge-accent mono">{{ localPackage.release.tag }}</span>
            <span
              class="badge"
              :class="localPackage.hasRuntimeBinary ? 'badge-success' : 'badge-warning'"
            >
              <CheckCircle2 v-if="localPackage.hasRuntimeBinary" :size="12" aria-hidden="true" />
              {{ localPackage.hasRuntimeBinary ? copy.updates.checks.runtimeOk : copy.updates.checks.runtimeMissing }}
            </span>
            <span
              class="badge"
              :class="localPackage.hasAppBinary ? 'badge-success' : 'badge-warning'"
            >
              <CheckCircle2 v-if="localPackage.hasAppBinary" :size="12" aria-hidden="true" />
              {{ localPackage.hasAppBinary ? copy.updates.checks.appOk : copy.updates.checks.appMissing }}
            </span>
            <span v-if="localPackage.variants.length > 1" class="badge badge-accent">
              <CheckCircle2 :size="12" aria-hidden="true" />
              {{ copy.updates.checks.dualLayoutOk }}
            </span>
            <span v-if="localPackage.checksumsVerified" class="badge badge-success">
              <CheckCircle2 :size="12" aria-hidden="true" />
              {{ copy.updates.checks.sumsOk }}
            </span>
          </div>

          <dl class="kv-list detected-grid">
            <div class="kv-row">
              <dt>{{ copy.updates.detectedFile }}</dt>
              <dd class="mono">{{ localPackage.fileName }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.updates.detectedFormat }}</dt>
              <dd>{{ copy.updates.formats[localPackage.archiveFormat] }} · <span class="mono">{{ localPackage.detectedRoot }}</span></dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.updates.runtimeVer }}</dt>
              <dd class="mono">
                {{ localPackage.release.runtimeVersion }}
                <template v-if="localPackage.runtimeBytes != null">
                  ({{ formatNumber(localPackage.runtimeBytes / 1024, 1, ' KB') }})
                </template>
              </dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.updates.appVer }}</dt>
              <dd class="mono">
                v{{ localPackage.release.appVersion }}
                ({{ formatNumber(localPackage.release.packageBytes / 1024, 1, ' KB') }})
              </dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.updates.minApi }}</dt>
              <dd class="mono">{{ localPackage.release.minRuntimeApi }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.updates.bootProfile }}</dt>
              <dd class="mono">
                <template v-if="localPackage.variants.length > 1">
                  {{ localPackage.variants.map(v => `${v.layout}: ${v.release.bootProfileId}`).join(' · ') }}
                </template>
                <template v-else>
                  {{ localPackage.release.bootProfileId }}
                </template>
              </dd>
            </div>
          </dl>

          <div
            v-if="localCompatibility"
            class="banner"
            :class="`banner-${localCompatibility.tone}`"
            role="status"
          >
            {{ localCompatibility.message }}
          </div>
        </div>
      </div>
    </section>

    <!-- Unified Firmware Installer -->
    <section class="panel">
      <header class="panel-header">
        <div class="panel-title-group">
          <h2 class="panel-title">{{ copy.updates.installTitle }}</h2>
          <p class="panel-subtitle">{{ copy.updates.installSub }}</p>
        </div>
      </header>

      <div class="panel-body view-stack">
        <!-- Source & Transport selector -->
        <div class="install-toolbar">
          <label class="field source-field">
            <span class="field-label">{{ copy.updates.sourceLabel }}</span>
            <select v-model="selectedSource" class="select" :disabled="installing">
              <option v-if="localPackage" value="Local">
                {{ copy.updates.localSourceOption(localPackage.release.tag) }}
              </option>
              <option v-for="source in sources" :key="source.name" :value="source.name">
                {{ source.name === 'COS' ? copy.updates.cosSourceOption : source.name }}
              </option>
            </select>
          </label>

          <div class="field transport-field">
            <span class="field-label">{{ copy.updates.transportLabel }}</span>
            <div class="segmented transport-tabs" role="tablist" :aria-label="copy.updates.transportLabel">
              <button
                type="button"
                role="tab"
                :aria-selected="transport === 'usb'"
                :aria-pressed="transport === 'usb'"
                :disabled="installing || (connectedTransport !== null && connectedTransport !== 'usb')"
                @click="transport = 'usb'"
              >
                <Usb :size="14" aria-hidden="true" />
                <span>{{ copy.updates.transports.usb }}</span>
              </button>
              <button
                type="button"
                role="tab"
                :aria-selected="transport === 'wifi'"
                :aria-pressed="transport === 'wifi'"
                :disabled="installing || (connectedTransport !== null && connectedTransport !== 'wifi')"
                @click="transport = 'wifi'"
              >
                <Wifi :size="14" aria-hidden="true" />
                <span>{{ copy.updates.transports.wifi }}</span>
              </button>
              <button
                type="button"
                role="tab"
                :aria-selected="transport === 'ble'"
                :aria-pressed="transport === 'ble'"
                :disabled="installing || (connectedTransport !== null && connectedTransport !== 'ble')"
                @click="transport = 'ble'"
              >
                <Bluetooth :size="14" aria-hidden="true" />
                <span>{{ copy.updates.transports.ble }}</span>
              </button>
            </div>
          </div>
        </div>

        <p v-if="connectedTransport && instrument" class="connected-lock-hint">
          <Lock :size="13" aria-hidden="true" />
          <span>{{ copy.updates.connectedLockHint(instrument.transport) }}</span>
        </p>

        <!-- Connected instrument card (no scanning or manual selection needed) -->
        <div v-if="connectedTransport && instrument" class="transport-panel">
          <div class="connected-target-card">
            <div class="connected-target-head">
              <strong>{{ copy.updates.connectedTargetTitle }}</strong>
              <span class="badge badge-success">{{ instrument.transport }}</span>
              <span
                v-if="connectedFwInfo && connectedFwInfo.layout !== 'unknown'"
                class="badge badge-accent mono"
              >
                {{ copy.updates.layoutLabel }}: {{ connectedFwInfo.layout }}
              </span>
              <span v-else-if="inspectingConnected" class="muted-meta">
                {{ copy.updates.inspectingTarget }}
              </span>
            </div>

            <div class="target-summary">
              <span><strong>{{ instrument.model }}</strong></span>
              <span v-if="instrument.serialNumber" class="mono">{{ instrument.serialNumber }}</span>
              <span v-if="connectedTransport === 'usb' && activeUsbPath" class="mono muted-meta">
                {{ activeUsbPath }}
              </span>
              <span v-else-if="connectedTransport === 'wifi' && activeWifiIp" class="mono muted-meta">
                {{ activeWifiIp }}
              </span>
              <span v-else-if="connectedTransport === 'ble' && activeBleId" class="mono muted-meta">
                {{ activeBleId.replace(/^ble:/, '') }}
              </span>
              <span v-if="activeTargetInfo?.version" class="mono">
                Runtime: <strong>{{ activeTargetInfo.version }}</strong>
              </span>
              <span v-if="activeTargetInfo && activeTargetInfo.mode === 'runtime'" class="mono">
                App:
                <strong>
                  {{ activeTargetInfo.appValid && activeTargetInfo.appVersion != null ? `v${activeTargetInfo.appVersion}` : '—' }}
                </strong>
              </span>
              <span v-if="activeTargetInfo?.bootProfileId != null" class="mono muted-meta">
                boot_profile={{ activeTargetInfo.bootProfileId }}
              </span>
            </div>
          </div>

          <p v-if="connectedTransport === 'usb'" class="panel-subtitle">{{ copy.updates.usbInUseHint }}</p>
          <p v-else-if="connectedTransport === 'ble'" class="panel-subtitle">{{ copy.updates.bleDisconnectHint }}</p>
        </div>

        <!-- Unconnected fallback: USB recovery / direct port -->
        <div v-else-if="transport === 'usb'" class="transport-panel">
          <div class="install-form">
            <label class="field target-field">
              <span class="field-label">{{ copy.updates.usbPortLabel }}</span>
              <select
                v-model="selectedUsbPath"
                class="select mono"
                :disabled="installing || scanningUsb || !usbTargets.length"
              >
                <option v-if="!usbTargets.length" value="">
                  {{ copy.updates.noUsbTargets }}
                </option>
                <option v-for="target in usbTargets" :key="target.path" :value="target.path">
                  {{ target.path }} · {{ target.mode === 'iap' ? copy.updates.usbModeIap : copy.updates.usbModeRuntime }}
                  <template v-if="target.deviceSerial"> · {{ target.deviceSerial }}</template>
                  <template v-if="target.version"> · {{ target.version }}</template>
                </option>
              </select>
            </label>

            <button
              type="button"
              class="btn"
              :disabled="installing || scanningUsb"
              @click="refreshUsb"
            >
              <RefreshCw :size="14" :class="{ spin: scanningUsb }" aria-hidden="true" />
              {{ scanningUsb ? copy.updates.scanningUsb : copy.updates.refreshUsb }}
            </button>
          </div>

          <div v-if="selectedUsbTarget" class="target-summary">
            <span
              class="badge"
              :class="selectedUsbTarget.mode === 'iap' ? 'badge-warning' : 'badge-success'"
            >
              {{ selectedUsbTarget.mode === 'iap' ? copy.updates.usbModeIap : copy.updates.usbModeRuntime }}
            </span>
            <span
              v-if="selectedUsbTarget.layout !== 'unknown'"
              class="badge badge-accent mono"
            >
              {{ selectedUsbTarget.layout }}
            </span>
            <span v-if="selectedUsbTarget.version" class="mono">
              Runtime: <strong>{{ selectedUsbTarget.version }}</strong>
            </span>
            <span v-if="selectedUsbTarget.mode === 'runtime'" class="mono">
              App:
              <strong>
                {{ selectedUsbTarget.appValid && selectedUsbTarget.appVersion != null ? `v${selectedUsbTarget.appVersion}` : '—' }}
              </strong>
            </span>
            <span v-if="selectedUsbTarget.bootProfileId != null" class="mono muted-meta">
              boot_profile={{ selectedUsbTarget.bootProfileId }}
            </span>
          </div>

          <div
            v-if="iapProtectionBlocked && selectedUsbTarget"
            class="banner banner-danger"
            role="alert"
          >
            {{
              copy.updates.usbIapBlocked(
                selectedUsbTarget.iapProtectionError ?? 0,
                `0x${(selectedUsbTarget.iapProtectionStatus ?? 0).toString(16).padStart(4, '0')}`,
              )
            }}
          </div>
          <div
            v-else-if="selectedUsbTarget?.mode === 'iap' && selectedUsbTarget.iapProtectionPending"
            class="banner banner-warning"
            role="status"
          >
            {{ copy.updates.usbIapPending }}
          </div>
          <div
            v-else-if="selectedUsbTarget?.mode === 'iap' && selectedUsbTarget.iapProtectionReady"
            class="banner banner-success"
            role="status"
          >
            {{ copy.updates.usbIapReady(selectedUsbTarget.layout) }}
          </div>
        </div>

        <!-- Unconnected fallback: Wi-Fi direct IP -->
        <div v-else-if="transport === 'wifi'" class="transport-panel">
          <div class="install-form">
            <label class="field ip-field">
              <span class="field-label">{{ copy.updates.ipLabel }}</span>
              <input v-model="wifiIp" required class="input mono" :disabled="installing" />
            </label>
          </div>
        </div>

        <!-- Unconnected fallback: Unified BLE target (Runtime or IAP recovery) -->
        <div v-else class="transport-panel">
          <div class="install-form">
            <label class="field target-field">
              <span class="field-label">{{ copy.updates.bleTargetLabel }}</span>
              <select
                v-model="selectedBleId"
                class="select"
                :disabled="installing || scanningBle || !bleTargets.length"
              >
                <option v-if="!bleTargets.length" value="">
                  {{ copy.updates.noBleTargets }}
                </option>
                <option v-for="device in bleTargets" :key="device.id" :value="device.id">
                  {{ device.name }} · {{ device.mode === 'iap' ? copy.updates.usbModeIap : copy.updates.usbModeRuntime }} ({{ device.id.replace(/^ble(?:-iap)?:/, '') }})
                </option>
              </select>
            </label>

            <button
              type="button"
              class="btn"
              :disabled="installing || scanningBle"
              @click="refreshBle"
            >
              <RefreshCw :size="14" :class="{ spin: scanningBle }" aria-hidden="true" />
              {{ scanningBle ? copy.updates.scanningBle : copy.updates.refreshBle }}
            </button>
          </div>
        </div>

        <!-- Unified Paired Update Plan & Single Action -->
        <div class="unified-action-block">
          <div v-if="updatePlan.blockedReason" class="banner banner-danger" role="alert">
            {{ updatePlan.blockedReason }}
          </div>
          <div v-else-if="updatePlan.warning" class="banner banner-warning" role="status">
            {{ updatePlan.warning }}
          </div>

          <div class="action-row unified-action-row">
            <button
              type="button"
              class="btn btn-primary"
              :disabled="installing || checking || !updatePlan.action"
              @click="requestUnifiedInstall"
            >
              <Layers :size="14" aria-hidden="true" />
              {{ installing ? copy.updates.installing : copy.updates.installUnifiedBtn }}
            </button>
            <span v-if="updatePlan.summary" class="plan-summary">
              <strong>{{ copy.updates.planLabel }}：</strong>{{ updatePlan.summary }}
            </span>
          </div>

          <p v-if="transport === 'usb'" class="panel-subtitle">{{ copy.updates.usbNote }}</p>
          <p v-else-if="transport === 'ble'" class="panel-subtitle">{{ copy.updates.bleNote }}</p>
        </div>

        <!-- Live Update Progress -->
        <div v-if="installing && progress" class="progress-card" role="status" aria-live="polite">
          <div class="progress-head">
            <span class="progress-label">
              <strong>{{ progress.transport }} · {{ copy.updates.targetNames[progress.target] }}</strong>
              <span>{{ copy.updates.stages[progress.stage] }}</span>
            </span>
            <span v-if="progressPercent !== null" class="mono progress-meta">
              {{ progressPercent }}%
              ({{ formatFixed(progress.sentBytes / 1024, 1) }} / {{ formatFixed(progress.totalBytes / 1024, 1) }} KB)
            </span>
          </div>
          <div class="progress-track">
            <div
              class="progress-fill"
              :class="{ indeterminate: progressPercent === null }"
              :style="progressPercent !== null ? { width: `${progressPercent}%` } : undefined"
            ></div>
          </div>
        </div>

        <div
          v-if="installMessage"
          class="banner"
          :class="installSuccess ? 'banner-success' : 'banner-danger'"
          role="status"
        >
          {{ installMessage }}
        </div>
      </div>
    </section>

    <ConfirmDialog
      :open="Boolean(pendingAction && activeRelease)"
      :title="confirmDialogTitle"
      :body="confirmDialogBody"
      @cancel="pendingAction = null"
      @confirm="performInstall"
    />
  </div>
</template>

<style scoped>
.upload-dropzone {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 14px;
  padding: 16px 18px;
  border-radius: var(--radius-md);
  border: 1.5px dashed var(--border-default);
  background: var(--bg-well);
  transition: border-color 0.14s ease, background-color 0.14s ease;
}

.upload-dropzone.compact {
  padding: 12px 16px;
}

.upload-dropzone.active {
  border-color: var(--accent);
  background: var(--accent-soft);
}

.upload-dropzone.busy {
  opacity: 0.72;
}

.dropzone-copy {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  flex: 1 1 320px;
  min-width: 220px;
}

.dropzone-icon {
  flex: none;
  margin-top: 2px;
  color: var(--accent);
}

.dropzone-text {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.dropzone-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}

.detected-card {
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 14px 16px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
}

.detected-checks {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}

.detected-checks .badge {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}

.detected-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
  gap: 0 24px;
}

.detected-grid .kv-row {
  padding: 8px 0;
  border-bottom: 1px solid var(--border-subtle);
}

.install-toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 14px;
}

.source-field {
  min-width: 190px;
}

.transport-field {
  flex: 1 1 320px;
}

.transport-tabs {
  display: inline-flex;
  flex-wrap: wrap;
}

.transport-tabs button {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.transport-panel {
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding-top: 4px;
  border-top: 1px solid var(--border-subtle);
}

.install-form {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 12px;
}

.target-field {
  flex: 1 1 320px;
  min-width: 240px;
}

.ip-field {
  min-width: 190px;
}

.target-summary {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px 14px;
  font-size: 12.5px;
  color: var(--text-secondary);
}

.muted-meta {
  color: var(--text-muted);
}

.action-row {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
}

.progress-card {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 12px 14px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
}

.progress-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 12.5px;
}

.progress-label {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  color: var(--text-primary);
}

.progress-meta {
  font-size: 12px;
  color: var(--text-secondary);
}

.progress-track {
  height: 7px;
  border-radius: var(--radius-pill);
  background: var(--bg-well);
  border: 1px solid var(--border-subtle);
  overflow: hidden;
}

.progress-fill {
  height: 100%;
  border-radius: var(--radius-pill);
  background: var(--accent);
  transition: width 0.14s ease;
}

.progress-fill.indeterminate {
  width: 35%;
  animation: progress-slide 1.2s ease-in-out infinite;
}

.connected-lock-hint {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  margin: 0;
  font-size: 12.5px;
  color: var(--text-secondary);
}

.connected-target-card {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 12px 14px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
}

.connected-target-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  font-size: 13px;
  color: var(--text-primary);
}

.unified-action-block {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.unified-action-row {
  align-items: center;
}

.plan-summary {
  font-size: 12.5px;
  color: var(--text-secondary);
}

@keyframes progress-slide {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(300%);
  }
}
</style>
