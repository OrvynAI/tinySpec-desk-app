<script setup lang="ts">
import { computed } from 'vue'
import EmptyDeviceState from '../components/EmptyDeviceState.vue'
import MeasurementChart from '../components/MeasurementChart.vue'
import { useAppearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { xyToCssColor } from '../services/chromaticityLocus'

const { theme } = useAppearance()
const { copy, formatNumber, formatFixed } = useI18n()
const { connected, colorFrame, colorData } = useInstrument()

const ciePoints = computed<[number, number][]>(() =>
  colorData.value?.xy ? [colorData.value.xy] : [],
)

const swatchColor = computed(() => {
  const xy = colorData.value?.xy
  return xy ? xyToCssColor(xy[0], xy[1]) : null
})

const planckDuv = computed(() => {
  const micro = colorData.value?.planckDistanceMicro
  return micro == null ? null : micro / 1e6
})
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.cie }}</h1>
        <p>{{ copy.viewDescriptions.cie }}</p>
      </div>
    </div>

    <EmptyDeviceState v-if="!connected" />

    <div v-else class="split-layout">
      <section class="panel">
        <header class="panel-header">
          <div class="panel-title-group">
            <h2 class="panel-title">{{ copy.cie.diagramTitle }}</h2>
            <p class="panel-subtitle">{{ copy.cie.diagramSub }}</p>
          </div>
          <span v-if="colorData?.xy" class="badge badge-accent mono">
            ({{ formatFixed(colorData.xy[0], 4) }}, {{ formatFixed(colorData.xy[1], 4) }})
          </span>
        </header>
        <div class="plot-well">
          <MeasurementChart
            kind="chromaticity"
            :points="ciePoints"
            :theme="theme"
            x-label="CIE x"
            y-label="CIE y"
          />
        </div>
        <footer class="diagram-footer">
          {{ copy.cie.planckianNote }}
        </footer>
      </section>

      <div class="view-stack">
        <section class="panel">
          <header class="panel-header">
            <h2 class="panel-title">{{ copy.cie.measuredColor }}</h2>
          </header>
          <div class="panel-body swatch-stage">
            <div
              class="swatch-preview"
              :style="{ background: swatchColor ?? 'var(--bg-surface-alt)' }"
            ></div>
            <div class="swatch-meta">
              <strong class="mono">{{ formatNumber(colorData?.cctK, 0, ' K') }}</strong>
              <span class="mono">
                {{
                  colorData?.xy
                    ? `x = ${formatFixed(colorData.xy[0], 4)} · y = ${formatFixed(colorData.xy[1], 4)}`
                    : copy.status.pending
                }}
              </span>
            </div>
          </div>
        </section>

        <section class="panel">
          <header class="panel-header">
            <h2 class="panel-title">{{ copy.cie.readoutsTitle }}</h2>
          </header>
          <div class="panel-body">
            <dl class="kv-list">
              <div class="kv-row">
                <dt>CIE x</dt>
                <dd>{{ colorData?.xy ? formatFixed(colorData.xy[0], 5) : '—' }}</dd>
              </div>
              <div class="kv-row">
                <dt>CIE y</dt>
                <dd>{{ colorData?.xy ? formatFixed(colorData.xy[1], 5) : '—' }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.metrics.cct }}</dt>
                <dd>{{ formatNumber(colorData?.cctK, 0, ' K') }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.cie.duvEstimate }}</dt>
                <dd>{{ planckDuv != null ? formatFixed(planckDuv, 5) : '—' }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.metrics.ra }}</dt>
                <dd>{{ formatNumber(colorData?.ra, 1) }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.cie.calibrationId }}</dt>
                <dd>{{ colorData?.calibrationId ?? '—' }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.spectrum.deviceTime }}</dt>
                <dd>{{ formatNumber(colorFrame?.timestampMs, 0, ' ms') }}</dd>
              </div>
            </dl>
          </div>
        </section>
      </div>
    </div>
  </div>
</template>

<style scoped>
.diagram-footer {
  padding: 10px 16px;
  font-size: 12px;
  color: var(--text-muted);
  border-top: 1px solid var(--border-subtle);
}

.swatch-stage {
  display: flex;
  align-items: center;
  gap: 14px;
}

.swatch-preview {
  width: 56px;
  height: 56px;
  border-radius: var(--radius-md);
  border: 1px solid var(--border-default);
  flex: none;
  box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.25);
}

.swatch-meta {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}

.swatch-meta strong {
  font-size: 20px;
  font-weight: 700;
}

.swatch-meta span {
  font-size: 12px;
  color: var(--text-muted);
}
</style>
