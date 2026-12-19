<script setup lang="ts">
import {
  Bluetooth,
  Cpu,
  DownloadCloud,
  ExternalLink,
  Layers,
  RefreshCw,
  UploadCloud,
  Usb,
  Wifi,
} from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import ConfirmDialog from '../components/ConfirmDialog.vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useToast } from '../composables/useToast'
import {
  checkSdkReleases,
  installSdkAppBle,
  installSdkAppUsb,
  installSdkAppWifi,
  installSdkRuntimeUsb,
  isDesktopRuntime,
  listUsbUpdateTargets,
  onFirmwareUpdateProgress,
  openSdkReleases,
  type FirmwareUpdateProgress,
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

const { copy, formatNumber } = useI18n()
const toast = useToast()
const {
  connected,
  connectedWifiIp,
  devices,
  instrument,
  lastConnectedId,
  scanning,
  scan,
  disconnect,
} = useInstrument()

const sources = [
  { name: 'Gitee', url: 'https://gitee.com/orvyn/tinySpec/releases' },
  { name: 'GitHub', url: 'https://github.com/OrvynAI/tinySpec/releases' },
]

const results = ref<RepositoryStatus[]>([])
const checking = ref(false)
const checkError = ref('')
const selectedSource = ref(sources[0].name)

const transport = ref<UpdateTransport>(
  instrument.value?.transport === 'Wi-Fi'
    ? 'wifi'
    : instrument.value?.transport === 'BLE'
      ? 'ble'
      : 'usb',
)

const wifiIp = ref(connectedWifiIp.value ?? '192.168.4.1')
const usbTargets = ref<UsbUpdateTarget[]>([])
const scanningUsb = ref(false)
const selectedUsbPath = ref('')
const selectedBleId = ref('')

const installing = ref(false)
const installMessage = ref('')
const installSuccess = ref(false)
const progress = ref<FirmwareUpdateProgress | null>(null)
const pendingAction = ref<PendingAction | null>(null)

let unlistenProgress: (() => void) | null = null

watch(connectedWifiIp, (ip) => {
  if (ip) wifiIp.value = ip
})

const bleTargets = computed(() => {
  const list = devices.value.filter(item => item.transport === 'BLE')
  if (
    connected.value
    && instrument.value?.transport === 'BLE'
    && lastConnectedId.value.startsWith('ble:')
    && !list.some(item => item.id === lastConnectedId.value)
  ) {
    return [
      {
        id: lastConnectedId.value,
        name: instrument.value.model,
        transport: 'BLE' as const,
        serial: instrument.value.serialNumber,
      },
      ...list,
    ]
  }
  return list
})

watch(
  bleTargets,
  (list) => {
    if (!list.length) {
      selectedBleId.value = ''
      return
    }
    if (!list.some(item => item.id === selectedBleId.value)) {
      selectedBleId.value =
        (lastConnectedId.value.startsWith('ble:')
          && list.find(item => item.id === lastConnectedId.value)?.id)
        || list[0].id
    }
  },
  { immediate: true },
)

const selectedUsbTarget = computed(() =>
  usbTargets.value.find(item => item.path === selectedUsbPath.value) ?? null,
)

const selectedBleTarget = computed(() =>
  bleTargets.value.find(item => item.id === selectedBleId.value) ?? null,
)

const iapProtectionBlocked = computed(() => {
  const target = selectedUsbTarget.value
  if (!target || target.mode !== 'iap') return false
  return target.iapProtectionReady === false && target.iapProtectionPending === false
})

function sourceStatus(name: string) {
  return results.value.find(item => item.name === name)
}

function describeError(code: string | null) {
  if (code === 'missing') return copy.value.updates.errors.missing
  if (code === 'rateLimited') return copy.value.updates.errors.rateLimited
  if (code === 'metadata') return copy.value.updates.errors.metadata
  return copy.value.updates.errors.network
}

const activeRelease = computed(() => sourceStatus(selectedSource.value)?.release ?? null)

const progressPercent = computed(() => {
  const current = progress.value
  if (!current || current.totalBytes <= 0) return null
  return Math.min(100, Math.round((current.sentBytes / current.totalBytes) * 100))
})

const confirmDialogTitle = computed(() => {
  const action = pendingAction.value
  if (!action) return ''
  if (action.kind === 'usb-runtime') return copy.value.updates.confirmRuntimeTitle
  if (action.kind === 'usb-both') return copy.value.updates.confirmBothTitle
  return copy.value.updates.confirmTitle
})

const confirmDialogBody = computed(() => {
  const action = pendingAction.value
  const release = activeRelease.value
  if (!action || !release) return ''
  if (action.kind === 'usb-runtime') {
    return copy.value.updates.confirmRuntimeBody(
      release.tag,
      release.runtimeVersion,
      selectedUsbPath.value,
    )
  }
  if (action.kind === 'usb-both') {
    return copy.value.updates.confirmBothBody(
      release.tag,
      release.runtimeVersion,
      release.appVersion,
      selectedUsbPath.value,
    )
  }
  if (action.kind === 'usb-app') {
    return copy.value.updates.confirmBody(
      release.tag,
      release.appVersion,
      selectedUsbPath.value,
      'USB',
    )
  }
  if (action.kind === 'ble-app') {
    return copy.value.updates.confirmBody(
      release.tag,
      release.appVersion,
      selectedBleTarget.value?.name ?? selectedBleId.value,
      'BLE',
    )
  }
  return copy.value.updates.confirmBody(
    release.tag,
    release.appVersion,
    wifiIp.value.trim(),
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
  if (scanning.value || installing.value) return
  if (connected.value) {
    await disconnect()
  }
  await scan(false)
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

async function check() {
  if (checking.value || installing.value) return
  checking.value = true
  checkError.value = ''
  try {
    results.value = await checkSdkReleases()
  } catch {
    checkError.value = copy.value.updates.checkError
  } finally {
    checking.value = false
  }
}

function requestInstall(kind: PendingAction['kind']) {
  if (!activeRelease.value || installing.value) return
  pendingAction.value = { kind }
}

async function performInstall() {
  const action = pendingAction.value
  pendingAction.value = null
  const revision = activeRelease.value
  if (!action || !revision || installing.value) return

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
        wifiIp: wifiIp.value.trim(),
      })
      installSuccess.value = true
      installMessage.value = copy.value.updates.committed(version)
      toast.success(installMessage.value)
    } else if (action.kind === 'ble-app') {
      const version = await installSdkAppBle({
        source: selectedSource.value,
        sdkTag: revision.tag,
        packageSha256: revision.packageSha256,
        bleId: selectedBleId.value,
      })
      installSuccess.value = true
      installMessage.value = copy.value.updates.committed(version)
      toast.success(installMessage.value)
    } else if (action.kind === 'usb-runtime') {
      const result = await installSdkRuntimeUsb({
        source: selectedSource.value,
        sdkTag: revision.tag,
        runtimeSha256: revision.runtimeSha256,
        usbPath: selectedUsbPath.value,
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
        usbPath: selectedUsbPath.value,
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
        usbPath: selectedUsbPath.value,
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
  unlistenProgress = await onFirmwareUpdateProgress((event) => {
    progress.value = event
  })
  void refreshUsb()
})

onUnmounted(() => {
  unlistenProgress?.()
  unlistenProgress = null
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

    <!-- Mirror Cards -->
    <div class="split-equal" aria-live="polite">
      <section v-for="source in sources" :key="source.name" class="panel">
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
              <dd>{{ sourceStatus(source.name)?.release?.bootProfileId }}</dd>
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
            <span class="field-label">{{ copy.updates.source }}</span>
            <select v-model="selectedSource" class="select" :disabled="installing">
              <option v-for="source in sources" :key="source.name" :value="source.name">
                {{ source.name }}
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
                :disabled="installing"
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
                :disabled="installing"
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
                :disabled="installing"
                @click="transport = 'ble'"
              >
                <Bluetooth :size="14" aria-hidden="true" />
                <span>{{ copy.updates.transports.ble }}</span>
              </button>
            </div>
          </div>
        </div>

        <!-- USB Panel: Runtime + App -->
        <div v-if="transport === 'usb'" class="transport-panel">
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

          <p v-if="selectedUsbTarget?.inUseBySession" class="panel-subtitle">
            {{ copy.updates.usbInUseHint }}
          </p>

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
            {{ copy.updates.usbIapReady }}
          </div>

          <div class="action-row">
            <button
              type="button"
              class="btn btn-primary"
              :disabled="installing || checking || !activeRelease || !selectedUsbPath || iapProtectionBlocked"
              @click="requestInstall('usb-both')"
            >
              <Layers :size="14" aria-hidden="true" />
              {{ installing ? copy.updates.installing : copy.updates.installBothBtn }}
            </button>
            <button
              type="button"
              class="btn"
              :disabled="installing || checking || !activeRelease || !selectedUsbPath || iapProtectionBlocked"
              @click="requestInstall('usb-runtime')"
            >
              <Cpu :size="14" aria-hidden="true" />
              {{ copy.updates.installRuntimeBtn }}
            </button>
            <button
              type="button"
              class="btn"
              :disabled="
                installing
                  || checking
                  || !activeRelease
                  || !selectedUsbPath
                  || selectedUsbTarget?.mode !== 'runtime'
              "
              @click="requestInstall('usb-app')"
            >
              <UploadCloud :size="14" aria-hidden="true" />
              {{ copy.updates.installAppBtn }}
            </button>
          </div>

          <p class="panel-subtitle">{{ copy.updates.usbNote }}</p>
        </div>

        <!-- Wi-Fi Panel: App only -->
        <form
          v-else-if="transport === 'wifi'"
          class="transport-panel"
          @submit.prevent="requestInstall('wifi-app')"
        >
          <div class="install-form">
            <label class="field ip-field">
              <span class="field-label">{{ copy.updates.ipLabel }}</span>
              <input v-model="wifiIp" required class="input mono" :disabled="installing" />
            </label>

            <button
              type="submit"
              class="btn btn-primary"
              :disabled="installing || checking || !activeRelease || !wifiIp.trim()"
            >
              <UploadCloud :size="14" aria-hidden="true" />
              {{ installing ? copy.updates.installing : copy.updates.installBtn }}
            </button>
          </div>

          <p v-if="connectedWifiIp && wifiIp === connectedWifiIp" class="panel-subtitle">
            {{ copy.updates.autoFilledHint }} ({{ connectedWifiIp }})
          </p>
        </form>

        <!-- BLE Panel: App only -->
        <div v-else class="transport-panel">
          <div class="install-form">
            <label class="field target-field">
              <span class="field-label">{{ copy.updates.bleDeviceLabel }}</span>
              <select
                v-model="selectedBleId"
                class="select"
                :disabled="installing || scanning || !bleTargets.length"
              >
                <option v-if="!bleTargets.length" value="">
                  {{ copy.updates.noBleTargets }}
                </option>
                <option v-for="device in bleTargets" :key="device.id" :value="device.id">
                  {{ device.name }} ({{ device.id.replace(/^ble:/, '') }})
                </option>
              </select>
            </label>

            <button
              type="button"
              class="btn"
              :disabled="installing || scanning"
              @click="refreshBle"
            >
              <RefreshCw :size="14" :class="{ spin: scanning }" aria-hidden="true" />
              {{ copy.updates.refreshBle }}
            </button>

            <button
              type="button"
              class="btn btn-primary"
              :disabled="installing || checking || !activeRelease || !selectedBleId"
              @click="requestInstall('ble-app')"
            >
              <UploadCloud :size="14" aria-hidden="true" />
              {{ installing ? copy.updates.installing : copy.updates.installBtn }}
            </button>
          </div>

          <p v-if="connected" class="panel-subtitle">{{ copy.updates.bleDisconnectHint }}</p>
          <p class="panel-subtitle">{{ copy.updates.bleNote }}</p>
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
              ({{ formatNumber(progress.sentBytes / 1024, 1) }} / {{ formatNumber(progress.totalBytes / 1024, 1, ' KB') }})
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
.install-toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 14px;
}

.source-field {
  min-width: 140px;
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

@keyframes progress-slide {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(300%);
  }
}
</style>
