<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { init, use, type ComposeOption, type EChartsType } from 'echarts/core'
import { BarChart, LineChart, type BarSeriesOption, type LineSeriesOption } from 'echarts/charts'
import {
  GraphicComponent,
  GridComponent,
  MarkAreaComponent,
  MarkPointComponent,
  TooltipComponent,
  type GraphicComponentOption,
  type GridComponentOption,
  type MarkAreaComponentOption,
  type MarkPointComponentOption,
  type TooltipComponentOption,
} from 'echarts/components'
import { CanvasRenderer } from 'echarts/renderers'
import {
  chromaticityAxisMax,
  chromaticityColorField,
  chromaticityLocus,
  criSampleSwatches,
  d65WhitePoint,
  planckianLocus,
  srgbGamutTriangle,
} from '../services/chromaticityLocus'

use([
  BarChart,
  LineChart,
  GraphicComponent,
  GridComponent,
  MarkAreaComponent,
  MarkPointComponent,
  TooltipComponent,
  CanvasRenderer,
])

type ChartOption = ComposeOption<
  | BarSeriesOption
  | LineSeriesOption
  | GraphicComponentOption
  | GridComponentOption
  | MarkAreaComponentOption
  | MarkPointComponentOption
  | TooltipComponentOption
>

const props = defineProps<{
  points: [number, number][]
  referencePoints?: [number, number][]
  referenceLabel?: string
  primaryLabel?: string
  xLabel: string
  yLabel: string
  theme: 'light' | 'dark'
  kind: 'spectrum' | 'firmwareSpectrum' | 'waveform' | 'raw' | 'rawSpectrum' | 'chromaticity' | 'cri'
  fixedWaveformLength?: number
  peakNm?: number | null
  accentColor?: string
  highlightBand?: [number, number]
}>()

const shell = ref<HTMLDivElement>()
const values = new Intl.NumberFormat(undefined, { maximumFractionDigits: 3 })
const axisValues = new Intl.NumberFormat(undefined, { notation: 'compact', maximumFractionDigits: 2 })
let chart: EChartsType | undefined
let observer: ResizeObserver | undefined
let waveformScale = 4

const wavelengthStops = [
  { nm: 380, light: [115, 58, 184], dark: [188, 138, 255] },
  { nm: 440, light: [74, 70, 206], dark: [134, 146, 255] },
  { nm: 470, light: [22, 108, 204], dark: [86, 174, 255] },
  { nm: 495, light: [5, 128, 144], dark: [64, 214, 232] },
  { nm: 530, light: [18, 134, 74], dark: [84, 222, 134] },
  { nm: 565, light: [104, 130, 14], dark: [194, 224, 82] },
  { nm: 585, light: [162, 118, 8], dark: [252, 214, 86] },
  { nm: 610, light: [186, 86, 16], dark: [255, 162, 82] },
  { nm: 645, light: [198, 52, 54], dark: [255, 112, 116] },
  { nm: 780, light: [134, 38, 72], dark: [228, 108, 152] },
]

function wavelengthColor(nm: number) {
  const index = wavelengthStops.findIndex(stop => stop.nm >= nm)
  if (index < 0 || nm < wavelengthStops[0].nm) {
    return props.theme === 'dark' ? '#8c9eb8' : '#64748b'
  }
  const upper = wavelengthStops[index]
  const lower = wavelengthStops[Math.max(0, index - 1)]
  const fraction = upper === lower ? 0 : (nm - lower.nm) / (upper.nm - lower.nm)
  const channels = lower[props.theme].map((val, ch) =>
    Math.round(val + fraction * (upper[props.theme][ch] - val)),
  )
  return `rgb(${channels.join(', ')})`
}

function spectrumGradient() {
  const start = props.points[0]?.[0] ?? 400
  const end = props.points.at(-1)?.[0] ?? 750
  if (start >= end) return wavelengthColor(start)
  const stops = [
    start,
    ...wavelengthStops.filter(stop => stop.nm > start && stop.nm < end).map(stop => stop.nm),
    end,
  ]
  return {
    type: 'linear' as const,
    x: 0,
    y: 0,
    x2: 1,
    y2: 0,
    colorStops: stops.map(nm => ({
      offset: (nm - start) / (end - start),
      color: wavelengthColor(nm),
    })),
  }
}

function waveformMax() {
  const peak = props.points.reduce((max, point) => Math.max(max, point[1]), 0)
  const target = Math.max(4, Math.ceil(peak * 1.1))
  waveformScale = target >= waveformScale || !props.points.length
    ? target
    : Math.max(target, waveformScale - Math.ceil((waveformScale - target) / 4))
  return waveformScale
}

function update() {
  if (!chart || !shell.value) return
  const palette = getComputedStyle(shell.value)
  const css = (name: string) => palette.getPropertyValue(name).trim()
  const muted = css('--text-muted')
  const primary = css('--text-primary')
  const border = css('--border-default')
  const grid = css('--grid-line')
  const accent = css('--accent')
  const surface = css('--bg-surface')

  const isFirmware = props.kind === 'firmwareSpectrum'
  const isSpectrum = props.kind === 'spectrum' || isFirmware
  const isRaw = props.kind === 'raw'
  const isRawSpectrum = props.kind === 'rawSpectrum'
  const isCie = props.kind === 'chromaticity'
  const isCri = props.kind === 'cri'
  const isWave = props.kind === 'waveform'

  const compact = shell.value.clientWidth < 440
  const square = Math.max(120, Math.min(shell.value.clientWidth - 88, shell.value.clientHeight - 78))
  const cieLeft = Math.max(54, Math.floor((shell.value.clientWidth - square) / 2))
  const cieTop = 26
  const field = isCie ? chromaticityColorField() : undefined
  const gridLine = { lineStyle: { color: grid, width: 1 } }
  const lineAccent = props.accentColor || accent
  const traceColor = isSpectrum ? spectrumGradient() : lineAccent

  let series: ChartOption['series']

  if (isCie) {
    series = [
      {
        type: 'line',
        data: chromaticityLocus,
        showSymbol: false,
        lineStyle: { color: muted, width: 1.5 },
        silent: true,
        z: 2,
      },
      {
        type: 'line',
        data: srgbGamutTriangle,
        showSymbol: false,
        lineStyle: { color: 'rgba(255, 255, 255, 0.72)', width: 1.1, type: 'dashed' },
        silent: true,
        z: 3,
      },
      {
        type: 'line',
        data: planckianLocus,
        showSymbol: false,
        lineStyle: { color: 'rgba(15, 23, 42, 0.78)', width: 1.5 },
        silent: true,
        z: 4,
      },
      {
        type: 'line',
        data: [d65WhitePoint],
        symbol: 'diamond',
        symbolSize: 7,
        itemStyle: { color: 'rgba(255,255,255,0.85)', borderColor: '#0f172a', borderWidth: 1 },
        silent: true,
        z: 5,
      },
      {
        type: 'line',
        name: 'CIE (x, y)',
        data: props.points,
        symbol: 'circle',
        symbolSize: 13,
        itemStyle: {
          color: '#ffffff',
          borderColor: '#0f172a',
          borderWidth: 2.5,
          shadowBlur: 6,
          shadowColor: 'rgba(0,0,0,0.45)',
        },
        z: 10,
      },
    ]
  } else if (isRaw) {
    series = [
      {
        type: 'bar',
        name: props.yLabel,
        data: props.points.map(([nm, count]) => ({
          value: count,
          itemStyle: { color: wavelengthColor(nm), borderRadius: [4, 4, 0, 0] },
        })),
        barMaxWidth: 34,
        label: {
          show: !compact,
          position: 'top',
          color: muted,
          fontSize: 10.5,
          formatter: ({ value }) => axisValues.format(Number(value)),
        },
      },
    ]
  } else if (isCri) {
    series = [
      {
        type: 'bar',
        name: props.yLabel,
        data: props.points.map(([idx, val]) => ({
          value: val,
          itemStyle: {
            color: criSampleSwatches[idx - 1] ?? accent,
            borderRadius: val >= 0 ? [4, 4, 0, 0] : [0, 0, 4, 4],
          },
        })),
        barMaxWidth: 28,
        label: {
          show: true,
          position: 'top',
          color: muted,
          fontSize: 10.5,
          formatter: ({ value }) => Number(value).toFixed(0),
        },
      },
    ]
  } else {
    const peakPoint =
      (isSpectrum || isRawSpectrum) && props.peakNm != null
        ? props.points.find(([nm]) => nm === props.peakNm)
        : undefined
    const primarySeries: LineSeriesOption = {
      type: 'line',
      name: props.primaryLabel || props.yLabel,
      encode: { x: 0, y: 1, tooltip: 1 },
      data: props.points,
      showSymbol: isRawSpectrum || props.points.length === 1,
      symbol: 'circle',
      symbolSize: 6,
      smooth: isSpectrum && !isFirmware ? 0.12 : false,
      lineStyle: { color: traceColor, width: isSpectrum ? 2.4 : 1.8 },
      itemStyle: { color: lineAccent },
      areaStyle: {
        color: isSpectrum ? traceColor : props.accentColor ? props.accentColor : css('--accent-soft'),
        opacity: isSpectrum ? 0.2 : props.accentColor ? 0.16 : 0.65,
      },
      z: 5,
      markArea:
        isSpectrum && props.highlightBand
          ? {
              silent: true,
              itemStyle: {
                color: props.theme === 'dark' ? 'rgba(56, 189, 248, 0.14)' : 'rgba(37, 99, 235, 0.10)',
                borderColor: props.theme === 'dark' ? 'rgba(56, 189, 248, 0.45)' : 'rgba(37, 99, 235, 0.35)',
                borderWidth: 1,
                borderType: 'dashed',
              },
              data: [[{ xAxis: props.highlightBand[0] }, { xAxis: props.highlightBand[1] }]],
            }
          : undefined,
      markPoint: peakPoint
        ? {
            symbol: 'circle',
            symbolSize: 8,
            itemStyle: {
              color: wavelengthColor(peakPoint[0]),
              borderColor: surface,
              borderWidth: 2,
            },
            label: {
              show: true,
              position: 'top',
              distance: 6,
              formatter: `${peakPoint[0]} nm`,
              color: primary,
              backgroundColor: surface,
              borderColor: border,
              borderWidth: 1,
              borderRadius: 4,
              padding: [2, 6],
              fontSize: 11,
              fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
            },
            data: [{ name: 'Peak', coord: peakPoint }],
          }
        : undefined,
    }
    const refStroke = props.theme === 'dark' ? 'rgba(148, 163, 184, 0.85)' : 'rgba(100, 116, 139, 0.88)'
    const referenceSeries: LineSeriesOption[] =
      isSpectrum && props.referencePoints?.length
        ? [
            {
              type: 'line',
              name: props.referenceLabel || 'Reference',
              encode: { x: 0, y: 1, tooltip: 1 },
              data: props.referencePoints,
              showSymbol: false,
              smooth: 0.12,
              lineStyle: { color: refStroke, width: 1.8, type: 'dashed' },
              itemStyle: { color: refStroke },
              z: 3,
            },
          ]
        : []
    series = [...referenceSeries, primarySeries]
  }

  const hasPlotData = props.points.length > 0 || (props.referencePoints?.length ?? 0) > 0

  const option: ChartOption = {
    animation: false,
    grid: isCie
      ? { left: cieLeft, top: cieTop, width: square, height: square }
      : { left: 54, right: 18, top: isRaw || isCri ? 34 : 38, bottom: 44 },
    graphic: field
      ? [
          {
            id: 'chromaticity-color-field',
            type: 'image',
            x: cieLeft,
            y: cieTop,
            z: -1,
            silent: true,
            style: { image: field, width: square, height: square, opacity: 0.86 },
          },
        ]
      : [],
    xAxis: {
      type: isRaw || isCri ? 'category' : 'value',
      data: isRaw
        ? props.points.map(([nm]) => `${nm}`)
        : isCri
          ? props.points.map(([idx]) => `R${idx}`)
          : undefined,
      min: isRaw || isCri ? undefined : isCie ? 0 : isRawSpectrum ? 380 : isSpectrum ? (isFirmware ? 380 : 400) : 1,
      max:
        isRaw || isCri
          ? undefined
          : isCie
            ? chromaticityAxisMax
            : isRawSpectrum
              ? 900
              : isSpectrum
                ? (isFirmware ? 780 : 750)
              : props.fixedWaveformLength ?? Math.max(2, props.points.length),
      minInterval: isCie ? 0.1 : 1,
      interval: isCie ? 0.1 : undefined,
      splitNumber: compact ? 4 : 7,
      name: props.xLabel,
      nameLocation: 'center',
      nameGap: 26,
      nameTextStyle: { color: muted, fontSize: 11.5 },
      axisLabel: { color: muted, fontSize: 11, hideOverlap: true },
      axisLine: { lineStyle: { color: border } },
      axisTick: { lineStyle: { color: border } },
      splitLine: { show: !isRaw && !isCri, ...gridLine },
      axisPointer: {
        label: { show: false },
        lineStyle: { color: lineAccent, type: 'dashed', width: 1 },
      },
    },
    yAxis: {
      type: 'value',
      min: isWave && !props.fixedWaveformLength ? undefined : isCri ? (v => Math.min(0, Math.floor(v.min / 10) * 10)) : 0,
      max: isCie ? chromaticityAxisMax : isSpectrum ? 1 : isCri ? 100 : props.fixedWaveformLength ? waveformMax() : undefined,
      interval: isCie ? 0.1 : isSpectrum ? 0.25 : isCri ? 20 : undefined,
      scale: isWave && !props.fixedWaveformLength,
      minInterval: isSpectrum || isCie ? undefined : 1,
      splitNumber: 4,
      name: props.yLabel,
      nameTextStyle: { color: muted, align: 'left', fontSize: 11.5 },
      axisLabel: {
        show: isCie || isCri || hasPlotData,
        color: muted,
        fontSize: 11,
        formatter: (value: number) => axisValues.format(value),
      },
      splitLine: gridLine,
    },
    tooltip: {
      show: hasPlotData,
      trigger: isCie ? 'item' : 'axis',
      confine: true,
      backgroundColor: surface,
      borderColor: border,
      borderWidth: 1,
      textStyle: { color: primary, fontSize: 12 },
      valueFormatter: value =>
        Array.isArray(value)
          ? value.map(entry => values.format(Number(entry))).join(' , ')
          : values.format(Number(value)),
    },
    series,
  }

  chart.setOption(option, { replaceMerge: ['xAxis', 'yAxis', 'series'] })
}

watch(
  () => [
    props.points,
    props.referencePoints,
    props.referenceLabel,
    props.primaryLabel,
    props.theme,
    props.xLabel,
    props.yLabel,
    props.kind,
    props.peakNm,
    props.fixedWaveformLength,
    props.accentColor,
    props.highlightBand,
  ],
  (current, previous) => {
    const onlyPointsChanged = current[0] !== previous[0] &&
      current.slice(1).every((value, index) => value === previous[index + 1])
    if (chart && props.kind === 'waveform' && props.fixedWaveformLength && onlyPointsChanged) {
      chart.setOption({
        series: [{ data: props.points, showSymbol: props.points.length === 1 }],
        yAxis: { max: waveformMax(), axisLabel: { show: props.points.length > 0 } },
        tooltip: { show: props.points.length > 0 },
      })
    } else {
      update()
    }
  },
  { flush: 'post' },
)

onMounted(() => {
  if (!shell.value) return
  chart = init(shell.value, undefined, { renderer: 'canvas' })
  update()
  observer = new ResizeObserver(() => {
    chart?.resize()
    update()
  })
  observer.observe(shell.value)
})

onUnmounted(() => {
  observer?.disconnect()
  chart?.dispose()
})
</script>

<template>
  <div
    ref="shell"
    class="chart"
    :data-kind="kind"
    role="img"
    :aria-label="`${yLabel} · ${xLabel}`"
  ></div>
</template>

<style scoped>
.chart {
  width: 100%;
}
[data-kind="spectrum"],
[data-kind="firmwareSpectrum"],
[data-kind="rawSpectrum"] {
  height: clamp(250px, 40vh, 380px);
}
[data-kind="raw"] {
  height: clamp(240px, 36vh, 340px);
}
[data-kind="cri"] {
  height: clamp(230px, 34vh, 300px);
}
[data-kind="waveform"] {
  height: clamp(200px, 32vh, 280px);
}
[data-kind="chromaticity"] {
  height: clamp(320px, 52vh, 450px);
}
</style>
