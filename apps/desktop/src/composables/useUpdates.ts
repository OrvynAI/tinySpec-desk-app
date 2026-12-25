import { computed, ref, watch } from 'vue'
import {
  checkAppUpdate,
  checkCosRelease,
  downloadAndInstallAppUpdate,
  inspectConnectedFirmware,
  isDesktopRuntime,
  onAppUpdateProgress,
  type AppUpdateCheckResult,
  type AppUpdateProgress,
  type ConnectedFirmwareInfo,
  type RepositoryStatus,
  type SdkRelease,
} from '../services/desktop'
import { useI18n } from './useI18n'
import { useInstrument } from './useInstrument'
import { useToast } from './useToast'

const SKIPPED_VERSION_KEY = 'xanjee.skippedAppUpdateVersion'
const AUTO_CHECK_APP_KEY = 'xanjee.autoCheckAppUpdate'
const FIRMWARE_REMINDER_KEY = 'xanjee.firmwareReminderEnabled'

export interface FirmwareUpdateReminder {
  tag: string
  runtimeVersion: string
  appVersion: number
  currentRuntime: string
  currentApp: string
  rtUpgrade: boolean
  appUpgrade: boolean
}

const appSettingsOpen = ref(false)
const autoCheckAppUpdate = ref(readBoolPref(AUTO_CHECK_APP_KEY, true))
const firmwareReminderEnabled = ref(readBoolPref(FIRMWARE_REMINDER_KEY, true))

const appUpdate = ref<AppUpdateCheckResult | null>(null)
const checkingAppUpdate = ref(false)
const appUpdateDialogOpen = ref(false)
const installingAppUpdate = ref(false)
const appUpdateProgress = ref<AppUpdateProgress | null>(null)
const appUpdateError = ref('')

const cosFirmwareStatus = ref<RepositoryStatus | null>(null)
const checkingCosFirmware = ref(false)
const connectedFirmwareInfo = ref<ConnectedFirmwareInfo | null>(null)

let initialized = false
let unlistenAppProgress: (() => void) | null = null
let inspectGen = 0
let lastToastedFirmwareKey = ''

function readBoolPref(key: string, fallback: boolean): boolean {
  try {
    const raw = window.localStorage.getItem(key)
    if (raw === 'true') return true
    if (raw === 'false') return false
    return fallback
  } catch {
    return fallback
  }
}

function writeBoolPref(key: string, value: boolean) {
  try {
    window.localStorage.setItem(key, value ? 'true' : 'false')
  } catch {
    // Ignore storage failures in restricted contexts.
  }
}

function readSkippedVersion(): string | null {
  try {
    return window.localStorage.getItem(SKIPPED_VERSION_KEY)
  } catch {
    return null
  }
}

function writeSkippedVersion(version: string) {
  try {
    window.localStorage.setItem(SKIPPED_VERSION_KEY, version)
  } catch {
    // Ignore storage failures in restricted contexts.
  }
}

function parseRuntimeRevision(version: string | null | undefined): number | null {
  if (!version) return null
  const match = /^r(\d+)$/i.exec(version.trim())
  return match ? Number(match[1]) : null
}

function evaluateFirmwareReminder(
  deviceInfo: ConnectedFirmwareInfo | null,
  release: SdkRelease | null,
): FirmwareUpdateReminder | null {
  if (!deviceInfo || !release) return null
  if (
    deviceInfo.layout !== 'unknown'
    && release.layouts
    && release.layouts.length > 0
    && !release.layouts.some(item => item.layout === deviceInfo.layout)
  ) {
    return null
  }

  const devRt = parseRuntimeRevision(deviceInfo.runtimeVersion)
  const candRt = parseRuntimeRevision(release.runtimeVersion)
  const devApp = deviceInfo.appValid && deviceInfo.appVersion != null ? deviceInfo.appVersion : null
  const candApp = release.appVersion

  // Never recommend a downgrade on either Runtime or App.
  if (devRt != null && candRt != null && candRt < devRt) return null
  if (devApp != null && candApp < devApp) return null

  const rtUpgrade = devRt != null && candRt != null && candRt > devRt
  const appUpgrade = (devApp != null && candApp > devApp) || (!deviceInfo.appValid && deviceInfo.mode === 'runtime')
  if (!rtUpgrade && !appUpgrade) return null

  return {
    tag: release.tag,
    runtimeVersion: release.runtimeVersion,
    appVersion: release.appVersion,
    currentRuntime: deviceInfo.runtimeVersion ?? '—',
    currentApp: devApp != null ? `v${devApp}` : '—',
    rtUpgrade,
    appUpgrade,
  }
}

export function useUpdates() {
  const { copy } = useI18n()
  const toast = useToast()
  const { connected, lastConnectedId } = useInstrument()

  const firmwareReminder = computed<FirmwareUpdateReminder | null>(() => {
    if (!connected.value || !firmwareReminderEnabled.value) return null
    return evaluateFirmwareReminder(
      connectedFirmwareInfo.value,
      cosFirmwareStatus.value?.release ?? null,
    )
  })

  function setAutoCheckAppUpdate(enabled: boolean) {
    autoCheckAppUpdate.value = enabled
    writeBoolPref(AUTO_CHECK_APP_KEY, enabled)
  }

  function setFirmwareReminderEnabled(enabled: boolean) {
    firmwareReminderEnabled.value = enabled
    writeBoolPref(FIRMWARE_REMINDER_KEY, enabled)
  }

  async function checkAppUpdateNow(options?: { silent?: boolean }) {
    if (!isDesktopRuntime() || checkingAppUpdate.value || installingAppUpdate.value) return null
    checkingAppUpdate.value = true
    appUpdateError.value = ''
    try {
      const result = await checkAppUpdate()
      appUpdate.value = result
      if (result.updateAvailable && result.release) {
        const skipped = readSkippedVersion()
        if (!options?.silent || skipped !== result.release.version) {
          appUpdateDialogOpen.value = true
        }
      } else if (!options?.silent) {
        toast.success(copy.value.updates.appUpdate.upToDate)
      }
      return result
    } catch {
      if (!options?.silent) {
        appUpdateError.value = copy.value.updates.appUpdate.checkFailed
        toast.error(appUpdateError.value)
      }
      return null
    } finally {
      checkingAppUpdate.value = false
    }
  }

  async function acceptAndInstallAppUpdate() {
    const release = appUpdate.value?.release
    if (!isDesktopRuntime() || !release || installingAppUpdate.value) return
    installingAppUpdate.value = true
    appUpdateError.value = ''
    appUpdateProgress.value = {
      stage: 'downloading',
      downloadedBytes: 0,
      totalBytes: release.size ?? 0,
    }
    try {
      const result = await downloadAndInstallAppUpdate({
        version: release.version,
        url: release.url,
        sha256: release.sha256,
        size: release.size,
        filename: release.filename,
      })
      if (result.mode === 'autoRestarting') {
        toast.success(copy.value.updates.appUpdate.restartingToast(release.version))
      } else {
        toast.info(copy.value.updates.appUpdate.openedInstallerToast(release.version))
        appUpdateDialogOpen.value = false
      }
    } catch (cause) {
      appUpdateError.value = String(cause)
      toast.error(appUpdateError.value)
    } finally {
      installingAppUpdate.value = false
    }
  }

  function dismissAppUpdate(skipVersion = false) {
    if (installingAppUpdate.value) return
    if (skipVersion && appUpdate.value?.release?.version) {
      writeSkippedVersion(appUpdate.value.release.version)
    }
    appUpdateDialogOpen.value = false
  }

  function openAppUpdateDialog() {
    if (appUpdate.value?.updateAvailable && appUpdate.value.release) {
      appUpdateError.value = ''
      appUpdateDialogOpen.value = true
    }
  }

  async function checkCosFirmwareNow() {
    if (!isDesktopRuntime() || checkingCosFirmware.value) return cosFirmwareStatus.value
    checkingCosFirmware.value = true
    try {
      const status = await checkCosRelease()
      cosFirmwareStatus.value = status
      return status
    } catch {
      const fallback: RepositoryStatus = { name: 'COS', release: null, error: 'network' }
      cosFirmwareStatus.value = fallback
      return fallback
    } finally {
      checkingCosFirmware.value = false
    }
  }

  async function refreshConnectedFirmwareForReminder() {
    const gen = ++inspectGen
    if (!connected.value || !isDesktopRuntime()) {
      connectedFirmwareInfo.value = null
      return
    }
    try {
      const info = await inspectConnectedFirmware()
      if (gen === inspectGen) {
        connectedFirmwareInfo.value = info
      }
    } catch {
      if (gen === inspectGen) {
        connectedFirmwareInfo.value = null
      }
    }
  }

  function startUpdateMonitoring() {
    if (initialized) return
    initialized = true

    if (isDesktopRuntime()) {
      void onAppUpdateProgress((progress) => {
        appUpdateProgress.value = progress
      }).then((stop) => {
        unlistenAppProgress = stop
      })

      // Automatically check software update (COS priority) when enabled, and COS firmware on startup.
      if (autoCheckAppUpdate.value) {
        void checkAppUpdateNow({ silent: true })
      }
      void checkCosFirmwareNow()
    }

    watch(
      [connected, lastConnectedId],
      ([isConnected]) => {
        if (isConnected) {
          void refreshConnectedFirmwareForReminder()
          if (!cosFirmwareStatus.value) {
            void checkCosFirmwareNow()
          }
        } else {
          inspectGen++
          connectedFirmwareInfo.value = null
        }
      },
      { immediate: true },
    )

    watch(
      [firmwareReminder, lastConnectedId],
      ([reminder, deviceId]) => {
        if (!reminder || !deviceId) return
        const key = `${deviceId}::${reminder.tag}`
        if (key === lastToastedFirmwareKey) return
        lastToastedFirmwareKey = key
        toast.info(
          copy.value.updates.firmwareReminder.toast(
            reminder.tag,
            reminder.runtimeVersion,
            reminder.appVersion,
          ),
        )
      },
    )
  }

  function stopUpdateMonitoring() {
    unlistenAppProgress?.()
    unlistenAppProgress = null
  }

  return {
    appSettingsOpen,
    autoCheckAppUpdate,
    firmwareReminderEnabled,
    appUpdate,
    checkingAppUpdate,
    appUpdateDialogOpen,
    installingAppUpdate,
    appUpdateProgress,
    appUpdateError,
    cosFirmwareStatus,
    checkingCosFirmware,
    connectedFirmwareInfo,
    firmwareReminder,
    setAutoCheckAppUpdate,
    setFirmwareReminderEnabled,
    checkAppUpdateNow,
    acceptAndInstallAppUpdate,
    dismissAppUpdate,
    openAppUpdateDialog,
    checkCosFirmwareNow,
    startUpdateMonitoring,
    stopUpdateMonitoring,
  }
}
