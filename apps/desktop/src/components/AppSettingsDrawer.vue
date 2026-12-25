<script setup lang="ts">
import {
  ArrowUpCircle,
  Bell,
  DownloadCloud,
  Monitor,
  Moon,
  RefreshCw,
  Settings,
  Sun,
  X,
} from '@lucide/vue'
import { computed } from 'vue'
import { useAppearance, type Appearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useUpdates } from '../composables/useUpdates'

const { appearance, setAppearance } = useAppearance()
const { locale, copy, setLocale } = useI18n()
const { activeView } = useInstrument()
const {
  appSettingsOpen,
  autoCheckAppUpdate,
  firmwareReminderEnabled,
  appUpdate,
  checkingAppUpdate,
  cosFirmwareStatus,
  checkingCosFirmware,
  setAutoCheckAppUpdate,
  setFirmwareReminderEnabled,
  checkAppUpdateNow,
  openAppUpdateDialog,
  checkCosFirmwareNow,
} = useUpdates()

const appearanceOptions: { value: Appearance; icon: typeof Monitor }[] = [
  { value: 'system', icon: Monitor },
  { value: 'light', icon: Sun },
  { value: 'dark', icon: Moon },
]

const sourceLabel = computed(() => {
  const source = appUpdate.value?.source
  if (source === 'COS') return copy.value.updates.cosName
  return source ?? '—'
})

const cosFirmwareSummary = computed(() => {
  const status = cosFirmwareStatus.value
  if (checkingCosFirmware.value) return copy.value.updates.checkingCos
  if (status?.release) {
    return `${status.release.tag} (Runtime ${status.release.runtimeVersion} / App v${status.release.appVersion})`
  }
  if (status?.error === 'noUpdates') return copy.value.updates.errors.noUpdates
  if (status?.error) return copy.value.updates.errors.network
  return '—'
})

function openUpdateDialogFromSettings() {
  appSettingsOpen.value = false
  openAppUpdateDialog()
}

function goToFirmwareUpdates() {
  appSettingsOpen.value = false
  activeView.value = 'updates'
}
</script>

<template>
  <Teleport to="body">
    <div v-if="appSettingsOpen" class="drawer-backdrop" @click.self="appSettingsOpen = false">
      <aside
        class="drawer"
        role="dialog"
        aria-modal="true"
        :aria-label="copy.updates.appUpdate.settingsTitle"
      >
        <header class="drawer-header">
          <div class="drawer-title">
            <Settings :size="17" aria-hidden="true" />
            <h2>{{ copy.updates.appUpdate.settingsTitle }}</h2>
          </div>
          <button
            type="button"
            class="btn btn-ghost btn-icon"
            :aria-label="copy.updates.appUpdate.closeSettings"
            @click="appSettingsOpen = false"
          >
            <X :size="16" />
          </button>
        </header>

        <div class="drawer-body">
          <!-- Desktop Software Update Card -->
          <section class="drawer-card">
            <div class="card-head">
              <div class="card-title">
                <ArrowUpCircle :size="15" aria-hidden="true" />
                <h3>{{ copy.updates.appUpdate.panelTitle }}</h3>
              </div>
              <span
                v-if="appUpdate?.updateAvailable && appUpdate.release"
                class="badge badge-success mono"
              >
                {{ copy.updates.appUpdate.availableBadge }} {{ appUpdate.release.version }}
              </span>
            </div>

            <p class="card-desc">{{ copy.updates.appUpdate.panelSub }}</p>

            <dl class="kv-list">
              <div class="kv-row">
                <dt>{{ copy.updates.appUpdate.currentVersion }}</dt>
                <dd class="mono">{{ appUpdate ? `v${appUpdate.currentVersion}` : '—' }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.updates.appUpdate.latestVersion }}</dt>
                <dd class="mono">
                  {{
                    appUpdate?.release
                      ? appUpdate.release.version
                      : appUpdate
                        ? copy.updates.appUpdate.upToDate
                        : '—'
                  }}
                </dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.updates.appUpdate.channelLabel }}</dt>
                <dd>{{ copy.updates.appUpdate.channelValue }}</dd>
              </div>
              <div v-if="appUpdate?.source" class="kv-row">
                <dt>{{ copy.updates.appUpdate.sourceLabel }}</dt>
                <dd>{{ sourceLabel }}</dd>
              </div>
              <div v-if="appUpdate?.target" class="kv-row">
                <dt>{{ copy.updates.appUpdate.platformTarget }}</dt>
                <dd class="mono">{{ appUpdate.target }}</dd>
              </div>
            </dl>

            <label class="toggle-row">
              <input
                type="checkbox"
                :checked="autoCheckAppUpdate"
                @change="setAutoCheckAppUpdate(($event.target as HTMLInputElement).checked)"
              />
              <span class="toggle-copy">
                <strong>{{ copy.updates.appUpdate.autoCheckLabel }}</strong>
                <small>{{ copy.updates.appUpdate.autoCheckDesc }}</small>
              </span>
            </label>

            <div class="card-actions">
              <button
                type="button"
                class="btn btn-sm"
                :disabled="checkingAppUpdate"
                @click="checkAppUpdateNow({ silent: false })"
              >
                <RefreshCw :size="13" :class="{ spin: checkingAppUpdate }" aria-hidden="true" />
                {{
                  checkingAppUpdate
                    ? copy.updates.appUpdate.checking
                    : copy.updates.appUpdate.checkBtn
                }}
              </button>
              <button
                v-if="appUpdate?.updateAvailable && appUpdate.release"
                type="button"
                class="btn btn-sm btn-primary"
                @click="openUpdateDialogFromSettings"
              >
                <DownloadCloud :size="13" aria-hidden="true" />
                {{ copy.updates.appUpdate.updateNowBtn }}
              </button>
            </div>
          </section>

          <!-- Instrument Firmware Update Reminder Card -->
          <section class="drawer-card">
            <div class="card-head">
              <div class="card-title">
                <Bell :size="15" aria-hidden="true" />
                <h3>{{ copy.updates.appUpdate.firmwareReminderSection }}</h3>
              </div>
            </div>

            <label class="toggle-row">
              <input
                type="checkbox"
                :checked="firmwareReminderEnabled"
                @change="setFirmwareReminderEnabled(($event.target as HTMLInputElement).checked)"
              />
              <span class="toggle-copy">
                <strong>{{ copy.updates.appUpdate.firmwareReminderToggle }}</strong>
                <small>{{ copy.updates.appUpdate.firmwareReminderDesc }}</small>
              </span>
            </label>

            <dl class="kv-list">
              <div class="kv-row">
                <dt>{{ copy.updates.appUpdate.cosFirmwareLatest }}</dt>
                <dd class="mono">{{ cosFirmwareSummary }}</dd>
              </div>
            </dl>

            <div class="card-actions">
              <button
                type="button"
                class="btn btn-sm"
                :disabled="checkingCosFirmware"
                @click="checkCosFirmwareNow()"
              >
                <RefreshCw :size="13" :class="{ spin: checkingCosFirmware }" aria-hidden="true" />
                {{ copy.updates.checkBtn }}
              </button>
              <button
                type="button"
                class="btn btn-sm btn-soft"
                @click="goToFirmwareUpdates"
              >
                <DownloadCloud :size="13" aria-hidden="true" />
                {{ copy.updates.appUpdate.openFirmwarePage }}
              </button>
            </div>
          </section>

          <!-- Interface & Appearance Card -->
          <section class="drawer-card">
            <div class="card-head">
              <div class="card-title">
                <Monitor :size="15" aria-hidden="true" />
                <h3>{{ copy.updates.appUpdate.appearanceSection }}</h3>
              </div>
            </div>

            <div class="pref-row">
              <span class="pref-label">{{ copy.language.label }}</span>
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
            </div>

            <div class="pref-row">
              <span class="pref-label">{{ copy.appearance.label }}</span>
              <div class="segmented" role="group" :aria-label="copy.appearance.label">
                <button
                  v-for="item in appearanceOptions"
                  :key="item.value"
                  type="button"
                  :aria-pressed="appearance === item.value"
                  :title="copy.appearance[item.value]"
                  @click="setAppearance(item.value)"
                >
                  <component :is="item.icon" :size="13" aria-hidden="true" />
                  <span>{{ copy.appearance[item.value] }}</span>
                </button>
              </div>
            </div>
          </section>
        </div>
      </aside>
    </div>
  </Teleport>
</template>

<style scoped>
.drawer-backdrop {
  position: fixed;
  inset: 0;
  z-index: 65;
  background: var(--bg-overlay);
  display: flex;
  justify-content: flex-end;
}

.drawer {
  width: min(420px, 100vw);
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

.card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
}

.card-title {
  display: flex;
  align-items: center;
  gap: 7px;
  color: var(--text-primary);
}

.card-title h3 {
  font-size: 13.5px;
  font-weight: 650;
}

.card-desc {
  font-size: 12px;
  line-height: 1.5;
  color: var(--text-muted);
}

.toggle-row {
  display: flex;
  align-items: flex-start;
  gap: 9px;
  cursor: pointer;
  padding: 8px 10px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
}

.toggle-row input {
  margin-top: 2px;
  accent-color: var(--accent);
}

.toggle-copy {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.toggle-copy strong {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-primary);
}

.toggle-copy small {
  font-size: 11.5px;
  line-height: 1.45;
  color: var(--text-muted);
}

.card-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.pref-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
}

.pref-label {
  font-size: 12.5px;
  color: var(--text-secondary);
}

.pref-row .segmented button {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}
</style>
