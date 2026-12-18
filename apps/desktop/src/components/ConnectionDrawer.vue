<script setup lang="ts">
import {
  Battery,
  BatteryCharging,
  Bluetooth,
  Cable,
  MonitorSmartphone,
  Plug,
  RefreshCw,
  Usb,
  Wifi,
  X,
} from '@lucide/vue'
import { ref } from 'vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { isDesktopRuntime, type DeviceCandidate } from '../services/desktop'

const { copy, formatNumber } = useI18n()
const {
  drawerOpen,
  phase,
  scanning,
  scanned,
  devices,
  scanErrors,
  selectedId,
  lastConnectedId,
  instrument,
  connectionError,
  connected,
  busy,
  power,
  powerState,
  pageBusy,
  autoSyncPage,
  scan,
  connect,
  disconnect,
  switchInstrumentPage,
} = useInstrument()

const pageTarget = ref(0)
const desktopRuntime = isDesktopRuntime()

function transportIcon(transport: DeviceCandidate['transport']) {
  if (transport === 'Wi-Fi') return Wifi
  if (transport === 'BLE') return Bluetooth
  return Usb
}

function shortEndpoint(id: string) {
  return id.split(':').slice(1).join(':')
}
</script>

<template>
  <Teleport to="body">
    <div v-if="drawerOpen" class="drawer-backdrop" @click.self="drawerOpen = false">
      <aside class="drawer" role="dialog" aria-modal="true" :aria-label="copy.connection.title">
        <header class="drawer-header">
          <div class="drawer-title">
            <Cable :size="17" aria-hidden="true" />
            <h2>{{ copy.connection.title }}</h2>
          </div>
          <button type="button" class="btn btn-ghost btn-icon" :aria-label="copy.connection.close" @click="drawerOpen = false">
            <X :size="16" />
          </button>
        </header>

        <div class="drawer-body">
          <div v-if="!desktopRuntime" class="banner banner-info">
            {{ copy.connection.browserPreviewNote }}
          </div>

          <div v-if="connectionError" class="banner banner-danger" role="alert">
            <span>{{ connectionError }}</span>
          </div>

          <!-- Connected Instrument Card -->
          <template v-if="connected && instrument">
            <section class="drawer-card">
              <div class="drawer-card-head">
                <div class="connected-title">
                  <span class="badge badge-success">
                    <span class="status-dot"></span>
                    {{ copy.connection.connected }}
                  </span>
                  <strong>{{ instrument.model }}</strong>
                </div>
                <button type="button" class="btn btn-sm btn-danger" :disabled="busy" @click="disconnect">
                  {{ phase === 'disconnecting' ? copy.connection.disconnecting : copy.connection.disconnect }}
                </button>
              </div>
              <dl class="kv-list">
                <div class="kv-row">
                  <dt>{{ copy.connection.transport }}</dt>
                  <dd>{{ instrument.transport }}</dd>
                </div>
                <div v-if="instrument.serialNumber" class="kv-row">
                  <dt>{{ copy.connection.serial }}</dt>
                  <dd>{{ instrument.serialNumber }}</dd>
                </div>
                <div v-if="instrument.firmwareVersion" class="kv-row">
                  <dt>{{ copy.connection.firmware }}</dt>
                  <dd>{{ instrument.firmwareVersion }}</dd>
                </div>
                <div class="kv-row">
                  <dt>{{ copy.connection.protocol }}</dt>
                  <dd>v{{ instrument.protocolVersion }}</dd>
                </div>
              </dl>
            </section>

            <!-- Power Card -->
            <section class="drawer-card">
              <div class="drawer-card-subhead">
                <component :is="power?.charging ? BatteryCharging : power?.usb ? Plug : Battery" :size="15" />
                <h3>{{ copy.connection.power }}</h3>
              </div>
              <dl v-if="power" class="kv-list">
                <div class="kv-row">
                  <dt>{{ copy.connection.powerSource }}</dt>
                  <dd>{{ power.usb ? copy.connection.usbPower : copy.connection.batteryPower }}</dd>
                </div>
                <div v-if="power.charging" class="kv-row">
                  <dt>{{ copy.connection.charging }}</dt>
                  <dd class="text-success">{{ copy.connection.charging }}</dd>
                </div>
                <div v-if="power.mv != null" class="kv-row">
                  <dt>{{ copy.connection.batteryVoltage }}</dt>
                  <dd>{{ formatNumber(power.mv / 1000, 3, ' V') }}</dd>
                </div>
                <div v-if="power.percent != null" class="kv-row">
                  <dt>{{ copy.connection.batteryLevel }}</dt>
                  <dd>{{ formatNumber(power.percent, 0, '%') }}</dd>
                </div>
              </dl>
              <p v-else class="drawer-muted">
                {{ powerState === 'loading' ? copy.connection.powerLoading : powerState === 'error' ? copy.connection.powerError : copy.connection.powerUnavailable }}
              </p>
            </section>

            <!-- Instrument Screen Switcher -->
            <section class="drawer-card">
              <div class="drawer-card-subhead">
                <MonitorSmartphone :size="15" />
                <h3>{{ copy.connection.remoteControl }}</h3>
              </div>
              <div class="sync-toggle-row">
                <div class="sync-toggle-text">
                  <strong>{{ copy.connection.autoSyncTitle }}</strong>
                  <p class="drawer-muted">{{ copy.connection.autoSyncDesc }}</p>
                </div>
                <button
                  type="button"
                  role="switch"
                  class="switch"
                  :aria-checked="autoSyncPage"
                  @click="autoSyncPage = !autoSyncPage"
                >
                  <span class="switch-thumb"></span>
                </button>
              </div>
              <p class="drawer-muted">{{ copy.connection.remotePageHint }}</p>
              <div class="page-switch-row">
                <select v-model.number="pageTarget" class="select" :disabled="pageBusy" :aria-label="copy.connection.remoteControl">
                  <option v-for="(name, index) in copy.instrumentPages" :key="index" :value="index">
                    {{ index }}. {{ name }}
                  </option>
                </select>
                <button
                  type="button"
                  class="btn btn-primary"
                  :disabled="pageBusy"
                  @click="switchInstrumentPage(pageTarget)"
                >
                  {{ copy.connection.switchPage }}
                </button>
              </div>
            </section>
          </template>

          <!-- Discovery & Connect Panel -->
          <template v-else>
            <div class="discovery-header">
              <div>
                <h3>{{ copy.connection.selectDevice }}</h3>
                <p class="drawer-muted">
                  <template v-if="scanning">{{ copy.connection.scanning }}</template>
                  <template v-else-if="scanned">
                    {{ devices.length ? copy.connection.devicesFound(devices.length) : copy.connection.noDevices }}
                  </template>
                </p>
              </div>
              <button
                type="button"
                class="btn btn-sm"
                :disabled="scanning || busy"
                @click="scan(false)"
              >
                <RefreshCw :size="13" :class="{ spin: scanning }" aria-hidden="true" />
                {{ copy.connection.scan }}
              </button>
            </div>

            <div v-if="devices.length" class="device-list">
              <button
                v-for="device in devices"
                :key="device.id"
                type="button"
                class="device-card"
                :data-selected="selectedId === device.id"
                :disabled="busy"
                @click="selectedId = device.id"
                @dblclick="connect(device.id)"
              >
                <span class="device-transport-icon">
                  <component :is="transportIcon(device.transport)" :size="16" />
                </span>
                <span class="device-card-info">
                  <strong>{{ device.name }}</strong>
                  <small class="mono">{{ device.transport }} · {{ device.serial || shortEndpoint(device.id) }}</small>
                </span>
                <span class="badge" :class="selectedId === device.id ? 'badge-accent' : ''">
                  {{ device.transport }}
                </span>
              </button>
            </div>

            <div v-else class="empty-scan-box">
              <p>{{ copy.connection.connectHint }}</p>
            </div>

            <div v-if="scanErrors.length" class="banner banner-warning">
              <span>{{ scanErrors.join(' · ') }}</span>
            </div>

            <button
              type="button"
              class="btn btn-primary connect-cta"
              :disabled="busy || !selectedId"
              @click="connect()"
            >
              <Cable :size="15" aria-hidden="true" />
              {{
                phase === 'connecting'
                  ? copy.connection.connecting
                  : selectedId && selectedId === lastConnectedId
                    ? copy.connection.reconnect
                    : copy.connection.connect
              }}
            </button>
          </template>
        </div>
      </aside>
    </div>
  </Teleport>
</template>

<style scoped>
.drawer-backdrop {
  position: fixed;
  inset: 0;
  z-index: 60;
  background: var(--bg-overlay);
  display: flex;
  justify-content: flex-end;
}

.drawer {
  width: min(400px, 100vw);
  height: 100%;
  background: var(--bg-surface);
  border-left: 1px solid var(--border-subtle);
  box-shadow: var(--shadow-lg);
  display: flex;
  flex-direction: column;
}

.drawer-header {
  height: var(--topbar-height);
  flex: none;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 16px;
  border-bottom: 1px solid var(--border-subtle);
}

.drawer-title {
  display: flex;
  align-items: center;
  gap: 8px;
}

.drawer-title h2 {
  font-size: 15px;
  font-weight: 650;
}

.drawer-body {
  flex: 1;
  overflow-y: auto;
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.drawer-card {
  padding: 14px;
  border-radius: var(--radius-md);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.drawer-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}

.connected-title {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.drawer-card-subhead {
  display: flex;
  align-items: center;
  gap: 7px;
  color: var(--text-primary);
}

.drawer-card-subhead h3 {
  font-size: 13.5px;
  font-weight: 640;
}

.drawer-muted {
  font-size: 12px;
  color: var(--text-muted);
}

.page-switch-row {
  display: flex;
  gap: 8px;
}

.page-switch-row .select {
  flex: 1;
}

.sync-toggle-row {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  padding: 9px 10px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
}

.sync-toggle-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.sync-toggle-text strong {
  font-size: 12.5px;
  font-weight: 620;
}

.discovery-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
}

.discovery-header h3 {
  font-size: 13.5px;
  font-weight: 640;
}

.device-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.device-card {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  padding: 11px 12px;
  border-radius: var(--radius-md);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-primary);
  text-align: left;
  cursor: pointer;
  transition: border-color 0.14s ease, background-color 0.14s ease;
}

.device-card:hover:not(:disabled) {
  border-color: var(--border-strong);
  background: var(--bg-hover);
}

.device-card[data-selected="true"] {
  border-color: var(--accent);
  background: var(--accent-soft);
}

.device-transport-icon {
  width: 32px;
  height: 32px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
  display: grid;
  place-items: center;
  color: var(--accent);
  flex: none;
}

.device-card-info {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.device-card-info strong {
  font-size: 13.5px;
  font-weight: 620;
}

.device-card-info small {
  font-size: 11.5px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.empty-scan-box {
  padding: 20px 14px;
  border-radius: var(--radius-md);
  border: 1px dashed var(--border-default);
  background: var(--bg-surface-alt);
  color: var(--text-muted);
  font-size: 12.5px;
  text-align: center;
}

.connect-cta {
  width: 100%;
  height: 38px;
}

.text-success {
  color: var(--success);
}
</style>
