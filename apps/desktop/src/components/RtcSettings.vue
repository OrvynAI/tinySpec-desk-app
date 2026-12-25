<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { RTC_SOURCE, type WifiStationStatus } from '../services/desktop'

const props = defineProps<{
  hasSavedWifi?: boolean | null
  wifiStatus?: WifiStationStatus | null
}>()

const { copy, intlLocale, locale } = useI18n()
const { rtc, rtcEnabled, rtcTimezone, rtcBusy, rtcError, syncRtc, configureRtc, setRtcEnabled, setRtcTimezone } = useInstrument()
const rtcDisabled = computed(() => rtcEnabled.value === false)
const sources = ref(0)
const interval = ref(86400)
const configured = ref(false)
const tzMinutes = ref(480)
const tzConfigured = ref(false)

const STANDARD_TIMEZONES: readonly [number, string, string][] = [
  [-720, '贝克岛', 'Baker Island'],
  [-660, '美属萨摩亚', 'Pago Pago'],
  [-600, '檀香山', 'Honolulu'],
  [-570, '马克萨斯群岛', 'Marquesas'],
  [-540, '安克雷奇', 'Anchorage'],
  [-480, '洛杉矶 / 温哥华', 'Los Angeles / Vancouver'],
  [-420, '丹佛 / 凤凰城', 'Denver / Phoenix'],
  [-360, '芝加哥 / 墨西哥城', 'Chicago / Mexico City'],
  [-300, '纽约 / 多伦多', 'New York / Toronto'],
  [-240, '圣地亚哥 / 哈利法克斯', 'Santiago / Halifax'],
  [-210, '圣约翰斯', "St. John's"],
  [-180, '圣保罗 / 布宜诺斯艾利斯', 'Sao Paulo / Buenos Aires'],
  [-120, '南乔治亚', 'South Georgia'],
  [-60, '亚速尔群岛', 'Azores'],
  [0, '伦敦 / 协调世界时', 'London / UTC'],
  [60, '柏林 / 巴黎', 'Berlin / Paris'],
  [120, '雅典 / 开罗', 'Athens / Cairo'],
  [180, '莫斯科 / 利雅得', 'Moscow / Riyadh'],
  [210, '德黑兰', 'Tehran'],
  [240, '迪拜 / 巴库', 'Dubai / Baku'],
  [270, '喀布尔', 'Kabul'],
  [300, '卡拉奇 / 塔什干', 'Karachi / Tashkent'],
  [330, '新德里 / 孟买', 'New Delhi / Mumbai'],
  [345, '加德满都', 'Kathmandu'],
  [360, '达卡 / 阿拉木图', 'Dhaka / Almaty'],
  [390, '仰光', 'Yangon'],
  [420, '曼谷 / 雅加达', 'Bangkok / Jakarta'],
  [480, '北京 / 上海 / 新加坡', 'Beijing / Shanghai / Singapore'],
  [525, '尤克拉', 'Eucla'],
  [540, '东京 / 首尔', 'Tokyo / Seoul'],
  [570, '阿德莱德 / 达尔文', 'Adelaide / Darwin'],
  [600, '悉尼 / 墨尔本', 'Sydney / Melbourne'],
  [630, '豪勋爵岛', 'Lord Howe'],
  [660, '努美阿 / 所罗门群岛', 'Noumea / Solomon Islands'],
  [720, '奥克兰 / 斐济', 'Auckland / Fiji'],
  [765, '查塔姆群岛', 'Chatham Islands'],
  [780, '努库阿洛法 / 萨摩亚', "Nuku'alofa / Samoa"],
  [840, '莱恩群岛', 'Kiritimati'],
]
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
const tzDirty = computed(() => typeof rtcTimezone.value === 'number' && tzMinutes.value !== rtcTimezone.value)
const tzValid = computed(() => Number.isInteger(tzMinutes.value) && tzMinutes.value >= -720 && tzMinutes.value <= 840)
const localHostTzMinutes = computed(() => {
  const raw = -new Date().getTimezoneOffset()
  return raw >= -720 && raw <= 840 ? raw : null
})
const timezoneOptions = computed(() => {
  const isZh = locale.value === 'zh'
  const options = STANDARD_TIMEZONES.map(([offset, zh, en]) => ({
    offset,
    label: `${formatTzOffset(offset)} · ${isZh ? zh : en}`,
  }))
  const extras = [rtcTimezone.value, tzMinutes.value, localHostTzMinutes.value]
  for (const extra of extras) {
    if (typeof extra === 'number' && extra >= -720 && extra <= 840 && !options.some(item => item.offset === extra)) {
      options.push({ offset: extra, label: `${formatTzOffset(extra)} (${extra} min)` })
    }
  }
  return options.sort((a, b) => a.offset - b.offset)
})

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

watch(rtcTimezone, (value, previous) => {
  if (typeof value !== 'number') {
    tzConfigured.value = false
    return
  }
  if (!tzConfigured.value || previous !== value) {
    tzMinutes.value = value
    tzConfigured.value = true
  }
}, { immediate: true })

function formatTzOffset(minutes: number): string {
  const sign = minutes < 0 ? '-' : '+'
  const abs = Math.abs(minutes)
  const h = String(Math.floor(abs / 60)).padStart(2, '0')
  const m = String(abs % 60).padStart(2, '0')
  return `UTC${sign}${h}:${m}`
}

function formatTime(ms: number, offsetMinutes = 0) {
  if (ms <= 0) return '—'
  const formatter = new Intl.DateTimeFormat(intlLocale.value, {
    dateStyle: 'medium',
    timeStyle: 'medium',
    timeZone: 'UTC',
  })
  const suffix = offsetMinutes === 0 ? 'UTC' : formatTzOffset(offsetMinutes)
  return `${formatter.format(ms + offsetMinutes * 60_000)} ${suffix}`
}

function toggle(bit: number) {
  sources.value ^= bit
}
</script>

<template>
  <section class="panel">
    <header class="panel-header">
      <h2 class="panel-title">{{ copy.rtc.title }}</h2>
      <button v-if="rtc" type="button" class="btn btn-sm" :disabled="rtcBusy || rtcDisabled" @click="syncRtc">
        {{ copy.rtc.sync }}
      </button>
    </header>
    <div class="panel-body rtc-body">
      <p v-if="rtcError" class="banner banner-warning" role="alert">{{ copy.rtc.operationError }} · {{ rtcError }}</p>
      <p v-if="rtc === null" class="muted">{{ copy.rtc.unsupported }}</p>
      <p v-else-if="rtc === undefined && !rtcError" class="muted">{{ copy.rtc.loading }}</p>
      <div v-else-if="rtc" class="setting-list">
        <div v-if="typeof rtcEnabled === 'boolean'" class="setting-row">
          <div class="setting-info">
            <strong id="rtc-master-enabled-label">{{ copy.rtc.enabled }}</strong>
            <span>{{ copy.rtc.enabledHint }}</span>
          </div>
          <button
            type="button"
            role="switch"
            class="switch"
            aria-labelledby="rtc-master-enabled-label"
            :aria-checked="rtcEnabled"
            :disabled="rtcBusy"
            @click="setRtcEnabled(!rtcEnabled)"
          ><span class="switch-thumb"></span></button>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <strong>{{ copy.rtc.status }}</strong>
            <span>{{ rtcDisabled ? copy.rtc.disabledStatus : rtc.valid ? copy.rtc.valid : copy.rtc.invalid }}</span>
          </div>
          <span class="mono">{{ !rtcDisabled && rtc.valid ? formatTime(rtc.utcMs) : '—' }}</span>
        </div>
        <div v-if="typeof rtcTimezone === 'number' && !rtcDisabled && rtc.valid" class="setting-row">
          <div class="setting-info">
            <strong>{{ copy.rtc.deviceLocalTime }}</strong>
          </div>
          <span class="mono">{{ formatTime(rtc.utcMs, rtcTimezone) }}</span>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <strong>{{ copy.rtc.lastSync }}</strong>
          </div>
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
            <strong>{{ copy.rtc.sources }}</strong>
            <span>{{ copy.rtc.sourceHelp }}</span>
          </div>
          <div class="rtc-sources">
            <label v-for="[bit, label] in labels" :key="bit">
              <input type="checkbox" :checked="Boolean(sources & bit)" :disabled="rtcBusy || rtcDisabled" @change="toggle(bit)" />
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
            :disabled="rtcBusy || rtcDisabled"
            @click="toggle(RTC_SOURCE.BOOT_NTP)"
          ><span class="switch-thumb"></span></button>
        </div>
        <div
          v-if="!rtcDisabled && bootNtpWifiNote"
          :class="bootNtpWifiNote.warn ? 'banner banner-warning rtc-wifi-note' : 'rtc-note'"
          :role="bootNtpWifiNote.warn ? 'status' : undefined"
        >
          {{ bootNtpWifiNote.text }}
        </div>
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
            :disabled="rtcBusy || rtcDisabled"
            @click="toggle(RTC_SOURCE.APP_BOOT_SCREEN)"
          ><span class="switch-thumb"></span></button>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <label for="rtc-interval"><strong>{{ copy.rtc.interval }}</strong></label>
          </div>
          <div class="rtc-interval-controls">
            <div class="segmented rtc-presets" role="group" :aria-label="copy.rtc.interval">
              <button v-for="days in [1, 3, 7, 30]" :key="days" type="button" :aria-pressed="interval === days * 86400" :disabled="rtcBusy || rtcDisabled" @click="interval = days * 86400">
                {{ days }} {{ copy.rtc.days }}
              </button>
            </div>
            <input id="rtc-interval" v-model.number="interval" class="input mono" type="number" min="60" max="2592000" step="1" :disabled="rtcBusy || rtcDisabled" />
            <button
              type="button"
              class="btn btn-sm btn-primary"
              :disabled="rtcBusy || rtcDisabled || !dirty || !Number.isInteger(interval) || interval < 60 || interval > 2592000"
              @click="configureRtc(sources, interval)"
            >
              {{ copy.rtc.save }}
            </button>
          </div>
        </div>
        <div v-if="typeof rtcTimezone === 'number'" class="setting-row">
          <div class="setting-info">
            <label for="rtc-timezone"><strong>{{ copy.rtc.timezone }}</strong></label>
            <span>{{ copy.rtc.timezoneHint }}</span>
          </div>
          <div class="rtc-tz-controls">
            <select id="rtc-timezone" v-model.number="tzMinutes" class="select rtc-tz-select" :disabled="rtcBusy">
              <option v-for="option in timezoneOptions" :key="option.offset" :value="option.offset">
                {{ option.label }}
              </option>
            </select>
            <button
              v-if="localHostTzMinutes !== null"
              type="button"
              class="btn btn-sm"
              :disabled="rtcBusy || tzMinutes === localHostTzMinutes"
              @click="tzMinutes = localHostTzMinutes"
            >
              {{ copy.rtc.timezoneUseLocal }}
            </button>
            <button
              type="button"
              class="btn btn-sm btn-primary"
              :disabled="rtcBusy || !tzDirty || !tzValid"
              @click="setRtcTimezone(tzMinutes)"
            >
              {{ copy.rtc.timezoneSave }}
            </button>
          </div>
        </div>
      </div>
    </div>
  </section>
</template>

<style scoped>
.rtc-body {
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.rtc-sources {
  display: flex;
  flex-wrap: wrap;
  gap: 10px 14px;
  justify-content: flex-end;
}
.rtc-sources label {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 13px;
  cursor: pointer;
}
.rtc-interval-controls,
.rtc-tz-controls {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  justify-content: flex-end;
}
#rtc-interval { width: 7rem; }
.rtc-tz-select {
  min-width: 14rem;
  max-width: 20rem;
}
.rtc-presets { flex-wrap: wrap; }
.rtc-note {
  padding: 8px 0;
  font-size: 12px;
  color: var(--text-muted);
  border-bottom: 1px solid var(--border-subtle);
}
.rtc-wifi-note {
  margin: 8px 0;
  font-size: 12.5px;
}
@media (max-width: 700px) {
  .setting-row { flex-wrap: wrap; }
  .rtc-sources,
  .rtc-interval-controls,
  .rtc-tz-controls { justify-content: flex-start; }
}
</style>
