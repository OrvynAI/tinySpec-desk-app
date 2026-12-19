<script setup lang="ts">
import {
  Activity,
  ChevronDown,
  Download,
  Pause,
  Play,
  Sun,
  Thermometer,
  Waves,
} from '@lucide/vue'
import { computed, ref } from 'vue'
import MeasurementChart from '../components/MeasurementChart.vue'
import { useAppearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useSpectrumDisplay } from '../composables/useSpectrumDisplay'
import { useToast } from '../composables/useToast'
import { xyToCssColor } from '../services/chromaticityLocus'
import { downloadTextFile, type MetricKind } from '../services/desktop'

const { theme } = useAppearance()
const { copy, formatNumber, formatFixed } = useI18n()
const toast = useToast()
const {
  activeView,
  connected,
  spectrum,
  heldFrame,
  visibleFrame,
  stale,
  spectrumPoints,
  rawPoints,
  peakWavelengthNm,
  metrics,
  colorData,
  illuminanceLux,
  illuminanceSource,
  alsData,
  uvData,
  flickerData,
  instrument,
  toggleHold,
} = useInstrument()

const { showNir } = useSpectrumDisplay()
const selectedChartTab = ref<'spectrum' | 'raw'>('spectrum')
const rawFallback = computed(() => Boolean(visibleFrame.value && !spectrumPoints.value.length))
const chartTab = computed({
  get: () => showNir.value || rawFallback.value ? 'raw' : selectedChartTab.value,
  set: tab => { selectedChartTab.value = tab },
})
const displayedPeak = computed(() => {
  if (chartTab.value === 'spectrum') return peakWavelengthNm.value
  if (visibleFrame.value?.flags && (visibleFrame.value.flags & 1)) return null
  const peak = rawPoints.value.reduce<[number, number] | null>(
    (best, point) => !best || point[1] > best[1] ? point : best, null,
  )
  return peak && peak[1] > 0 ? peak[0] : null
})
const tableOpen = ref(false)

function metricStatusText(kind: MetricKind): string {
  const m = metrics.value[kind]
  if (!m) return ''
  if (m.state === 'unsupported' || (m.state === 'sensorError' && m.code === -2)) {
    return copy.value.status.unsupported
  }
  if (m.state === 'sensorError') {
    return m.code === -6 ? copy.value.status.stale : `${copy.value.status.sensorError} (${m.code})`
  }
  return m.flags & 1 ? copy.value.status.saturated : ''
}

const flickerStatusText = computed(() => {
  const err = metricStatusText('flicker')
  if (err) return err
  if (flickerData.value?.legacyStatus != null) return copy.value.metrics.legacyStatus
  const st = flickerData.value?.status
  if (st == null) return ''
  return st === 0 ? copy.value.metrics.estimated : (copy.value.metrics.flickerStates[st] ?? copy.value.status.unsupported)
})

const swatchColor = computed(() => {
  const xy = colorData.value?.xy
  return xy ? xyToCssColor(xy[0], xy[1]) : null
})

const signalBadgeTone = computed(() => {
  if (heldFrame.value) return 'badge-accent'
  if (stale.value) return 'badge-warning'
  if (spectrum.value) return 'badge-success'
  return ''
})

const signalLabel = computed(() => {
  if (heldFrame.value) return copy.value.status.held
  if (stale.value) return copy.value.status.stale
  if (spectrum.value) return copy.value.status.live
  if (connected.value) return copy.value.status.waiting
  return copy.value.status.idle
})

function exportJson() {
  const frame = visibleFrame.value
  if (!frame) return
  const payload = {
    schema: 'tinyspec.snapshot.v1',
    exportedAt: new Date().toISOString(),
    held: Boolean(heldFrame.value),
    device: instrument.value ?? null,
    spectrum: {
      source: 'device-reported',
      timestampMs: frame.timestampMs,
      integrationUs: frame.integrationUs,
      gainMilli: frame.gainMilli,
      flags: frame.flags,
      rawChannels: rawPoints.value.map(([wavelengthNm, counts]) => ({ wavelengthNm, counts })),
      relativeSpectrum: frame.relativeSpectrum ?? null,
    },
    metrics: metrics.value,
  }
  downloadTextFile(
    `tinyspec-frame-${frame.timestampMs}.json`,
    JSON.stringify(payload, null, 2),
    'application/json',
  )
  toast.success(copy.value.spectrum.exported)
}

function exportCsv() {
  const frame = visibleFrame.value
  if (!frame) return
  const isRaw = chartTab.value === 'raw'
  if (!isRaw && !spectrumPoints.value.length) return
  const rows = isRaw
    ? ['wavelength_nm,raw_counts', ...rawPoints.value.map(([nm, c]) => `${nm},${c}`)]
    : ['wavelength_nm,relative_intensity', ...spectrumPoints.value.map(([nm, v]) => `${nm},${v.toFixed(6)}`)]
  downloadTextFile(
    `tinyspec-${isRaw ? 'raw' : 'spectrum'}-${frame.timestampMs}.csv`,
    rows.join('\n'),
    'text/csv;charset=utf-8',
  )
  toast.success(copy.value.spectrum.exported)
}
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.spectrum }}</h1>
        <p>{{ copy.viewDescriptions.spectrum }}</p>
      </div>
    </div>

    <!-- Core 4 KPI telemetry strip -->
    <section class="kpi-grid" :aria-label="copy.views.spectrum">
      <article class="kpi-card">
        <div class="kpi-label">
          <span class="kpi-label-left">
            <Sun :size="14" aria-hidden="true" />
            {{ copy.metrics.illuminance }}
          </span>
          <span v-if="illuminanceSource" class="badge">
            {{ illuminanceSource === 'tcs' ? 'TCS3448' : 'LTR390' }}
          </span>
        </div>
        <div class="kpi-value">
          {{ formatNumber(illuminanceLux, 1) }}<span v-if="illuminanceLux != null" class="kpi-unit">lx</span>
        </div>
        <div class="kpi-meta">
          <span>
            {{
              illuminanceSource === 'tcs'
                ? copy.metrics.tcsLux
                : illuminanceSource === 'ltr'
                  ? copy.metrics.ltrLux
                  : metricStatusText('illuminance') || '—'
            }}
          </span>
          <span class="mono">ALS {{ alsData ? formatNumber(alsData.counts, 0) : '—' }}</span>
        </div>
      </article>

      <article class="kpi-card clickable" tabindex="0" @click="activeView = 'cie'" @keydown.enter="activeView = 'cie'">
        <div class="kpi-label">
          <span class="kpi-label-left">
            <Thermometer :size="14" aria-hidden="true" />
            {{ copy.metrics.cct }}
          </span>
          <span
            v-if="swatchColor"
            class="mini-swatch"
            :style="{ background: swatchColor }"
            :title="copy.cie.measuredColor"
          ></span>
        </div>
        <div class="kpi-value">
          {{ formatNumber(colorData?.cctK, 0) }}<span v-if="colorData?.cctK != null" class="kpi-unit">K</span>
        </div>
        <div class="kpi-meta">
          <span class="mono">
            <template v-if="colorData?.xy">
              x {{ formatFixed(colorData.xy[0], 4) }} · y {{ formatFixed(colorData.xy[1], 4) }}
            </template>
            <template v-else>{{ metricStatusText('color') || '—' }}</template>
          </span>
          <span v-if="colorData?.ra != null" class="badge badge-accent">
            Ra {{ formatNumber(colorData.ra, 1) }}
          </span>
        </div>
      </article>

      <article class="kpi-card clickable" tabindex="0" @click="activeView = 'uv'" @keydown.enter="activeView = 'uv'">
        <div class="kpi-label">
          <span class="kpi-label-left">
            <Waves :size="14" aria-hidden="true" />
            {{ copy.metrics.uv }}
          </span>
          <span v-if="uvData?.daylightUvi != null" class="badge badge-warning">
            UVI {{ formatNumber(uvData.daylightUvi, 1) }}
          </span>
        </div>
        <div class="kpi-value">
          {{ formatNumber(uvData?.counts, 0) }}<span v-if="uvData" class="kpi-unit">{{ copy.metrics.uvCounts }}</span>
        </div>
        <div class="kpi-meta">
          <span v-if="uvData" class="mono">
            {{ formatNumber(uvData.integrationUs / 1000, 1, ' ms') }} · {{ formatNumber(uvData.gainMilli / 1000, 1, '×') }}
          </span>
          <span v-else>{{ metricStatusText('ultraviolet') || '—' }}</span>
        </div>
      </article>

      <article class="kpi-card clickable" tabindex="0" @click="activeView = 'flicker'" @keydown.enter="activeView = 'flicker'">
        <div class="kpi-label">
          <span class="kpi-label-left">
            <Activity :size="14" aria-hidden="true" />
            {{ copy.metrics.flicker }}
          </span>
          <span v-if="flickerData?.modulationPercent != null" class="badge">
            {{ formatNumber(flickerData.modulationPercent, 1, '%') }}
          </span>
        </div>
        <div class="kpi-value">
          <template v-if="flickerData?.legacyStatus != null">
            0x{{ flickerData.legacyStatus.toString(16) }}
          </template>
          <template v-else>
            {{ formatNumber(flickerData?.frequencyHz, 1) }}<span v-if="flickerData?.frequencyHz != null" class="kpi-unit">Hz</span>
          </template>
        </div>
        <div class="kpi-meta">
          <span>{{ flickerStatusText || '—' }}</span>
        </div>
      </article>
    </section>

    <!-- Primary Spectral Workbench -->
    <section class="panel" aria-labelledby="workbench-title">
      <header class="panel-header">
        <div class="panel-title-group">
          <div class="panel-title">
            <h2 id="workbench-title">{{ copy.spectrum.title }}</h2>
            <span class="badge" :class="signalBadgeTone">
              <span class="status-dot"></span>
              {{ signalLabel }}
            </span>
            <span v-if="visibleFrame && (visibleFrame.flags & 1)" class="badge badge-warning">
              {{ copy.status.saturated }}
            </span>
          </div>
          <p class="panel-subtitle">
            <template v-if="chartTab === 'spectrum'">{{ copy.spectrum.firmwareEstimate }}</template>
            <template v-else>{{ copy.spectrum.deviceReported }} · {{ rawFallback ? copy.spectrum.noEstimate : showNir ? copy.spectrum.nirRangeNote : copy.spectrum.nirNote }}</template>
          </p>
        </div>

        <div class="panel-actions">
          <div class="segmented" role="tablist">
            <button
              type="button"
              role="tab"
              :aria-selected="chartTab === 'spectrum'"
              :disabled="showNir || rawFallback"
              @click="chartTab = 'spectrum'"
            >{{ copy.spectrum.instrumentSpd }}</button>
            <button
              type="button"
              role="tab"
              :aria-selected="chartTab === 'raw'"
              :disabled="showNir"
              @click="chartTab = 'raw'"
            >{{ copy.spectrum.rawChannels }}</button>
          </div>

          <button
            type="button"
            class="btn btn-sm"
            :class="heldFrame ? 'btn-soft' : ''"
            :disabled="!spectrum && !heldFrame"
            :aria-pressed="Boolean(heldFrame)"
            @click="toggleHold"
          >
            <component :is="heldFrame ? Play : Pause" :size="13" aria-hidden="true" />
            {{ heldFrame ? copy.spectrum.resume : copy.spectrum.hold }}
          </button>

          <button type="button" class="btn btn-sm" :disabled="!visibleFrame || (chartTab === 'spectrum' && !spectrumPoints.length)" @click="exportCsv">
            <Download :size="13" aria-hidden="true" />
            CSV
          </button>
          <button type="button" class="btn btn-sm" :disabled="!visibleFrame" @click="exportJson">
            <Download :size="13" aria-hidden="true" />
            JSON
          </button>
        </div>
      </header>

      <div class="plot-well">
        <MeasurementChart
          v-if="chartTab === 'spectrum'"
          kind="firmwareSpectrum"
          :points="spectrumPoints"
          :peak-nm="peakWavelengthNm"
          :theme="theme"
          :x-label="copy.spectrum.wavelength"
          :y-label="copy.spectrum.relativeIntensity"
        />
        <MeasurementChart
          v-else
          :kind="showNir || rawFallback ? 'rawSpectrum' : 'raw'"
          :points="rawPoints"
          :peak-nm="showNir || rawFallback ? displayedPeak : null"
          :theme="theme"
          :x-label="copy.spectrum.nominalWavelength"
          :y-label="copy.spectrum.counts"
        />

        <div
          v-if="(chartTab === 'spectrum' && !spectrumPoints.length) || (chartTab === 'raw' && !rawPoints.length)"
          class="plot-overlay"
          role="status"
        >
          <div class="plot-overlay-card">
            <strong>
              {{
                visibleFrame
                  ? copy.spectrum.noEstimate
                  : connected
                    ? copy.spectrum.waitingSpectrum
                    : copy.status.idle
              }}
            </strong>
            <p v-if="!connected">{{ copy.spectrum.idleSpectrum }}</p>
          </div>
        </div>
      </div>

      <!-- Frame Telemetry Strip -->
      <dl class="telemetry-strip">
        <div class="telemetry-cell">
          <dt>{{ copy.spectrum.peakWavelength }}</dt>
          <dd class="mono">{{ displayedPeak != null ? `${displayedPeak} nm` : '—' }}</dd>
        </div>
        <div class="telemetry-cell">
          <dt>{{ copy.spectrum.exposure }}</dt>
          <dd class="mono">{{ visibleFrame ? formatNumber(visibleFrame.integrationUs / 1000, 2, ' ms') : '—' }}</dd>
        </div>
        <div class="telemetry-cell">
          <dt>{{ copy.spectrum.gain }}</dt>
          <dd class="mono">{{ visibleFrame ? formatNumber(visibleFrame.gainMilli / 1000, 2, '×') : '—' }}</dd>
        </div>
        <div class="telemetry-cell">
          <dt>{{ copy.spectrum.channels }}</dt>
          <dd class="mono">{{ visibleFrame ? visibleFrame.counts.length : '—' }}</dd>
        </div>
        <div class="telemetry-cell">
          <dt>{{ copy.spectrum.deviceTime }}</dt>
          <dd class="mono">{{ visibleFrame ? formatNumber(visibleFrame.timestampMs, 0, ' ms') : '—' }}</dd>
        </div>
      </dl>

      <!-- Accessible Numeric Table -->
      <details
        v-if="(chartTab === 'spectrum' ? spectrumPoints.length : rawPoints.length) > 0"
        class="data-disclosure"
        :open="tableOpen"
        @toggle="tableOpen = ($event.currentTarget as HTMLDetailsElement).open"
      >
        <summary>
          <span>
            {{ chartTab === 'spectrum' ? copy.spectrum.tableTitle : copy.spectrum.rawTableTitle }}
            · {{ chartTab === 'spectrum' ? spectrumPoints.length : rawPoints.length }} {{ copy.spectrum.sampleCountUnit }}
          </span>
          <ChevronDown :size="15" :class="{ rotated: tableOpen }" aria-hidden="true" />
        </summary>
        <div v-if="tableOpen" class="table-scroll">
          <table class="data-table">
            <thead>
              <tr>
                <th scope="col">
                  {{ chartTab === 'spectrum' ? copy.spectrum.wavelength : copy.spectrum.nominalWavelength }}
                </th>
                <th scope="col">
                  {{ chartTab === 'spectrum' ? copy.spectrum.relativeIntensity : copy.spectrum.counts }}
                </th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="[nm, val] in (chartTab === 'spectrum' ? spectrumPoints : rawPoints)"
                :key="nm"
              >
                <td>{{ nm }}</td>
                <td>{{ chartTab === 'spectrum' ? formatFixed(val, 4) : formatNumber(val, 0) }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </details>
    </section>
  </div>
</template>

<style scoped>
.mini-swatch {
  width: 14px;
  height: 14px;
  border-radius: 50%;
  border: 1px solid var(--border-strong);
  flex: none;
}

.telemetry-strip {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.telemetry-cell {
  padding: 10px 14px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.telemetry-cell + .telemetry-cell {
  border-left: 1px solid var(--border-subtle);
}

.telemetry-cell dt {
  font-size: 11px;
  color: var(--text-muted);
}

.telemetry-cell dd {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}

.rotated {
  transform: rotate(180deg);
}

@media (max-width: 780px) {
  .telemetry-strip {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .telemetry-cell + .telemetry-cell {
    border-left: 0;
  }
  .telemetry-cell {
    border-bottom: 1px solid var(--border-subtle);
  }
}
</style>
