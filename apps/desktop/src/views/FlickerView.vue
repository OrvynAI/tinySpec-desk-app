<script setup lang="ts">
import { AudioLines, ChevronDown } from '@lucide/vue'
import { computed, onActivated, ref, watch } from 'vue'
import EmptyDeviceState from '../components/EmptyDeviceState.vue'
import MeasurementChart from '../components/MeasurementChart.vue'
import { useAppearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { SAMPLING_MASK } from '../services/desktop'

const { theme } = useAppearance()
const { copy, formatNumber } = useI18n()
const {
  connected,
  flickerFrame,
  flickerData,
  waveform,
  waveformBusy,
  waveformError,
  syncingPage,
  captureWaveform,
  ensureBackgroundSampling,
} = useInstrument()

const tableOpen = ref(false)
let syncSeq = 0

async function syncAndCapture(auto = false) {
  if (!connected.value) return
  const ticket = ++syncSeq
  const justEnabled = await ensureBackgroundSampling(SAMPLING_MASK.FLICKER)
  if (justEnabled) {
    await new Promise(resolve => setTimeout(resolve, 750))
  }
  if (ticket !== syncSeq || !connected.value) return
  if (!auto || !waveform.value) {
    await captureWaveform()
  }
}

watch(connected, (isConn) => {
  syncSeq += 1
  if (isConn) void syncAndCapture(true)
})

onActivated(() => {
  if (connected.value) void syncAndCapture(true)
})

const waveformPoints = computed<[number, number][]>(() =>
  waveform.value?.counts.map((count, index) => [index + 1, count]) ?? [],
)

const waveStats = computed(() => {
  const counts = waveform.value?.counts
  if (!counts?.length) return null
  let min = counts[0]
  let max = counts[0]
  for (const val of counts) {
    if (val < min) min = val
    if (val > max) max = val
  }
  return { min, max, p2p: max - min }
})

const statusLabel = computed(() => {
  const f = flickerData.value
  const frame = flickerFrame.value
  if (!f || !frame) return copy.value.status.pending
  if (frame.flags & 1) return copy.value.status.saturated
  if (f.legacyStatus != null) return `${copy.value.metrics.legacyStatus} (0x${f.legacyStatus.toString(16)})`
  if (f.status != null) return copy.value.metrics.flickerStates[f.status] ?? String(f.status)
  return copy.value.status.live
})
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.flicker }}</h1>
        <p>{{ copy.viewDescriptions.flicker }}</p>
      </div>
      <div v-if="connected" class="panel-actions">
        <span v-if="syncingPage" class="badge badge-accent">{{ copy.connection.syncingPage }}</span>
        <button
          type="button"
          class="btn btn-primary"
          :disabled="waveformBusy"
          @click="syncAndCapture(false)"
        >
          <AudioLines :size="14" aria-hidden="true" />
          {{ waveformBusy ? copy.flicker.readingWaveform : copy.flicker.captureWaveform }}
        </button>
      </div>
    </div>

    <EmptyDeviceState v-if="!connected" />

    <template v-else>

      <section class="kpi-grid">
        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.flicker.frequency }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(flickerData?.frequencyHz, 1) }}<span v-if="flickerData?.frequencyHz != null" class="kpi-unit">Hz</span>
          </div>
          <div class="kpi-meta"><span>{{ statusLabel }}</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.flicker.modulation }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(flickerData?.modulationPercent, 2) }}<span v-if="flickerData?.modulationPercent != null" class="kpi-unit">%</span>
          </div>
          <div class="kpi-meta"><span>{{ copy.flicker.peakEnergy }}: {{ formatNumber(flickerData?.peakEnergyPercent, 1, '%') }}</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.flicker.sampleRate }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(flickerData?.sampleRateHz, 0) }}<span v-if="flickerData?.sampleRateHz != null" class="kpi-unit">Hz</span>
          </div>
          <div class="kpi-meta"><span>{{ copy.flicker.sampleCount }}: {{ formatNumber(flickerData?.sampleCount, 0) }}</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.flicker.window }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(flickerData?.windowUs != null ? flickerData.windowUs / 1000 : null, 1) }}<span v-if="flickerData?.windowUs != null" class="kpi-unit">ms</span>
          </div>
          <div class="kpi-meta"><span class="mono">{{ formatNumber(flickerFrame?.timestampMs, 0, ' ms') }}</span></div>
        </article>
      </section>

      <!-- Raw Waveform Panel -->
      <section class="panel">
        <header class="panel-header">
          <div class="panel-title-group">
            <h2 class="panel-title">{{ copy.flicker.waveformTitle }}</h2>
            <p v-if="waveStats && waveform" class="panel-subtitle mono">
              {{ copy.flicker.sampleCount }}: {{ waveform.counts.length }} ·
              {{ copy.flicker.minMax }}: {{ waveStats.min }} / {{ waveStats.max }} ·
              {{ copy.flicker.peakToPeak }}: {{ waveStats.p2p }}
            </p>
          </div>
          <span v-if="waveform" class="badge mono">{{ formatNumber(waveform.timestampMs, 0, ' ms') }}</span>
        </header>

        <div v-if="waveformError" class="panel-body">
          <div class="banner banner-warning" role="status">{{ waveformError }}</div>
        </div>

        <div class="plot-well">
          <MeasurementChart
            kind="waveform"
            :points="waveformPoints"
            :theme="theme"
            :x-label="copy.flicker.sampleIndex"
            :y-label="copy.spectrum.counts"
          />
          <div v-if="!waveformPoints.length" class="plot-overlay">
            <div class="plot-overlay-card">
              <strong>{{ copy.flicker.captureWaveform }}</strong>
              <p>{{ copy.flicker.hint }}</p>
            </div>
          </div>
        </div>

        <details
          v-if="waveformPoints.length"
          class="data-disclosure"
          :open="tableOpen"
          @toggle="tableOpen = ($event.currentTarget as HTMLDetailsElement).open"
        >
          <summary>
            <span>{{ copy.flicker.tableTitle }} · {{ waveformPoints.length }}</span>
            <ChevronDown :size="15" :class="{ rotated: tableOpen }" aria-hidden="true" />
          </summary>
          <div v-if="tableOpen" class="table-scroll">
            <table class="data-table">
              <thead>
                <tr>
                  <th scope="col">{{ copy.flicker.sampleIndex }}</th>
                  <th scope="col">{{ copy.spectrum.counts }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="[idx, cnt] in waveformPoints" :key="idx">
                  <td>{{ idx }}</td>
                  <td>{{ formatNumber(cnt, 0) }}</td>
                </tr>
              </tbody>
            </table>
          </div>
        </details>
      </section>
    </template>
  </div>
</template>

<style scoped>
.rotated {
  transform: rotate(180deg);
}
</style>
