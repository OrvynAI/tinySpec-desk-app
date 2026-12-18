<script setup lang="ts">
import {
  ArrowDown,
  ArrowUp,
  BatteryCharging,
  Download,
  HardDrive,
  Plus,
  RefreshCw,
  RotateCcw,
  SlidersHorizontal,
  Trash2,
  Wifi,
} from '@lucide/vue'
import { computed, onMounted, ref, watch } from 'vue'
import ConfirmDialog from '../components/ConfirmDialog.vue'
import EmptyDeviceState from '../components/EmptyDeviceState.vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useToast } from '../composables/useToast'
import {
  decodeWifiProfiles,
  decodeWords,
  downloadTextFile,
  requestManagement,
  type ManagementAction,
  type WifiProfile,
} from '../services/desktop'

const { copy, formatNumber } = useI18n()
const toast = useToast()
const { connected } = useInstrument()

type SettingsTab = 'display' | 'recorder' | 'wifi'
const activeTab = ref<SettingsTab>('display')

const busy = ref(false)
const supported = ref(0)
const settings = ref<number[] | null>(null)
const recorder = ref<number[] | null>(null)
const wifiProfiles = ref<WifiProfile[] | null>(null)
const wifiError = ref('')
const error = ref('')

// Editable local drafts for numeric / composite fields
const manualBacklight = ref(500)
const idleTimeout = ref(60)
const startupPage = ref(0)
const holdWindow = ref(400)
const pageOrder = ref<number[]>([])
const hiddenMask = ref(0)

// Recorder drafts
const interval = ref(30)
const flush = ref(8)
const recordingAccepted = ref(false)

// Wi-Fi form drafts
const wifiSsid = ref('')
const wifiPassword = ref('')

// Confirmation modals
const confirmResetOpen = ref(false)
const confirmStartOpen = ref(false)

let generation = 0

const UNSUPPORTED_WORD = 0xffffffff

const hasSettings = computed(() => Boolean(settings.value && (supported.value & 1)))
const hasRecorder = computed(() => Boolean(recorder.value && (supported.value & 2)))
const pageCount = computed(() => (settings.value?.[0] === 3 ? 8 : 10))

function fieldValue(field: number): number | null {
  const val = settings.value?.[field + 1]
  if (val === undefined || val === UNSUPPORTED_WORD) return null
  return val
}

function isFieldSupported(field: number): boolean {
  return fieldValue(field) !== null
}

function syncDrafts(words: number[]) {
  if (words[4] !== UNSUPPORTED_WORD) manualBacklight.value = words[4]
  if (words[5] !== UNSUPPORTED_WORD) idleTimeout.value = words[5]
  if (words[6] !== UNSUPPORTED_WORD) startupPage.value = words[6]
  if (words[8] !== UNSUPPORTED_WORD) holdWindow.value = words[8]
  if (words[13] !== UNSUPPORTED_WORD) hiddenMask.value = words[13]
  pageOrder.value = words.slice(15).filter(id => id !== UNSUPPORTED_WORD)
}

async function runOp(operation: (active: () => boolean) => Promise<void>, isWifi = false) {
  if (busy.value || !connected.value) return
  const ticket = generation
  const active = () => ticket === generation
  busy.value = true
  if (isWifi) wifiError.value = ''
  else error.value = ''
  try {
    await operation(active)
  } catch (cause) {
    if (active()) {
      const msg = String(cause)
      if (isWifi) wifiError.value = msg
      else error.value = msg
      toast.error(msg)
    }
  } finally {
    if (active()) busy.value = false
  }
}

async function loadSettingsData(active: () => boolean) {
  const words = decodeWords(await requestManagement({ action: 'settings' }), 25)
  if (!active()) return
  settings.value = words
  syncDrafts(words)
}

async function loadRecorderData(active: () => boolean) {
  const words = decodeWords(await requestManagement({ action: 'recorderStatus' }), 13)
  if (!active()) return
  recorder.value = words
  interval.value = words[0]
  flush.value = words[1]
}

async function loadWifiData(active: () => boolean) {
  try {
    const view = await requestManagement({ action: 'wifiProfiles' })
    if (!active()) return
    wifiProfiles.value = decodeWifiProfiles(view)
  } catch (cause) {
    if (active()) {
      wifiProfiles.value = null
      wifiError.value = String(cause)
    }
  }
}

function loadAll() {
  void runOp(async (active) => {
    const caps = decodeWords(await requestManagement({ action: 'capabilities' }), 3)
    if (!active()) return
    supported.value =
      ([3, 7].includes(caps[1]) ? caps[0] & 1 : 0) |
      (caps[2] === 1 ? caps[0] & 2 : 0)
    if (supported.value & 1) await loadSettingsData(active)
    if (supported.value & 2) await loadRecorderData(active)
    await loadWifiData(active)
  })
}

function saveSettingsAction(action: ManagementAction) {
  void runOp(async (active) => {
    const saved = decodeWords(await requestManagement(action), 25)
    await loadSettingsData(active)
    if (!active()) return
    if (saved.some((w, idx) => w !== settings.value?.[idx])) {
      throw new Error(copy.value.settings.readbackMismatch)
    }
    toast.success(copy.value.settings.savedVerified)
  })
}

function toggleBoolField(field: number) {
  const current = fieldValue(field)
  if (current === null) return
  saveSettingsAction({ action: 'setField', field, value: current ? 0 : 1 })
}

function setEnumField(field: number, val: number) {
  if (fieldValue(field) === val) return
  saveSettingsAction({ action: 'setField', field, value: val })
}

function toggleHiddenBit(pageId: number) {
  const next = hiddenMask.value ^ (1 << pageId)
  hiddenMask.value = next
  saveSettingsAction({ action: 'setField', field: 12, value: next })
}

function movePage(index: number, delta: -1 | 1) {
  const target = index + delta
  if (target < 0 || target >= pageOrder.value.length) return
  const next = [...pageOrder.value]
  ;[next[index], next[target]] = [next[target], next[index]]
  pageOrder.value = next
}

function savePageOrder() {
  if (pageOrder.value.length !== pageCount.value) return
  saveSettingsAction({ action: 'setPageOrder', order: pageOrder.value })
}

function confirmResetDefaults() {
  confirmResetOpen.value = false
  saveSettingsAction({ action: 'resetSettings' })
}

// Recorder operations
function saveRecorderConfig() {
  void runOp(async (active) => {
    const targetInterval = interval.value
    const targetFlush = flush.value
    await requestManagement({ action: 'configure', interval: targetInterval, flush: targetFlush })
    await loadRecorderData(active)
    if (!active()) return
    if (recorder.value?.[0] !== targetInterval || recorder.value?.[1] !== targetFlush) {
      throw new Error(copy.value.settings.readbackMismatch)
    }
    toast.success(copy.value.settings.recorderSaved)
  })
}

async function fetchAllRecorderRows(active: () => boolean) {
  const records: {
    bootId: number
    firstSlotMs: number
    sampleIndex: number
    intervalSeconds: number
    gainMilli: number
    integrationUs: number
    channels: number[]
  }[] = []
  let batch = 0
  let row = 0
  let secondHalf = false
  const expected = decodeWords(await requestManagement({ action: 'recorderStatus' }), 13)
  while (active()) {
    const data = await requestManagement({ action: 'readPage', batch, row, secondHalf })
    const header = decodeWords(data, 18)
    const count = header[12]
    if (count > 4 || data.byteLength !== 72 + count * 36) {
      throw new Error('Invalid recorder page length')
    }
    for (let frame = 0; frame < count; frame += 1) {
      records.push({
        bootId: header[13],
        firstSlotMs: header[14],
        sampleIndex: frame + (secondHalf ? 4 : 0),
        intervalSeconds: header[15],
        gainMilli: header[16],
        integrationUs: header[17],
        channels: Array.from({ length: 18 }, (_, i) => data.getUint16(72 + frame * 36 + i * 2, true)),
      })
    }
    if (records.length > expected[3]) throw new Error('Records changed during download')
    if (header[11]) break
    const sameCursor = batch === header[9] && row === header[10]
    if (sameCursor && (secondHalf || count !== 4)) throw new Error('Recorder cursor did not advance')
    secondHalf = sameCursor
    batch = header[9]
    row = header[10]
  }
  if (!active()) return null
  const finalStatus = decodeWords(await requestManagement({ action: 'recorderStatus' }), 13)
  if (!active()) return null
  if (records.length !== expected[3] || finalStatus[3] !== expected[3] || finalStatus[2] !== expected[2]) {
    throw new Error('Records changed during download')
  }
  return records
}

function downloadRecorder(format: 'json' | 'csv') {
  void runOp(async (active) => {
    const records = await fetchAllRecorderRows(active)
    if (!records) return
    if (format === 'json') {
      downloadTextFile(
        'tinyspec-records.json',
        JSON.stringify({ schema: 'tinyspec.recorder.v1', records }, null, 2),
        'application/json',
      )
    } else {
      const header = [
        'boot_id', 'first_slot_ms', 'sample_index', 'interval_s', 'gain_milli', 'integration_us',
        ...Array.from({ length: 18 }, (_, i) => `ch${i}`),
      ].join(',')
      const lines = records.map(r =>
        [r.bootId, r.firstSlotMs, r.sampleIndex, r.intervalSeconds, r.gainMilli, r.integrationUs, ...r.channels].join(','),
      )
      downloadTextFile('tinyspec-records.csv', [header, ...lines].join('\n'), 'text/csv;charset=utf-8')
    }
    toast.success(copy.value.settings.downloadedCount(records.length))
  })
}

function confirmStartRecording() {
  confirmStartOpen.value = false
  void runOp(async (active) => {
    await requestManagement({ action: 'start' })
    if (!active()) return
    recordingAccepted.value = true
    toast.success(copy.value.settings.recordingAccepted)
  })
}

// Wi-Fi operations
function refreshWifi() {
  void runOp(loadWifiData, true)
}

function saveWifi() {
  if (!wifiSsid.value.trim()) return
  void runOp(async (active) => {
    try {
      await requestManagement({
        action: 'saveWifiProfile',
        ssid: wifiSsid.value.trim(),
        password: wifiPassword.value,
      })
      await loadWifiData(active)
      if (active()) {
        wifiSsid.value = ''
        toast.success(copy.value.settings.wifiSavedToast)
      }
    } finally {
      wifiPassword.value = ''
    }
  }, true)
}

function removeWifi(profile: WifiProfile) {
  void runOp(async (active) => {
    await requestManagement({ action: 'removeWifiProfile', ssid: profile.bytes })
    await loadWifiData(active)
  }, true)
}

function connectSavedWifi() {
  void runOp(async (active) => {
    await requestManagement({ action: 'connectSavedWifi' })
    if (active()) toast.success(copy.value.settings.wifiConnectToast)
  }, true)
}

const recorderPercent = computed(() => {
  if (!recorder.value || !recorder.value[5]) return 0
  return Math.min(100, Math.round((recorder.value[3] / recorder.value[5]) * 100))
})

watch(connected, (isConn) => {
  generation += 1
  busy.value = false
  if (!isConn) {
    supported.value = 0
    settings.value = null
    recorder.value = null
    wifiProfiles.value = null
    wifiPassword.value = ''
    wifiSsid.value = ''
    wifiError.value = ''
    error.value = ''
  } else {
    recordingAccepted.value = false
    loadAll()
  }
})

onMounted(() => {
  if (connected.value && !settings.value && !recorder.value) {
    loadAll()
  }
})
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.settings }}</h1>
        <p>{{ copy.viewDescriptions.settings }}</p>
      </div>
      <div v-if="connected" class="panel-actions">
        <button type="button" class="btn" :disabled="busy" @click="loadAll">
          <RefreshCw :size="14" :class="{ spin: busy }" aria-hidden="true" />
          {{ busy ? copy.settings.reading : copy.settings.refresh }}
        </button>
      </div>
    </div>

    <EmptyDeviceState v-if="!connected" />

    <template v-else>
      <div class="settings-tabs">
        <div class="segmented" role="tablist">
          <button
            type="button"
            role="tab"
            :aria-selected="activeTab === 'display'"
            @click="activeTab = 'display'"
          >
            <SlidersHorizontal :size="13" aria-hidden="true" />
            {{ copy.settings.tabs.display }}
          </button>
          <button
            type="button"
            role="tab"
            :aria-selected="activeTab === 'recorder'"
            @click="activeTab = 'recorder'"
          >
            <HardDrive :size="13" aria-hidden="true" />
            {{ copy.settings.tabs.recorder }}
          </button>
          <button
            type="button"
            role="tab"
            :aria-selected="activeTab === 'wifi'"
            @click="activeTab = 'wifi'"
          >
            <Wifi :size="13" aria-hidden="true" />
            {{ copy.settings.tabs.wifi }}
          </button>
        </div>
      </div>

      <div v-if="error" class="banner banner-danger" role="alert">{{ error }}</div>

      <!-- TAB 1: DISPLAY & BEHAVIOR -->
      <template v-if="activeTab === 'display'">
        <div v-if="!hasSettings && !busy" class="banner banner-warning">
          {{ copy.settings.unsupportedSettings }}
        </div>

        <template v-if="hasSettings">
          <div class="split-equal">
            <!-- Screen & Readouts -->
            <section class="panel">
              <header class="panel-header">
                <h2 class="panel-title">{{ copy.settings.displayGroup }}</h2>
                <button
                  type="button"
                  class="btn btn-xs btn-danger"
                  :disabled="busy"
                  @click="confirmResetOpen = true"
                >
                  <RotateCcw :size="12" aria-hidden="true" />
                  {{ copy.settings.resetDefaults }}
                </button>
              </header>
              <div class="panel-body setting-list">
                <!-- Language -->
                <div v-if="isFieldSupported(9)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.language.title }}</strong>
                    <span>{{ copy.settings.fields.language.desc }}</span>
                  </div>
                  <div class="segmented">
                    <button
                      type="button"
                      :disabled="busy"
                      :aria-pressed="fieldValue(9) === 0"
                      @click="setEnumField(9, 0)"
                    >{{ copy.settings.langOptions[0] }}</button>
                    <button
                      type="button"
                      :disabled="busy"
                      :aria-pressed="fieldValue(9) === 1"
                      @click="setEnumField(9, 1)"
                    >{{ copy.settings.langOptions[1] }}</button>
                  </div>
                </div>

                <!-- Ra Source -->
                <div v-if="isFieldSupported(8)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.raSource.title }}</strong>
                    <span>{{ copy.settings.fields.raSource.desc }}</span>
                  </div>
                  <div class="segmented">
                    <button
                      type="button"
                      :disabled="busy"
                      :aria-pressed="fieldValue(8) === 0"
                      @click="setEnumField(8, 0)"
                    >{{ copy.settings.raOptions[0] }}</button>
                    <button
                      type="button"
                      :disabled="busy"
                      :aria-pressed="fieldValue(8) === 1"
                      @click="setEnumField(8, 1)"
                    >{{ copy.settings.raOptions[1] }}</button>
                  </div>
                </div>

                <!-- Startup Page -->
                <div v-if="isFieldSupported(5)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.startupPage.title }}</strong>
                    <span>{{ copy.settings.fields.startupPage.desc }}</span>
                  </div>
                  <div class="inline-action">
                    <select
                      v-model.number="startupPage"
                      class="select"
                      :disabled="busy"
                      @change="setEnumField(5, startupPage)"
                    >
                      <option
                        v-for="idx in pageCount"
                        :key="idx - 1"
                        :value="idx - 1"
                      >{{ idx - 1 }}. {{ copy.instrumentPages[idx - 1] ?? `Page ${idx - 1}` }}</option>
                    </select>
                  </div>
                </div>

                <!-- Boolean switches -->
                <div v-if="isFieldSupported(0)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.batteryPct.title }}</strong>
                    <span>{{ copy.settings.fields.batteryPct.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(0))"
                    @click="toggleBoolField(0)"
                  ><span class="switch-thumb"></span></button>
                </div>

                <div v-if="isFieldSupported(1)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.blueRatio.title }}</strong>
                    <span>{{ copy.settings.fields.blueRatio.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(1))"
                    @click="toggleBoolField(1)"
                  ><span class="switch-thumb"></span></button>
                </div>

                <div v-if="isFieldSupported(10)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.showChromaticity.title }}</strong>
                    <span>{{ copy.settings.fields.showChromaticity.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(10))"
                    @click="toggleBoolField(10)"
                  ><span class="switch-thumb"></span></button>
                </div>

                <div v-if="isFieldSupported(11)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.showDiagnostics.title }}</strong>
                    <span>{{ copy.settings.fields.showDiagnostics.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(11))"
                    @click="toggleBoolField(11)"
                  ><span class="switch-thumb"></span></button>
                </div>
              </div>
            </section>

            <!-- Backlight, Controls & Sleep -->
            <section class="panel">
              <header class="panel-header">
                <h2 class="panel-title">{{ copy.settings.interactionGroup }}</h2>
              </header>
              <div class="panel-body setting-list">
                <div v-if="isFieldSupported(2)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.autoBacklight.title }}</strong>
                    <span>{{ copy.settings.fields.autoBacklight.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(2))"
                    @click="toggleBoolField(2)"
                  ><span class="switch-thumb"></span></button>
                </div>

                <form
                  v-if="isFieldSupported(3)"
                  class="setting-row setting-row-stack"
                  @submit.prevent="saveSettingsAction({ action: 'setField', field: 3, value: manualBacklight })"
                >
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.manualBacklight.title }}</strong>
                    <span>{{ copy.settings.fields.manualBacklight.desc }}</span>
                  </div>
                  <div class="slider-row">
                    <input
                      v-model.number="manualBacklight"
                      type="range"
                      min="10"
                      max="1000"
                      step="10"
                      class="range"
                      :disabled="busy"
                    />
                    <input
                      v-model.number="manualBacklight"
                      type="number"
                      min="0"
                      max="1000"
                      class="input num-input mono"
                      :disabled="busy"
                    />
                    <button type="submit" class="btn btn-sm" :disabled="busy">{{ copy.settings.apply }}</button>
                  </div>
                </form>

                <form
                  v-if="isFieldSupported(4)"
                  class="setting-row"
                  @submit.prevent="saveSettingsAction({ action: 'setField', field: 4, value: idleTimeout })"
                >
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.idleTimeout.title }}</strong>
                    <span>{{ copy.settings.fields.idleTimeout.desc }}</span>
                  </div>
                  <div class="inline-action">
                    <input
                      v-model.number="idleTimeout"
                      type="number"
                      min="0"
                      class="input num-input mono"
                      :disabled="busy"
                    />
                    <button type="submit" class="btn btn-sm" :disabled="busy">{{ copy.settings.apply }}</button>
                  </div>
                </form>

                <form
                  v-if="isFieldSupported(7)"
                  class="setting-row"
                  @submit.prevent="saveSettingsAction({ action: 'setField', field: 7, value: holdWindow })"
                >
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.holdWindow.title }}</strong>
                    <span>{{ copy.settings.fields.holdWindow.desc }}</span>
                  </div>
                  <div class="inline-action">
                    <input
                      v-model.number="holdWindow"
                      type="number"
                      min="0"
                      class="input num-input mono"
                      :disabled="busy"
                    />
                    <button type="submit" class="btn btn-sm" :disabled="busy">{{ copy.settings.apply }}</button>
                  </div>
                </form>

                <div v-if="isFieldSupported(6)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.doubleClickMonitor.title }}</strong>
                    <span>{{ copy.settings.fields.doubleClickMonitor.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(6))"
                    @click="toggleBoolField(6)"
                  ><span class="switch-thumb"></span></button>
                </div>

                <div v-if="isFieldSupported(13)" class="setting-row">
                  <div class="setting-info">
                    <strong>{{ copy.settings.fields.batteryBootConfirm.title }}</strong>
                    <span>{{ copy.settings.fields.batteryBootConfirm.desc }}</span>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    class="switch"
                    :disabled="busy"
                    :aria-checked="Boolean(fieldValue(13))"
                    @click="toggleBoolField(13)"
                  ><span class="switch-thumb"></span></button>
                </div>
              </div>
            </section>
          </div>

          <!-- Pages Visibility & Reordering -->
          <section class="panel">
            <header class="panel-header">
              <div class="panel-title-group">
                <h2 class="panel-title">{{ copy.settings.pagesGroup }}</h2>
                <p class="panel-subtitle">{{ copy.settings.fields.pageOrder.desc }}</p>
              </div>
              <button
                type="button"
                class="btn btn-primary btn-sm"
                :disabled="busy || pageOrder.length !== pageCount"
                @click="savePageOrder"
              >
                {{ copy.settings.saveOrder }}
              </button>
            </header>
            <div class="panel-body split-equal">
              <!-- Hidden Pages Bitmask Visual Chips -->
              <div v-if="isFieldSupported(12)" class="sub-block">
                <div class="setting-info">
                  <strong>{{ copy.settings.fields.hiddenPages.title }}</strong>
                  <span>{{ copy.settings.fields.hiddenPages.desc }}</span>
                </div>
                <div class="chip-grid">
                  <button
                    v-for="idx in pageCount"
                    :key="idx - 1"
                    type="button"
                    class="page-chip"
                    :data-hidden="Boolean(hiddenMask & (1 << (idx - 1)))"
                    :disabled="busy"
                    @click="toggleHiddenBit(idx - 1)"
                  >
                    <span>{{ idx - 1 }}. {{ copy.instrumentPages[idx - 1] ?? `Page ${idx - 1}` }}</span>
                    <small>{{ (hiddenMask & (1 << (idx - 1))) ? copy.settings.hidden : copy.settings.visible }}</small>
                  </button>
                </div>
              </div>

              <!-- Reorderable Page Order List -->
              <div class="sub-block">
                <div class="setting-info">
                  <strong>{{ copy.settings.fields.pageOrder.title }}</strong>
                  <span>{{ copy.settings.fields.pageOrder.desc }}</span>
                </div>
                <ol class="order-list">
                  <li v-for="(pageId, idx) in pageOrder" :key="pageId" class="order-item">
                    <span class="order-pos mono">{{ idx + 1 }}</span>
                    <span class="order-name">
                      {{ copy.instrumentPages[pageId] ?? `Page ${pageId}` }}
                      <small class="mono">#{{ pageId }}</small>
                    </span>
                    <div class="order-btns">
                      <button
                        type="button"
                        class="btn btn-xs btn-ghost"
                        :disabled="busy || idx === 0"
                        :aria-label="copy.settings.moveUp"
                        @click="movePage(idx, -1)"
                      ><ArrowUp :size="13" /></button>
                      <button
                        type="button"
                        class="btn btn-xs btn-ghost"
                        :disabled="busy || idx === pageOrder.length - 1"
                        :aria-label="copy.settings.moveDown"
                        @click="movePage(idx, 1)"
                      ><ArrowDown :size="13" /></button>
                    </div>
                  </li>
                </ol>
              </div>
            </div>
          </section>
        </template>
      </template>

      <!-- TAB 2: AUTONOMOUS RECORDER -->
      <template v-else-if="activeTab === 'recorder'">
        <div v-if="!hasRecorder && !busy" class="banner banner-warning">
          {{ copy.settings.unsupportedRecorder }}
        </div>

        <template v-if="hasRecorder && recorder">
          <div v-if="recordingAccepted" class="banner banner-success" role="status">
            {{ copy.settings.recordingAccepted }}
          </div>

          <section class="panel">
            <header class="panel-header">
              <div class="panel-title-group">
                <h2 class="panel-title">{{ copy.settings.recorderStatusTitle }}</h2>
                <p class="panel-subtitle mono">
                  {{ copy.settings.storageUsed }}: {{ formatNumber(recorder[3], 0) }} / {{ formatNumber(recorder[5], 0) }} ({{ recorderPercent }}%)
                </p>
              </div>
              <div class="panel-actions">
                <button type="button" class="btn btn-sm" :disabled="busy" @click="downloadRecorder('csv')">
                  <Download :size="13" aria-hidden="true" />
                  {{ copy.settings.downloadCsv }}
                </button>
                <button type="button" class="btn btn-sm" :disabled="busy" @click="downloadRecorder('json')">
                  <Download :size="13" aria-hidden="true" />
                  {{ copy.settings.downloadJson }}
                </button>
                <button
                  type="button"
                  class="btn btn-sm btn-soft"
                  :disabled="busy || recordingAccepted"
                  @click="confirmStartOpen = true"
                >
                  <BatteryCharging :size="14" aria-hidden="true" />
                  {{ copy.settings.startRecording }}
                </button>
              </div>
            </header>

            <div class="panel-body view-stack">
              <div class="storage-bar">
                <div class="storage-fill" :style="{ width: `${recorderPercent}%` }"></div>
              </div>

              <form class="form-inline" @submit.prevent="saveRecorderConfig">
                <label class="field">
                  <span class="field-label">{{ copy.settings.recorderInterval }}</span>
                  <input v-model.number="interval" type="number" min="1" required class="input mono" :disabled="busy" />
                </label>
                <label class="field">
                  <span class="field-label">{{ copy.settings.recorderFlush }}</span>
                  <input v-model.number="flush" type="number" min="1" max="8" required class="input mono" :disabled="busy" />
                </label>
                <button type="submit" class="btn btn-primary" :disabled="busy">
                  {{ copy.settings.saveRecorder }}
                </button>
              </form>
            </div>
          </section>
        </template>
      </template>

      <!-- TAB 3: WI-FI PROFILES -->
      <template v-else-if="activeTab === 'wifi'">
        <div v-if="wifiError" class="banner banner-danger" role="alert">{{ wifiError }}</div>

        <div class="split-equal">
          <section class="panel">
            <header class="panel-header">
              <div class="panel-title-group">
                <h2 class="panel-title">{{ copy.settings.wifiSavedTitle }}</h2>
                <p class="panel-subtitle">{{ copy.settings.wifiSavedSub }}</p>
              </div>
              <div class="panel-actions">
                <button type="button" class="btn btn-xs" :disabled="busy" @click="refreshWifi">
                  <RefreshCw :size="12" :class="{ spin: busy }" aria-hidden="true" />
                </button>
                <button
                  v-if="wifiProfiles?.length"
                  type="button"
                  class="btn btn-sm btn-soft"
                  :disabled="busy"
                  @click="connectSavedWifi"
                >
                  {{ copy.settings.wifiConnectSaved }}
                </button>
              </div>
            </header>
            <div class="panel-body">
              <div v-if="wifiProfiles?.length" class="wifi-list">
                <div v-for="(profile, idx) in wifiProfiles" :key="profile.bytes.join(',')" class="wifi-card">
                  <span class="order-pos mono">{{ idx + 1 }}</span>
                  <strong class="wifi-ssid">{{ profile.name }}</strong>
                  <button
                    type="button"
                    class="btn btn-xs btn-danger"
                    :disabled="busy"
                    @click="removeWifi(profile)"
                  >
                    <Trash2 :size="12" aria-hidden="true" />
                    {{ copy.settings.wifiRemove }}
                  </button>
                </div>
              </div>
              <p v-else class="panel-subtitle">{{ copy.settings.wifiEmpty }}</p>
            </div>
          </section>

          <section class="panel">
            <header class="panel-header">
              <h2 class="panel-title">{{ copy.settings.wifiAddTitle }}</h2>
            </header>
            <form class="panel-body view-stack" @submit.prevent="saveWifi">
              <label class="field">
                <span class="field-label">{{ copy.settings.wifiSsid }}</span>
                <input
                  v-model="wifiSsid"
                  class="input"
                  maxlength="32"
                  required
                  autocomplete="off"
                  :disabled="busy"
                />
              </label>
              <label class="field">
                <span class="field-label">{{ copy.settings.wifiPassword }}</span>
                <input
                  v-model="wifiPassword"
                  type="password"
                  class="input"
                  maxlength="63"
                  autocomplete="new-password"
                  :disabled="busy"
                />
              </label>
              <div>
                <button type="submit" class="btn btn-primary" :disabled="busy || !wifiSsid.trim()">
                  <Plus :size="14" aria-hidden="true" />
                  {{ copy.settings.wifiSave }}
                </button>
              </div>
            </form>
          </section>
        </div>
      </template>
    </template>

    <ConfirmDialog
      :open="confirmResetOpen"
      :title="copy.settings.resetConfirmTitle"
      :body="copy.settings.resetConfirmBody"
      danger
      @cancel="confirmResetOpen = false"
      @confirm="confirmResetDefaults"
    />

    <ConfirmDialog
      :open="confirmStartOpen"
      :title="copy.settings.startConfirmTitle"
      :body="copy.settings.startConfirmBody"
      @cancel="confirmStartOpen = false"
      @confirm="confirmStartRecording"
    />
  </div>
</template>

<style scoped>
.settings-tabs {
  display: flex;
  align-items: center;
}

.setting-list {
  display: flex;
  flex-direction: column;
}

.setting-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 14px;
  padding: 11px 0;
  border-bottom: 1px solid var(--border-subtle);
}

.setting-row:first-child {
  padding-top: 0;
}

.setting-row:last-child {
  border-bottom: 0;
  padding-bottom: 0;
}

.setting-row-stack {
  flex-direction: column;
  align-items: stretch;
  gap: 8px;
}

.setting-info {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.setting-info strong {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}

.setting-info span {
  font-size: 11.5px;
  color: var(--text-muted);
}

.inline-action {
  display: flex;
  align-items: center;
  gap: 6px;
  flex: none;
}

.num-input {
  width: 82px;
}

.slider-row {
  display: flex;
  align-items: center;
  gap: 10px;
}

.range {
  flex: 1;
  accent-color: var(--accent);
}

.sub-block {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.chip-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 6px;
}

.page-chip {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  padding: 8px 10px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
  color: var(--text-primary);
  font-size: 12.5px;
  cursor: pointer;
  text-align: left;
  transition: border-color 0.14s ease, background-color 0.14s ease;
}

.page-chip:hover:not(:disabled) {
  border-color: var(--border-strong);
}

.page-chip small {
  font-size: 11px;
  color: var(--success);
}

.page-chip[data-hidden="true"] {
  background: var(--warning-soft);
  border-color: var(--warning-border);
  color: var(--warning);
}

.page-chip[data-hidden="true"] small {
  color: var(--warning);
}

.order-list {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.order-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 6px 8px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
}

.order-pos {
  width: 22px;
  height: 22px;
  border-radius: var(--radius-xs);
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  display: grid;
  place-items: center;
  font-size: 11.5px;
  font-weight: 650;
  color: var(--text-secondary);
  flex: none;
}

.order-name {
  flex: 1;
  font-size: 13px;
  font-weight: 560;
  display: flex;
  align-items: baseline;
  gap: 6px;
}

.order-name small {
  font-size: 11px;
  color: var(--text-muted);
}

.order-btns {
  display: flex;
  gap: 2px;
}

.storage-bar {
  height: 10px;
  border-radius: var(--radius-pill);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
  overflow: hidden;
}

.storage-fill {
  height: 100%;
  background: var(--accent);
  transition: width 0.25s ease;
}

.form-inline {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 12px;
}

.wifi-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.wifi-card {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 9px 10px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
}

.wifi-ssid {
  flex: 1;
  font-size: 13px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
