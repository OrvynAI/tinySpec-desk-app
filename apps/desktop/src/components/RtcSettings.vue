<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { RTC_SOURCE, type WifiStationStatus } from '../services/desktop'

const props = defineProps<{
  hasSavedWifi?: boolean | null
  wifiStatus?: WifiStationStatus | null
}>()

const { copy, intlLocale } = useI18n()
const { rtc, rtcBusy, rtcError, syncRtc, configureRtc } = useInstrument()
const sources = ref(0)
const interval = ref(86400)
const configured = ref(false)
const labels = computed(() => [
  [RTC_SOURCE.USB, copy.value.rtc.usb],
  [RTC_SOURCE.BLE, copy.value.rtc.ble],
  [RTC_SOURCE.WIFI, copy.value.rtc.wifi],
  [RTC_SOURCE.NTP, copy.value.rtc.ntp],
] as const)
const bootNtpEnabled = computed(() => Boolean(sources.value & RTC_SOURCE.BOOT_NTP))
const appBootScreenEnabled = computed(() => Boolean(sources.value & RTC_SOURCE.APP_BOOT_SCREEN))
const bootNtpWifiNote = computed(() => {
  if (!bootNtpEnabled.value) return null
  if (props.hasSavedWifi === false) return { warn: true, text: copy.value.rtc.bootNtpNoWifi }
  if (props.wifiStatus?.hasIp) return { warn: false, text: copy.value.rtc.bootNtpWifiConnected(props.wifiStatus.ssid) }
  if (props.hasSavedWifi === true) return { warn: false, text: copy.value.rtc.bootNtpWifiSaved }
  return null
})
const sourceName = computed(() => labels.value.find(([bit]) => bit === rtc.value?.source)?.[1] ?? '—')
const dirty = computed(() => rtc.value && (sources.value !== rtc.value.sources || interval.value !== rtc.value.interval))

watch(rtc, (status, previous) => {
  if (!status) {
    configured.value = false
    return
  }
  if (!configured.value || previous?.sources !== status.sources || previous?.interval !== status.interval) {
    sources.value = status.sources
    interval.value = status.interval
    configured.value = true
  }
}, { immediate: true })

function formatTime(ms: number) {
  if (ms <= 0) return '—'
  const formatter = new Intl.DateTimeFormat(intlLocale.value, {
    dateStyle: 'medium',
    timeStyle: 'medium',
    timeZone: 'UTC',
  })
  return `${formatter.format(ms)} UTC`
}

function toggle(bit: number) {
  sources.value ^= bit
}
</script>

<template>
  <section class="panel">
    <header class="panel-header">
      <h2>{{ copy.rtc.title }}</h2>
      <button v-if="rtc" type="button" class="btn btn-sm" :disabled="rtcBusy" @click="syncRtc">
        {{ copy.rtc.sync }}
      </button>
    </header>
    <p v-if="rtcError" class="banner banner-warning" role="alert">{{ copy.rtc.operationError }} · {{ rtcError }}</p>
    <p v-if="rtc === null" class="setting-row">{{ copy.rtc.unsupported }}</p>
    <p v-else-if="rtc === undefined" class="setting-row">{{ copy.rtc.loading }}</p>
    <template v-else>
      <div class="setting-row">
        <div class="setting-info">
          <strong>{{ copy.rtc.status }}</strong>
          <span>{{ rtc.valid ? copy.rtc.valid : copy.rtc.invalid }}</span>
        </div>
        <span class="mono">{{ rtc.valid ? formatTime(rtc.utcMs) : '—' }}</span>
      </div>
      <div class="setting-row">
        <span>{{ copy.rtc.lastSync }}</span>
        <span class="mono">{{ rtc.lastSyncMs ? `${formatTime(rtc.lastSyncMs)} · ${sourceName}` : '—' }}</span>
      </div>
      <div class="setting-row">
        <div class="setting-info">
          <strong>{{ copy.rtc.offset }}</strong>
          <span>{{ copy.rtc.offsetHint }}</span>
        </div>
        <span class="mono">{{ rtc.offsetMs === null ? '—' : `${rtc.offsetMs} ms` }}</span>
      </div>
      <div class="setting-row">
        <div class="setting-info">
          <strong>{{ copy.rtc.drift }}</strong>
          <span>{{ copy.rtc.driftHint }}</span>
        </div>
        <span class="mono">{{ rtc.samples ? `${rtc.driftPpm} ppm` : '—' }}</span>
      </div>
      <div class="setting-row">
        <span>{{ copy.rtc.error }}</span>
        <span class="mono">{{ rtc.estimatedErrorMs === null ? '—' : `±${rtc.estimatedErrorMs} ms` }}</span>
      </div>
      <div class="setting-row">
        <span>{{ copy.rtc.samples }}</span>
        <span class="mono">{{ rtc.samples }}</span>
      </div>
      <div class="setting-row">
        <div class="setting-info">
          <strong>{{ copy.rtc.sources }}</strong>
          <span>{{ copy.rtc.sourceHelp }}</span>
        </div>
        <div class="rtc-sources">
          <label v-for="[bit, label] in labels" :key="bit">
            <input type="checkbox" :checked="Boolean(sources & bit)" :disabled="rtcBusy" @change="toggle(bit)" />
            {{ label }}
          </label>
        </div>
      </div>
      <div class="setting-row">
        <div class="setting-info">
          <strong id="rtc-boot-ntp-label">{{ copy.rtc.bootNtp }}</strong>
          <span>{{ copy.rtc.bootNtpHint }}</span>
        </div>
        <button
          type="button"
          role="switch"
          class="switch"
          aria-labelledby="rtc-boot-ntp-label"
          :aria-checked="bootNtpEnabled"
          :disabled="rtcBusy"
          @click="toggle(RTC_SOURCE.BOOT_NTP)"
        ><span class="switch-thumb"></span></button>
      </div>
      <p
        v-if="bootNtpWifiNote"
        :class="bootNtpWifiNote.warn ? 'banner banner-warning rtc-wifi-note' : 'setting-row rtc-note'"
        :role="bootNtpWifiNote.warn ? 'status' : undefined"
      >
        {{ bootNtpWifiNote.text }}
      </p>
      <div class="setting-row">
        <div class="setting-info">
          <strong id="rtc-app-boot-screen-label">{{ copy.rtc.appBootScreen }}</strong>
          <span>{{ copy.rtc.appBootScreenHint }}</span>
        </div>
        <button
          type="button"
          role="switch"
          class="switch"
          aria-labelledby="rtc-app-boot-screen-label"
          :aria-checked="appBootScreenEnabled"
          :disabled="rtcBusy"
          @click="toggle(RTC_SOURCE.APP_BOOT_SCREEN)"
        ><span class="switch-thumb"></span></button>
      </div>
      <div class="setting-row">
        <label for="rtc-interval">{{ copy.rtc.interval }}</label>
        <div class="segmented rtc-presets" role="group" :aria-label="copy.rtc.interval">
          <button v-for="days in [1, 3, 7, 30]" :key="days" type="button" :aria-pressed="interval === days * 86400" :disabled="rtcBusy" @click="interval = days * 86400">
            {{ days }} {{ copy.rtc.days }}
          </button>
        </div>
        <input id="rtc-interval" v-model.number="interval" class="input mono" type="number" min="60" max="2592000" step="1" :disabled="rtcBusy" />
        <button
          type="button"
          class="btn btn-sm"
          :disabled="rtcBusy || !dirty || !Number.isInteger(interval) || interval < 60 || interval > 2592000"
          @click="configureRtc(sources, interval)"
        >
          {{ copy.rtc.save }}
        </button>
      </div>
      <p class="setting-row rtc-note">{{ copy.rtc.accuracyNote }}</p>
    </template>
  </section>
</template>

<style scoped>
.rtc-sources {
  display: flex;
  flex-wrap: wrap;
  gap: .75rem;
  justify-content: flex-end;
}
.rtc-sources label {
  display: flex;
  align-items: center;
  gap: .25rem;
}
#rtc-interval { width: 7rem; }
.rtc-presets { flex-wrap: wrap; }
.rtc-note {
  font-size: .85rem;
  color: var(--text-muted);
}
.rtc-wifi-note {
  margin: .25rem 0;
  font-size: .85rem;
}
@media (max-width: 700px) {
  .setting-row { flex-wrap: wrap; }
  .rtc-sources { justify-content: flex-start; }
}
</style>
