<script setup lang="ts">
import {
  ArrowUpCircle,
  Battery,
  BatteryCharging,
  Cable,
  ChevronDown,
  DownloadCloud,
  Monitor,
  MonitorSmartphone,
  Moon,
  Plug,
  Settings,
  Sun,
  Wifi,
  Bluetooth,
  Usb,
} from '@lucide/vue'
import { computed } from 'vue'
import tinyspecLogoDark from '../assets/tinyspec-logo-dark.png'
import tinyspecLogoLight from '../assets/tinyspec-logo-light.png'
import { useAppearance, type Appearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useToast } from '../composables/useToast'
import { useUpdates } from '../composables/useUpdates'

const { appearance, theme, setAppearance } = useAppearance()
const brandLogoSrc = computed(() => (theme.value === 'dark' ? tinyspecLogoDark : tinyspecLogoLight))
const { locale, copy, setLocale, formatNumber } = useI18n()
const toast = useToast()
const {
  activeView,
  phase,
  connected,
  devices,
  instrument,
  power,
  stale,
  drawerOpen,
  autoSyncPage,
} = useInstrument()
const { appSettingsOpen, appUpdate, firmwareReminder, openAppUpdateDialog } = useUpdates()

function toggleAutoSync() {
  autoSyncPage.value = !autoSyncPage.value
  toast.info(autoSyncPage.value ? copy.value.connection.autoSyncOnToast : copy.value.connection.autoSyncOffToast)
}

const statusTone = computed(() => {
  if (phase.value === 'connected') return stale.value ? 'warning' : 'success'
  if (phase.value === 'lost') return 'danger'
  if (phase.value === 'connecting' || phase.value === 'disconnecting') return 'accent'
  return 'neutral'
})

const transportIcon = computed(() => {
  const tr = instrument.value?.transport
  if (tr === 'Wi-Fi') return Wifi
  if (tr === 'BLE') return Bluetooth
  if (tr === 'USB') return Usb
  return Cable
})

const appearanceOptions: { value: Appearance; icon: typeof Monitor }[] = [
  { value: 'system', icon: Monitor },
  { value: 'light', icon: Sun },
  { value: 'dark', icon: Moon },
]
</script>

<template>
  <header class="topbar">
    <div class="topbar-brand">
      <img
        class="brand-logo"
        :src="brandLogoSrc"
        alt="tinySpec"
        width="160"
        height="26"
        decoding="async"
      >
      <span class="brand-tag">STUDIO</span>
    </div>

    <div class="topbar-controls">
      <!-- Software update reminder pill -->
      <button
        v-if="appUpdate?.updateAvailable && appUpdate.release"
        type="button"
        class="btn btn-sm update-pill update-pill-app"
        @click="openAppUpdateDialog"
      >
        <ArrowUpCircle :size="14" aria-hidden="true" />
        <span class="hide-xs">{{ copy.updates.appUpdate.topBarPill(appUpdate.release.version) }}</span>
      </button>

      <!-- Firmware update reminder pill -->
      <button
        v-if="firmwareReminder"
        type="button"
        class="btn btn-sm update-pill update-pill-fw"
        @click="activeView = 'updates'"
      >
        <DownloadCloud :size="14" aria-hidden="true" />
        <span class="hide-xs">{{ copy.updates.firmwareReminder.topBarPill(firmwareReminder.tag) }}</span>
      </button>

      <!-- Optional instrument screen sync toggle -->
      <button
        type="button"
        class="btn btn-sm sync-pill"
        :class="autoSyncPage ? 'btn-soft' : ''"
        :aria-pressed="autoSyncPage"
        :title="copy.connection.autoSyncDesc"
        @click="toggleAutoSync"
      >
        <MonitorSmartphone :size="14" aria-hidden="true" />
        <span class="hide-xs">{{ copy.connection.autoSyncShort }}</span>
        <span class="sync-state-dot" :data-on="autoSyncPage" aria-hidden="true"></span>
      </button>

      <!-- Power telemetry chip -->
      <div v-if="connected && power" class="power-pill" :title="copy.connection.power">
        <component
          :is="power.charging ? BatteryCharging : power.usb ? Plug : Battery"
          :size="14"
          aria-hidden="true"
        />
        <span class="mono">
          <template v-if="power.percent != null">{{ formatNumber(power.percent, 0) }}%</template>
          <template v-else>{{ power.usb ? 'USB' : copy.connection.batteryPower }}</template>
        </span>
      </div>

      <!-- Unified Instrument Connection Trigger -->
      <button
        type="button"
        class="device-trigger"
        :data-tone="statusTone"
        :aria-expanded="drawerOpen"
        @click="drawerOpen = !drawerOpen"
      >
        <span class="status-dot" aria-hidden="true"></span>
        <component :is="transportIcon" :size="14" class="trigger-icon" aria-hidden="true" />
        <span class="trigger-label">
          <template v-if="connected && instrument">
            <strong>{{ instrument.model }}</strong>
            <span class="trigger-meta">{{ instrument.transport }}</span>
          </template>
          <template v-else-if="phase === 'connecting'">
            {{ copy.connection.connecting }}
          </template>
          <template v-else-if="phase === 'lost'">
            {{ copy.connection.lost }}
          </template>
          <template v-else>
            {{ copy.connection.disconnected }}
            <span v-if="devices.length" class="trigger-count">{{ devices.length }}</span>
          </template>
        </span>
        <ChevronDown :size="14" class="trigger-chevron" aria-hidden="true" />
      </button>

      <span class="topbar-divider" aria-hidden="true"></span>

      <!-- Language switcher -->
      <div class="segmented" role="group" :aria-label="copy.language.label">
        <button
          type="button"
          :aria-pressed="locale === 'zh'"
          @click="setLocale('zh')"
        >{{ copy.language.zh }}</button>
        <button
          type="button"
          :aria-pressed="locale === 'en'"
          @click="setLocale('en')"
        >{{ copy.language.en }}</button>
      </div>

      <!-- Theme switcher -->
      <div class="segmented" role="group" :aria-label="copy.appearance.label">
        <button
          v-for="item in appearanceOptions"
          :key="item.value"
          type="button"
          class="theme-btn"
          :aria-pressed="appearance === item.value"
          :title="copy.appearance[item.value]"
          :aria-label="copy.appearance[item.value]"
          @click="setAppearance(item.value)"
        >
          <component :is="item.icon" :size="14" aria-hidden="true" />
        </button>
      </div>

      <!-- Desktop Software Settings Trigger (top-right, outside instrument nav rail) -->
      <button
        type="button"
        class="btn btn-sm btn-icon app-settings-btn"
        :class="{ 'btn-soft': appSettingsOpen }"
        :aria-expanded="appSettingsOpen"
        :title="copy.updates.appUpdate.settingsTooltip"
        :aria-label="copy.updates.appUpdate.settingsTooltip"
        @click="appSettingsOpen = !appSettingsOpen"
      >
        <Settings :size="15" aria-hidden="true" />
        <span
          v-if="appUpdate?.updateAvailable"
          class="settings-update-dot"
          aria-hidden="true"
        ></span>
      </button>
    </div>
  </header>
</template>

<style scoped>
.topbar {
  position: sticky;
  top: 0;
  z-index: 30;
  height: var(--topbar-height);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 0 16px;
  background: var(--bg-surface);
  border-bottom: 1px solid var(--border-subtle);
}

.topbar-brand {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.brand-logo {
  display: block;
  height: 26px;
  width: auto;
  flex: none;
  user-select: none;
  -webkit-user-drag: none;
}

.brand-tag {
  font: 650 10px/1 var(--font-mono);
  letter-spacing: 0.14em;
  color: var(--text-muted);
  margin-top: 2px;
}

.topbar-controls {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.power-pill {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 29px;
  padding: 0 9px;
  border-radius: var(--radius-pill);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
  color: var(--text-secondary);
  font-size: 12px;
}

.device-trigger {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  height: 32px;
  padding: 0 10px 0 11px;
  border-radius: var(--radius-pill);
  border: 1px solid var(--border-default);
  background: var(--bg-surface-alt);
  color: var(--text-primary);
  font: 560 12.5px/1 var(--font-sans);
  cursor: pointer;
  transition: border-color 0.14s ease, background-color 0.14s ease;
}

.device-trigger:hover {
  border-color: var(--border-strong);
  background: var(--bg-hover);
}

.device-trigger[data-tone="success"] {
  background: var(--success-soft);
  border-color: var(--success-border);
  color: var(--success);
}

.device-trigger[data-tone="warning"] {
  background: var(--warning-soft);
  border-color: var(--warning-border);
  color: var(--warning);
}

.device-trigger[data-tone="danger"] {
  background: var(--danger-soft);
  border-color: var(--danger-border);
  color: var(--danger);
}

.device-trigger[data-tone="accent"] {
  background: var(--accent-soft);
  border-color: var(--accent-border);
  color: var(--accent);
}

.trigger-icon {
  opacity: 0.85;
  flex: none;
}

.trigger-label {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  white-space: nowrap;
}

.trigger-meta {
  font-size: 11px;
  font-weight: 600;
  padding: 2px 6px;
  border-radius: var(--radius-pill);
  background: var(--bg-surface);
  color: var(--text-secondary);
}

.trigger-count {
  display: inline-grid;
  place-items: center;
  min-width: 18px;
  height: 18px;
  padding: 0 5px;
  border-radius: var(--radius-pill);
  background: var(--accent);
  color: var(--on-accent);
  font: 650 11px/1 var(--font-mono);
}

.trigger-chevron {
  opacity: 0.7;
  flex: none;
}

.topbar-divider {
  width: 1px;
  height: 20px;
  background: var(--border-subtle);
  margin: 0 2px;
}

.theme-btn {
  padding: 0 7px !important;
}

.sync-pill {
  gap: 6px;
}

.sync-state-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--border-strong);
  transition: background-color 0.15s ease;
}

.sync-state-dot[data-on="true"] {
  background: var(--accent);
}

.update-pill {
  gap: 5px;
  border-radius: var(--radius-pill);
  font-weight: 600;
}

.update-pill-app {
  background: var(--accent-soft);
  border-color: var(--accent-border);
  color: var(--accent);
}

.update-pill-fw {
  background: var(--warning-soft);
  border-color: var(--warning-border);
  color: var(--warning);
}

.app-settings-btn {
  position: relative;
}

.settings-update-dot {
  position: absolute;
  top: 4px;
  right: 4px;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--accent);
}

@media (max-width: 780px) {
  .brand-tag,
  .topbar-divider,
  .power-pill {
    display: none;
  }
}

@media (max-width: 600px) {
  .hide-xs,
  .trigger-meta {
    display: none;
  }
  .brand-logo {
    height: 22px;
  }
}
</style>
