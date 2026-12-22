<script setup lang="ts">
import { Copy, Play, RefreshCw } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import MeasurementChart from '../components/MeasurementChart.vue'
import { useAppearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useToast } from '../composables/useToast'
import {
  decodeInstrumentSpectrum,
  decodePlantCache,
  decodeQualityCache,
  decodeSamplingStatus,
  queryDeviceRaw,
  type RuntimeQueryKind,
  type SamplingStatusData,
} from '../services/desktop'

const { theme } = useAppearance()
const { copy, formatNumber, formatFixed } = useI18n()
const toast = useToast()
const { connected, connectedWifiIp, colorFrame, colorData } = useInstrument()

const operations: RuntimeQueryKind[] = [
  'spectrum',
  'quality',
  'plant',
  'samplingStatus',
  'runtime',
  'app',
  'identity',
  'description',
  'boot',
  'board',
  'metrics',
  'backlight',
  'model',
  'settings',
  'raw',
  'uv',
  'ambient',
  'calibration',
  'usb',
  'key',
]

// Sampling scheduler card
const samplingStatus = ref<SamplingStatusData | null>(null)
const samplingBusy = ref(false)

// Protocol console card
const linkMode = ref<'session' | 'wifi'>('session')
const wifiIp = ref(connectedWifiIp.value ?? '192.168.4.1')
const selectedQuery = ref<RuntimeQueryKind>('spectrum')
const queryBusy = ref(false)
const queryError = ref('')
const queryResult = ref<DataView | null>(null)
const resultKind = ref<RuntimeQueryKind>('spectrum')

watch(connectedWifiIp, (ip) => {
  if (ip) wifiIp.value = ip
})

const colorDiagLabel = computed(() => {
  const c = colorData.value
  const f = colorFrame.value
  if (!connected.value) return copy.value.status.idle
  if (!c || !f) return copy.value.status.pending
  if (f.flags & 1) return copy.value.status.saturated
  if (c.diagnosticStatus != null) {
    return copy.value.metrics.colorStates[c.diagnosticStatus] ?? String(c.diagnosticStatus)
  }
  return copy.value.status.live
})

function formatDemandMask(mask: number): string {
  const names = ['Spectrum', 'UV', 'ALS', 'Flicker', 'P01'].filter((_, i) => mask & (1 << i))
  if (mask >>> 5) names.push(`0x${mask.toString(16)}`)
  return names.join(' / ') || copy.value.diagnostics.fields.none
}

async function fetchSamplingStatus() {
  if (!connected.value || samplingBusy.value) return
  samplingBusy.value = true
  try {
    const view = await queryDeviceRaw('samplingStatus', null)
    samplingStatus.value = decodeSamplingStatus(view)
  } catch (cause) {
    toast.error(String(cause))
  } finally {
    samplingBusy.value = false
  }
}

async function runProtocolQuery() {
  if (queryBusy.value) return
  queryBusy.value = true
  queryError.value = ''
  queryResult.value = null
  const kind = selectedQuery.value
  const targetIp = linkMode.value === 'wifi' ? wifiIp.value.trim() : null
  try {
    const view = await queryDeviceRaw(kind, targetIp)
    resultKind.value = kind
    queryResult.value = view
  } catch (cause) {
    queryError.value = String(cause)
  } finally {
    queryBusy.value = false
  }
}

const decodedSpectrumPoints = computed<[number, number][]>(() => {
  const view = queryResult.value
  if (!view) return []
  try {
    if (resultKind.value === 'spectrum') return decodeInstrumentSpectrum(view).points
    if (resultKind.value === 'plant') return decodePlantCache(view).points
  } catch {
    return []
  }
  return []
})

const decodedRows = computed<[string, string][]>(() => {
  const view = queryResult.value
  if (!view) return []
  try {
    if (resultKind.value === 'samplingStatus') {
      const s = decodeSamplingStatus(view)
      return [
        [copy.value.diagnostics.fields.deviceTime, formatNumber(s.timestampMs, 0, ' ms')],
        [copy.value.diagnostics.fields.appDemand, formatDemandMask(s.appMask)],
        [copy.value.diagnostics.fields.extDemand, formatDemandMask(s.externalMask)],
        [copy.value.diagnostics.fields.flashFlags, `0x${s.flashFlags.toString(16)}`],
        ['Spectrum cache', formatNumber(s.cacheTimesMs.spectrum, 0, ' ms')],
        ['UV cache', formatNumber(s.cacheTimesMs.uv, 0, ' ms')],
        ['ALS cache', formatNumber(s.cacheTimesMs.als, 0, ' ms')],
        ['Flicker cache', formatNumber(s.cacheTimesMs.flicker, 0, ' ms')],
        ['Flash cache', formatNumber(s.cacheTimesMs.flash, 0, ' ms')],
      ]
    }
    if (resultKind.value === 'spectrum') {
      const s = decodeInstrumentSpectrum(view)
      return [
        [copy.value.diagnostics.fields.deviceTime, formatNumber(s.timestampMs, 0, ' ms')],
        [copy.value.plant.modelId, formatNumber(s.modelId, 0)],
        [copy.value.diagnostics.fields.calibrationId, formatNumber(s.calibrationId, 0)],
      ]
    }
    if (resultKind.value === 'plant') {
      const p = decodePlantCache(view)
      return [
        [copy.value.diagnostics.fields.deviceTime, formatNumber(p.timestampMs, 0, ' ms')],
        ['PPFD', formatNumber(p.ppfd, 2, ' µmol/m²/s')],
        ['ePPFD', formatNumber(p.eppfd, 2, ' µmol/m²/s')],
        ['FR', formatNumber(p.fr, 2, ' µmol/m²/s')],
        ['B / G / R (%)', p.bluePct != null ? `${formatNumber(p.bluePct, 1)} / ${formatNumber(p.greenPct, 1)} / ${formatNumber(p.redPct, 1)}` : '—'],
        ['R:B', formatNumber(p.rbRatio, 3)],
        ['DLI (12h)', formatNumber(p.dli, 2)],
      ]
    }
    if (resultKind.value === 'quality') {
      const q = decodeQualityCache(view)
      return [
        [copy.value.diagnostics.fields.deviceTime, formatNumber(q.timestampMs, 0, ' ms')],
        ['Ra', formatNumber(q.ra, 2)],
        ['Mean Ri', formatNumber(q.meanRi, 2)],
        ['Duv', q.duv != null ? formatFixed(q.duv, 5) : '—'],
        ['EML', formatNumber(q.eml, 2, ' lx')],
        ['CS', formatNumber(q.cs, 4)],
        ['PPFD', formatNumber(q.ppfd, 2, ' µmol/m²/s')],
      ]
    }
    if (resultKind.value === 'app' && view.byteLength === 28) {
      return [
        ['App Version', `v${view.getUint32(16, true)}`],
        ['Runtime API', `0x${view.getUint32(20, true).toString(16)}`],
      ]
    }
    if (resultKind.value === 'runtime' && view.byteLength === 60) {
      const ver = new TextDecoder().decode(new Uint8Array(view.buffer, 28, 32)).split('\0')[0]
      return [['Runtime Version', ver]]
    }
    if (resultKind.value === 'backlight' && view.byteLength === 4) {
      return [['Backlight', `${formatNumber(view.getUint32(0, true) / 10, 1)}%`]]
    }
  } catch {
    return []
  }
  return []
})

const hexPayload = computed(() => {
  if (!queryResult.value) return ''
  return Array.from(new Uint8Array(queryResult.value.buffer), b => b.toString(16).padStart(2, '0')).join(' ')
})

async function copyHex() {
  if (!hexPayload.value) return
  try {
    await navigator.clipboard.writeText(hexPayload.value)
    toast.success(copy.value.diagnostics.copiedHex)
  } catch {
    toast.error('Clipboard unavailable')
  }
}
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.diagnostics }}</h1>
        <p>{{ copy.viewDescriptions.diagnostics }}</p>
      </div>
    </div>

    <div class="split-equal">
      <!-- Live Color Diagnostics -->
      <section class="panel">
        <header class="panel-header">
          <h2 class="panel-title">{{ copy.diagnostics.colorDiagTitle }}</h2>
          <span class="badge">{{ colorDiagLabel }}</span>
        </header>
        <div class="panel-body">
          <dl class="kv-list">
            <div class="kv-row">
              <dt>{{ copy.diagnostics.fields.selectedCounts }}</dt>
              <dd>{{ formatNumber(colorData?.selectedCounts, 0) }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.diagnostics.fields.planckDist }}</dt>
              <dd>{{ formatNumber(colorData?.planckDistanceMicro, 0) }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.diagnostics.fields.refDist }}</dt>
              <dd>{{ formatNumber(colorData?.referenceDistanceMicro, 0) }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.diagnostics.fields.refTemp }}</dt>
              <dd>{{ formatNumber(colorData?.referenceK, 0, ' K') }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.diagnostics.fields.calibrationId }}</dt>
              <dd>{{ colorData?.calibrationId ?? '—' }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.diagnostics.fields.frameFlags }}</dt>
              <dd>{{ colorFrame ? `0x${colorFrame.flags.toString(16).toUpperCase()}` : '—' }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.diagnostics.fields.deviceTime }}</dt>
              <dd>{{ formatNumber(colorFrame?.timestampMs, 0, ' ms') }}</dd>
            </div>
          </dl>
        </div>
      </section>

      <!-- Runtime Sampling Scheduler -->
      <section class="panel">
        <header class="panel-header">
          <h2 class="panel-title">{{ copy.diagnostics.samplingTitle }}</h2>
          <button
            type="button"
            class="btn btn-sm"
            :disabled="!connected || samplingBusy"
            @click="fetchSamplingStatus"
          >
            <RefreshCw :size="13" :class="{ spin: samplingBusy }" aria-hidden="true" />
            {{ copy.diagnostics.readSampling }}
          </button>
        </header>
        <div class="panel-body">
          <dl v-if="samplingStatus" class="kv-list">
            <div class="kv-row">
              <dt>{{ copy.diagnostics.fields.deviceTime }}</dt>
              <dd>{{ formatNumber(samplingStatus.timestampMs, 0, ' ms') }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.diagnostics.fields.appDemand }}</dt>
              <dd>{{ formatDemandMask(samplingStatus.appMask) }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.diagnostics.fields.extDemand }}</dt>
              <dd>{{ formatDemandMask(samplingStatus.externalMask) }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.diagnostics.fields.flashFlags }}</dt>
              <dd>0x{{ samplingStatus.flashFlags.toString(16) }}</dd>
            </div>
            <div class="kv-row">
              <dt>Spectrum / UV / ALS / Flicker (ms)</dt>
              <dd>
                {{ formatNumber(samplingStatus.cacheTimesMs.spectrum, 0) }} /
                {{ formatNumber(samplingStatus.cacheTimesMs.uv, 0) }} /
                {{ formatNumber(samplingStatus.cacheTimesMs.als, 0) }} /
                {{ formatNumber(samplingStatus.cacheTimesMs.flicker, 0) }}
              </dd>
            </div>
          </dl>
          <p v-else class="panel-subtitle">
            {{ connected ? copy.diagnostics.readSampling : copy.status.idle }}
          </p>
        </div>
      </section>
    </div>

    <!-- Protocol Console -->
    <section class="panel">
      <header class="panel-header">
        <div class="panel-title-group">
          <h2 class="panel-title">{{ copy.diagnostics.protocolTitle }}</h2>
          <p class="panel-subtitle">{{ copy.diagnostics.protocolSub }}</p>
        </div>
      </header>
      <div class="panel-body view-stack">
        <form class="query-form" @submit.prevent="runProtocolQuery">
          <label class="field">
            <span class="field-label">{{ copy.diagnostics.transportMode }}</span>
            <select v-model="linkMode" class="select">
              <option value="session">{{ copy.diagnostics.useSession }}</option>
              <option value="wifi">{{ copy.diagnostics.useWifi }}</option>
            </select>
          </label>

          <label v-if="linkMode === 'wifi'" class="field ip-field">
            <span class="field-label">{{ copy.updates.ipLabel }}</span>
            <input v-model="wifiIp" required class="input mono" autocomplete="off" />
          </label>

          <label class="field query-field">
            <span class="field-label">{{ copy.diagnostics.queryType }}</span>
            <select v-model="selectedQuery" class="select">
              <option v-for="op in operations" :key="op" :value="op">
                {{ copy.diagnostics.operations[op] }}
              </option>
            </select>
          </label>

          <button
            type="submit"
            class="btn btn-primary"
            :disabled="queryBusy || (linkMode === 'session' && !connected)"
          >
            <Play :size="13" aria-hidden="true" />
            {{ queryBusy ? copy.diagnostics.running : copy.diagnostics.runQuery }}
          </button>
        </form>

        <div v-if="queryError" class="banner banner-danger" role="alert">{{ queryError }}</div>

        <template v-if="queryResult">
          <div v-if="resultKind === 'spectrum' || resultKind === 'plant'" class="plot-well query-plot">
            <MeasurementChart
              v-if="decodedSpectrumPoints.length"
              kind="firmwareSpectrum"
              :points="decodedSpectrumPoints"
              :theme="theme"
              :x-label="copy.spectrum.wavelength"
              :y-label="copy.spectrum.relativeIntensity"
            />
            <p v-else class="panel-subtitle query-empty">{{ copy.diagnostics.noValidCache }}</p>
          </div>

          <dl v-if="decodedRows.length" class="kv-list">
            <div v-for="[key, val] in decodedRows" :key="key" class="kv-row">
              <dt>{{ key }}</dt>
              <dd>{{ val }}</dd>
            </div>
          </dl>

          <div class="hex-box">
            <div class="hex-head">
              <span>{{ copy.diagnostics.hexPayload }} · {{ queryResult.byteLength }} B</span>
              <button type="button" class="btn btn-xs btn-ghost" @click="copyHex">
                <Copy :size="12" aria-hidden="true" />
                {{ copy.diagnostics.copyHex }}
              </button>
            </div>
            <pre class="hex-pre mono">{{ hexPayload }}</pre>
          </div>
        </template>
      </div>
    </section>
  </div>
</template>

<style scoped>
.query-form {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 10px;
}

.ip-field {
  min-width: 170px;
}

.query-field {
  min-width: 240px;
  flex: 1;
}

.query-plot {
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-sm);
}

.query-empty {
  padding: 12px 10px 16px;
  text-align: center;
}

.hex-box {
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-sm);
  background: var(--bg-well);
  overflow: hidden;
}

.hex-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 6px 10px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 12px;
  font-weight: 560;
  color: var(--text-secondary);
}

.hex-pre {
  margin: 0;
  padding: 10px 12px;
  max-height: 180px;
  overflow: auto;
  font-size: 11.5px;
  line-height: 1.55;
  white-space: pre-wrap;
  word-break: break-all;
  color: var(--text-muted);
}
</style>
