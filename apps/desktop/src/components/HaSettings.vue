<script setup lang="ts">
import { Bluetooth, Pause, Play, RefreshCw, Wifi } from '@lucide/vue'
import { computed, onActivated, onDeactivated, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useToast } from '../composables/useToast'
import {
  readConnectionStatus,
  readMqttDiagnostics,
  readMqttStatus,
  setDevicePage,
  setMqttEnabled,
  type ConnectionStatus,
  type MqttDiagnostics,
  type MqttStatus,
} from '../services/desktop'

const props = defineProps<{
  supported: number
}>()

const PAGE_WIFI_PORTAL = 3
const PAGE_BLUETOOTH = 6

type HaState = 'unknown' | 'unconfigured' | 'publishing' | 'connecting' | 'paused' | 'setup' | 'failed'

const { copy } = useI18n()
const toast = useToast()
const { connected } = useInstrument()
let active = false
let statusTimer: ReturnType<typeof setInterval> | null = null

const supportsMqtt = computed(() => Boolean(props.supported & (1 << 9)))
const supportsConnection = computed(() => Boolean(props.supported & (1 << 10)))
const supportsStatus = computed(() => supportsConnection.value || supportsMqtt.value)

const busy = ref(false)
const resuming = ref(false)
const error = ref('')
let resumeTimer: ReturnType<typeof setTimeout> | null = null

function clearResumeTimer() {
  if (resumeTimer !== null) {
    clearTimeout(resumeTimer)
    resumeTimer = null
  }
  resuming.value = false
}

const connectionStatus = ref<ConnectionStatus | null>(null)
const mqttStatus = ref<MqttStatus | null>(null)
const mqttDiag = ref<MqttDiagnostics | null>(null)

const mqttActive = computed(() => connectionStatus.value?.mqtt ?? mqttStatus.value)
const mqttConfigured = computed(() => {
  const m = mqttActive.value
  if (!m || !m.broker) return false
  return !m.tls || m.caSaved
})

const haState = computed<HaState>(() => {
  const m = mqttActive.value
  if (!m) return 'unknown'
  if (!mqttConfigured.value) return 'unconfigured'
  if (!m.enabled) return 'paused'
  if (m.connected) return 'publishing'
  const status = connectionStatus.value
  if (status && ((status.wifi.available && (status.wifi.mode & 2) !== 0) || status.ble.ready)) {
    return 'setup'
  }
  if (resuming.value) return 'connecting'
  return 'failed'
})

const wifiConnected = computed(
  () => Boolean(connectionStatus.value?.wifi.available && connectionStatus.value.wifi.hasIp),
)

const hasTlsFailure = computed(() => {
  const d = mqttDiag.value
  if (!d) return false
  return d.tlsError !== 0 || d.tlsStack !== 0 || d.certificateVerifyFlags !== 0
})

const mqttBadgeClass = computed(() => {
  switch (haState.value) {
    case 'publishing':
      return 'badge-success'
    case 'connecting':
    case 'setup':
      return 'badge-warning'
    case 'failed':
      return 'badge-danger'
    default:
      return ''
  }
})

const mqttBadgeLabel = computed(() => {
  switch (haState.value) {
    case 'publishing':
      return copy.value.ha.publishing
    case 'connecting':
      return copy.value.ha.connecting
    case 'setup':
      return copy.value.ha.setupPaused
    case 'paused':
      return copy.value.ha.paused
    case 'failed':
      return copy.value.ha.connectFailed
    case 'unconfigured':
      return copy.value.ha.notSetUp
    default:
      return copy.value.ha.unavailable
  }
})

const failedMessage = computed(() => {
  if (hasTlsFailure.value) return copy.value.ha.publishFailedTls
  if (connectionStatus.value?.wifi.available && !connectionStatus.value.wifi.hasIp) {
    return copy.value.ha.publishFailedWifi
  }
  return copy.value.ha.publishFailedBanner
})

async function refresh() {
  if (!active || busy.value || !connected.value || !supportsStatus.value) return
  clearResumeTimer()
  busy.value = true
  error.value = ''
  try {
    if (supportsConnection.value) {
      connectionStatus.value = await readConnectionStatus()
      mqttStatus.value = connectionStatus.value.mqtt
    } else if (supportsMqtt.value) {
      connectionStatus.value = null
      mqttStatus.value = await readMqttStatus()
    }
    const m = mqttActive.value
    if (supportsMqtt.value && m && m.broker && m.enabled && !m.connected) {
      mqttDiag.value = await readMqttDiagnostics().catch(() => null)
    } else {
      mqttDiag.value = null
    }
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err)
  } finally {
    busy.value = false
  }
}

async function runAction(fn: () => Promise<void>, successMsg?: string) {
  busy.value = true
  error.value = ''
  try {
    await fn()
    if (successMsg) toast.push(successMsg, 'success')
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err)
  } finally {
    busy.value = false
  }
}

async function enterSetupMode(mode: 'ble' | 'wifi') {
  const page = mode === 'ble' ? PAGE_BLUETOOTH : PAGE_WIFI_PORTAL
  const msg = mode === 'ble' ? copy.value.ha.bleOpenedMsg : copy.value.ha.wifiPortalOpenedMsg
  await runAction(async () => {
    await setDevicePage(page)
  }, msg)
  await refresh()
}

async function setPublishing(enabled: boolean) {
  clearResumeTimer()
  await runAction(
    async () => {
      mqttStatus.value = await setMqttEnabled(enabled)
      if (connectionStatus.value) {
        connectionStatus.value = { ...connectionStatus.value, mqtt: mqttStatus.value }
      }
      mqttDiag.value = null
      if (enabled && !mqttStatus.value.connected) {
        resuming.value = true
        resumeTimer = setTimeout(() => {
          resumeTimer = null
          resuming.value = false
          void refresh()
        }, 2500)
      }
    },
    enabled ? copy.value.ha.publishResumedMsg : copy.value.ha.publishPausedMsg,
  )
}

function refreshVisibleStatus() {
  if (document.visibilityState === 'visible') void refresh()
}

function activate() {
  if (active) return
  active = true
  void refresh()
  statusTimer = setInterval(refreshVisibleStatus, 2500)
  window.addEventListener('focus', refreshVisibleStatus)
  document.addEventListener('visibilitychange', refreshVisibleStatus)
}

function deactivate() {
  active = false
  if (statusTimer !== null) clearInterval(statusTimer)
  statusTimer = null
  clearResumeTimer()
  window.removeEventListener('focus', refreshVisibleStatus)
  document.removeEventListener('visibilitychange', refreshVisibleStatus)
}

onMounted(activate)
onActivated(activate)
onDeactivated(deactivate)
onUnmounted(deactivate)

watch(
  () => [connected.value, props.supported],
  ([isConnected]) => {
    if (isConnected) void refresh()
    else clearResumeTimer()
  },
)
</script>

<template>
  <div class="view-stack">
    <div v-if="error" class="banner banner-danger" role="alert">{{ error }}</div>

    <!-- 1. Status overview: Wi-Fi, MQTT, and current data mode -->
    <section class="panel">
      <header class="panel-header">
        <div class="panel-title-group">
          <h2 class="panel-title">{{ copy.ha.statusTitle }}</h2>
          <p class="panel-subtitle">{{ copy.ha.statusDesc }}</p>
        </div>
        <div class="panel-actions">
          <button
            type="button"
            class="btn btn-sm"
            :disabled="busy || !supportsStatus"
            @click="refresh"
          >
            <RefreshCw :size="13" :class="{ spin: busy }" aria-hidden="true" />
            {{ copy.ha.refresh }}
          </button>
        </div>
      </header>
      <div class="panel-body ha-panel-body">
        <div v-if="!supportsStatus" class="banner banner-warning">
          {{ copy.ha.statusUnsupported }}
        </div>
        <div v-else class="ha-status-grid">
          <div class="ha-stat">
            <div class="ha-stat-head">
              <span class="field-label">{{ copy.ha.wifiState }}</span>
              <span class="badge" :class="wifiConnected ? 'badge-success' : ''">
                <span class="status-dot" aria-hidden="true"></span>
                {{
                  !connectionStatus?.wifi.available
                    ? copy.ha.unavailable
                    : connectionStatus.wifi.hasIp
                      ? copy.ha.connected
                      : copy.ha.disconnected
                }}
              </span>
            </div>
            <span class="ha-stat-detail mono">
              <template v-if="connectionStatus?.wifi.available && connectionStatus.wifi.hasIp">
                {{ connectionStatus.wifi.ip }}
                <template v-if="connectionStatus.wifi.rssiDbm !== null">
                  · {{ connectionStatus.wifi.rssiDbm }} dBm
                </template>
              </template>
              <template v-else>—</template>
            </span>
          </div>

          <div class="ha-stat">
            <div class="ha-stat-head">
              <span class="field-label">{{ copy.ha.mqttState }}</span>
              <span class="badge" :class="mqttBadgeClass">
                <span class="status-dot" aria-hidden="true"></span>
                {{ mqttBadgeLabel }}
              </span>
            </div>
            <span class="ha-stat-detail mono">
              <template v-if="mqttActive && mqttActive.broker">
                {{ mqttActive.broker }}:{{ mqttActive.port }} ·
                {{ mqttActive.tls ? copy.ha.transportTls : copy.ha.transportTcp }}
              </template>
              <template v-else>—</template>
            </span>
          </div>

          <div class="ha-stat">
            <div class="ha-stat-head">
              <span class="field-label">{{ copy.ha.dataModeState }}</span>
              <span v-if="mqttConfigured && mqttActive" class="badge">
                {{ mqttActive.mode === 'compact' ? copy.ha.modeCompact : copy.ha.modeFull }}
              </span>
              <span v-else class="badge">
                {{ haState === 'unconfigured' ? copy.ha.notSetUp : copy.ha.unavailable }}
              </span>
            </div>
            <span class="ha-stat-detail mono">
              <template v-if="mqttConfigured && mqttActive && mqttActive.intervalS">
                {{ mqttActive.intervalS }} {{ copy.ha.intervalUnit }}
              </template>
              <template v-else>—</template>
            </span>
          </div>
        </div>
      </div>
    </section>

    <!-- 2a. Unconfigured / unknown: show only Start HA Setup (no publish toggle) -->
    <section v-if="!mqttConfigured" class="panel">
      <header class="panel-header">
        <div class="panel-title-group">
          <h2 class="panel-title">{{ copy.ha.startSetupTitle }}</h2>
          <p class="panel-subtitle">{{ copy.ha.startSetupDesc }}</p>
        </div>
        <span v-if="haState === 'unconfigured'" class="badge">
          <span class="status-dot" aria-hidden="true"></span>
          {{ copy.ha.notSetUp }}
        </span>
      </header>
      <div class="panel-body ha-panel-body">
        <p class="ha-hint">{{ copy.ha.setupHint }}</p>
        <div class="ha-actions ha-footer-actions">
          <button
            type="button"
            class="btn"
            :class="{ 'btn-primary': !wifiConnected }"
            :disabled="busy || !connected"
            @click="enterSetupMode('ble')"
          >
            <Bluetooth :size="14" aria-hidden="true" />
            {{ copy.ha.openBle }}
          </button>
          <button
            type="button"
            class="btn"
            :class="{ 'btn-primary': wifiConnected }"
            :disabled="busy || !connected"
            @click="enterSetupMode('wifi')"
          >
            <Wifi :size="14" aria-hidden="true" />
            {{ copy.ha.openWifiPortal }}
          </button>
        </div>
      </div>
    </section>

    <!-- 2b. Configured: state-driven Pause / Resume Publishing + Reconfigure -->
    <div v-else class="split-equal">
      <!-- Pause / Resume Publishing -->
      <section class="panel ha-sub-panel">
        <header class="panel-header">
          <div class="panel-title-group">
            <h2 class="panel-title">{{ copy.ha.publishTitle }}</h2>
            <p class="panel-subtitle">{{ copy.ha.publishDesc }}</p>
          </div>
          <span class="badge" :class="mqttBadgeClass">
            <span class="status-dot" aria-hidden="true"></span>
            {{ mqttBadgeLabel }}
          </span>
        </header>
        <div class="panel-body ha-panel-body ha-card-body">
          <div v-if="!supportsMqtt" class="banner banner-warning">
            {{ copy.ha.publishUnsupported }}
          </div>
          <template v-else>
            <div v-if="haState === 'failed'" class="banner banner-danger" role="alert">
              {{ failedMessage }}
            </div>
            <p v-else-if="haState === 'setup'" class="ha-hint">
              {{ copy.ha.publishSetupHint }}
            </p>
            <p v-else-if="haState === 'connecting'" class="ha-hint">
              {{ copy.ha.publishConnectingHint }}
            </p>
            <p v-else-if="haState === 'publishing'" class="ha-hint">
              {{ copy.ha.publishRunningHint }}
            </p>
            <p v-else class="ha-hint">
              {{ copy.ha.publishPausedHint }}
            </p>

            <div class="ha-actions ha-footer-actions">
              <button
                v-if="haState === 'paused'"
                type="button"
                class="btn btn-primary"
                :disabled="busy"
                @click="setPublishing(true)"
              >
                <Play :size="14" aria-hidden="true" />
                {{ copy.ha.publishResume }}
              </button>
              <button
                v-else
                type="button"
                class="btn"
                :disabled="busy || !mqttActive?.enabled"
                @click="setPublishing(false)"
              >
                <Pause :size="14" aria-hidden="true" />
                {{ copy.ha.publishPause }}
              </button>
            </div>
          </template>
        </div>
      </section>

      <!-- Reconfigure in HA -->
      <section class="panel ha-sub-panel">
        <header class="panel-header">
          <div class="panel-title-group">
            <h2 class="panel-title">{{ copy.ha.reconfigureTitle }}</h2>
            <p class="panel-subtitle">{{ copy.ha.reconfigureDesc }}</p>
          </div>
        </header>
        <div class="panel-body ha-panel-body ha-card-body">
          <p class="ha-hint">{{ copy.ha.setupHint }}</p>
          <div class="ha-actions ha-footer-actions">
            <button
              type="button"
              class="btn"
              :class="{ 'btn-primary': haState === 'failed' && wifiConnected }"
              :disabled="busy || !connected"
              @click="enterSetupMode('wifi')"
            >
              <Wifi :size="14" aria-hidden="true" />
              {{ copy.ha.openWifiPortal }}
            </button>
            <button
              type="button"
              class="btn"
              :class="{ 'btn-primary': haState === 'failed' && !wifiConnected }"
              :disabled="busy || !connected"
              @click="enterSetupMode('ble')"
            >
              <Bluetooth :size="14" aria-hidden="true" />
              {{ copy.ha.openBle }}
            </button>
          </div>
        </div>
      </section>
    </div>
  </div>
</template>

<style scoped>
.ha-panel-body {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.ha-sub-panel {
  display: flex;
  flex-direction: column;
}

.ha-card-body {
  flex: 1;
  justify-content: space-between;
}

.ha-status-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
}

.ha-stat {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 11px 13px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
  min-width: 0;
}

.ha-stat-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
}

.ha-stat-detail {
  font-size: 12.5px;
  color: var(--text-primary);
  overflow-wrap: anywhere;
}

.ha-hint {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.55;
  color: var(--text-secondary);
}

.ha-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}

.ha-footer-actions {
  padding-top: 12px;
  border-top: 1px solid var(--border-subtle);
}

@media (max-width: 820px) {
  .ha-status-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
