import { computed, ref } from 'vue'
import { downloadTextFile, type LiveSpectrum, type ReconstructedSummaryItem } from '../services/desktop'
import type { DeviceSpectrumRecord } from '../services/spectrumRecorder'

const storagePrefix = 'tinyspec.spectrum-recording.v1.'
const sampleLimit = 2000

export interface SpectrumSample {
  at: number
  timestampMs: number
  lux: number | null
  cctK: number | null
  ra: number | null
  peakNm: number | null
  integrationUs: number
  gainMilli: number
  counts: number[]
  totalCounts: number
  peakCount: number
  gapBefore?: boolean
}

export interface SpectrumSession {
  id: string
  startedAt: number
  intervalMs: number
  deviceId: string
  source?: 'device'
  deviceSessionId?: number
  wavelengthNm?: number[]
  calibrationFactors?: number[]
  samples: SpectrumSample[]
}

export interface LiveSpectrumSampleInput {
  frame: LiveSpectrum
  lux: number | null
  cctK: number | null
  ra: number | null
  peakNm: number | null
}

function summarizeCounts(counts: number[]): { totalCounts: number; peakCount: number } {
  let totalCounts = 0
  let peakCount = 0
  for (const value of counts) {
    totalCounts += value
    if (value > peakCount) peakCount = value
  }
  return { totalCounts, peakCount }
}

function sameChannels(a: number[], b: number[]): boolean {
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false
  }
  return true
}

export function useSpectrumRecording() {
  const sessions = ref<SpectrumSession[]>([])
  const selectedId = ref('')
  const intervalMs = ref(5000)
  const activeId = ref('')
  const storageError = ref(false)
  const limitReached = ref(false)
  const selected = computed(() => sessions.value.find(session => session.id === selectedId.value))
  const recording = computed(() => Boolean(activeId.value))
  let continuous = false
  let lastFrame: number | undefined
  let lastSampleAt = 0

  try {
    for (const key of Object.keys(localStorage)) {
      if (!key.startsWith(storagePrefix)) continue
      try {
        const session = JSON.parse(localStorage.getItem(key) ?? 'null') as SpectrumSession | null
        if (session?.id && typeof session.startedAt === 'number' && Array.isArray(session.samples)) {
          sessions.value.push(session)
        }
      } catch {
        storageError.value = true
      }
    }
    sessions.value.sort((a, b) => (b.startedAt - a.startedAt) || ((b.deviceSessionId ?? 0) - (a.deviceSessionId ?? 0)))
    selectedId.value = sessions.value[0]?.id ?? ''
  } catch {
    storageError.value = true
  }

  function stop() {
    const stoppingId = activeId.value
    activeId.value = ''
    continuous = false
    if (!stoppingId) return
    const target = sessions.value.find(session => session.id === stoppingId)
    if (target && target.samples.length === 0) {
      sessions.value = sessions.value.filter(session => session.id !== stoppingId)
      if (selectedId.value === stoppingId) {
        selectedId.value = sessions.value[0]?.id ?? ''
      }
    }
  }

  function start(deviceId: string, currentTimestamp?: number, calibrationFactors?: number[] | null) {
    const startedAt = Date.now()
    const id = `${startedAt}-${globalThis.crypto.randomUUID()}`
    sessions.value.unshift({
      id,
      startedAt,
      intervalMs: intervalMs.value,
      deviceId,
      calibrationFactors: calibrationFactors?.length === 13 ? [...calibrationFactors] : undefined,
      samples: [],
    })
    activeId.value = selectedId.value = id
    storageError.value = limitReached.value = continuous = false
    lastSampleAt = 0
    lastFrame = currentTimestamp
  }

  function gap() {
    continuous = false
  }

  function accept(input: LiveSpectrumSampleInput, deviceId: string) {
    const session = sessions.value.find(item => item.id === activeId.value)
    if (!session) return
    if (session.deviceId !== deviceId) {
      stop()
      return
    }
    const { frame } = input
    if (!frame.counts.length) {
      gap()
      return
    }
    if (frame.timestampMs === lastFrame) return
    lastFrame = frame.timestampMs

    const previous = session.samples.at(-1)
    const at = Date.now()
    const monotonicNow = performance.now()
    const elapsed = previous ? monotonicNow - lastSampleAt : 0
    const deviceDelta = previous ? (frame.timestampMs - previous.timestampMs) >>> 0 : 0
    if (previous && continuous && elapsed < session.intervalMs) return

    const adjacent = Boolean(
      previous
      && continuous
      && elapsed > 0
      && elapsed <= session.intervalMs * 2
      && deviceDelta > 0
      && deviceDelta <= session.intervalMs * 2,
    )

    if (!session.wavelengthNm?.length && frame.wavelengthNm.length) {
      session.wavelengthNm = [...frame.wavelengthNm]
    }

    const counts = [...frame.counts]
    const { totalCounts, peakCount } = summarizeCounts(counts)
    session.samples.push({
      at,
      timestampMs: frame.timestampMs,
      lux: input.lux != null && Number.isFinite(input.lux) ? input.lux : null,
      cctK: input.cctK != null && Number.isFinite(input.cctK) ? input.cctK : null,
      ra: input.ra != null && Number.isFinite(input.ra) ? input.ra : null,
      peakNm: input.peakNm != null && Number.isFinite(input.peakNm) ? input.peakNm : null,
      integrationUs: frame.integrationUs,
      gainMilli: frame.gainMilli,
      counts,
      totalCounts,
      peakCount,
      gapBefore: !adjacent,
    })

    try {
      localStorage.setItem(storagePrefix + session.id, JSON.stringify(session))
      lastSampleAt = monotonicNow
      continuous = true
    } catch {
      session.samples.pop()
      storageError.value = true
      stop()
    }
    if (session.samples.length >= sampleLimit) {
      limitReached.value = true
      stop()
    }
  }

  function importDeviceSessions(
    deviceId: string,
    records: Map<number, DeviceSpectrumRecord[]>,
    calibrationFactors?: number[] | null,
    summaries?: Map<number, ReconstructedSummaryItem[]>,
  ) {
    let newestId = ''
    let lastStamp = 0
    const normalizedCal = calibrationFactors?.length === 13 ? [...calibrationFactors] : undefined
    for (const [deviceSessionId, rows] of records) {
      if (!rows.length) continue
      const incoming = new Map(rows.map(row => [row.elapsedMs, row]))
      const existing = sessions.value.find((session) => {
        if (session.source !== 'device' || session.deviceId !== deviceId || session.deviceSessionId !== deviceSessionId) return false
        let overlap = false
        for (const sample of session.samples) {
          const row = incoming.get(sample.at)
          if (!row) continue
          if (
            sample.timestampMs !== row.timestampMs
            || sample.integrationUs !== row.integrationUs
            || sample.gainMilli !== row.gainMilli
            || !sameChannels(sample.counts, row.channels)
          ) {
            return false
          }
          overlap = true
        }
        return overlap
      })

      const intervalSec = rows[0].intervalSeconds > 0 ? rows[0].intervalSeconds : 60
      const cadenceMs = intervalSec * 1000
      const byElapsed = new Map((existing?.samples ?? []).map(sample => [sample.at, sample]))
      const sessionSummaries = summaries?.get(deviceSessionId)
      rows.forEach((row, idx) => {
        const counts = [...row.channels]
        const { totalCounts, peakCount } = summarizeCounts(counts)
        const summary = sessionSummaries?.[idx]
        const prev = byElapsed.get(row.elapsedMs)
        byElapsed.set(row.elapsedMs, {
          at: row.elapsedMs,
          timestampMs: row.timestampMs,
          lux: summary?.lux ?? prev?.lux ?? null,
          cctK: summary?.cctK ?? prev?.cctK ?? null,
          ra: summary?.directRa ?? prev?.ra ?? null,
          peakNm: summary?.peakNm ?? prev?.peakNm ?? null,
          integrationUs: row.integrationUs,
          gainMilli: row.gainMilli,
          counts,
          totalCounts,
          peakCount,
        })
      })

      const samples = [...byElapsed.values()].sort((a, b) => a.at - b.at)
      samples.forEach((sample, index) => {
        const previous = samples[index - 1]
        sample.gapBefore = !previous || ((sample.timestampMs - previous.timestampMs) >>> 0) > cadenceMs * 2
      })

      const startedAt = existing?.startedAt ?? Math.max(Date.now(), lastStamp + 1)
      lastStamp = Math.max(lastStamp, startedAt)
      const session: SpectrumSession = {
        id: existing?.id ?? `${startedAt}-${globalThis.crypto.randomUUID()}`,
        startedAt,
        intervalMs: cadenceMs,
        deviceId,
        source: 'device',
        deviceSessionId,
        calibrationFactors: normalizedCal ?? existing?.calibrationFactors,
        samples,
      }
      try {
        localStorage.setItem(storagePrefix + session.id, JSON.stringify(session))
      } catch {
        storageError.value = true
      }
      sessions.value = [session, ...sessions.value.filter(item => item.id !== session.id)]
      newestId = session.id
    }
    if (newestId) selectedId.value = newestId
  }

  function exportSelected(format: 'csv' | 'json' = 'csv'): boolean {
    const session = selected.value
    if (!session?.samples.length) return false
    if (format === 'json') {
      downloadTextFile(
        `tinyspec-spectrum-session-${session.id}.json`,
        JSON.stringify({
          schema: 'tinyspec.spectrum-recording.v1',
          exportedAt: new Date().toISOString(),
          session,
        }, null, 2),
        'application/json',
      )
      return true
    }

    const maxChannels = session.samples.reduce((max, s) => Math.max(max, s.counts.length), 0)
    const channelHeaders = Array.from({ length: maxChannels }, (_, i) => {
      const nm = session.wavelengthNm?.[i]
      return nm != null ? `ch${i}_${nm}nm` : `ch${i}`
    })
    const header = [
      'captured_at',
      'elapsed_ms',
      'device_timestamp_ms',
      'source',
      'illuminance_lx',
      'cct_k',
      'ra',
      'peak_nm',
      'integration_us',
      'gain_milli',
      'total_counts',
      ...channelHeaders,
    ].join(',')
    const isDevice = session.source === 'device'
    const rows = session.samples.map((sample) => {
      const paddedCounts = Array.from({ length: maxChannels }, (_, i) => sample.counts[i] ?? '')
      return [
        isDevice ? '' : new Date(sample.at).toISOString(),
        isDevice ? sample.at : '',
        sample.timestampMs,
        isDevice ? 'device' : 'studio',
        sample.lux ?? '',
        sample.cctK ?? '',
        sample.ra ?? '',
        sample.peakNm ?? '',
        sample.integrationUs,
        sample.gainMilli,
        sample.totalCounts,
        ...paddedCounts,
      ].join(',')
    })
    downloadTextFile(
      `tinyspec-spectrum-session-${session.id}.csv`,
      [header, ...rows].join('\n'),
      'text/csv;charset=utf-8',
    )
    return true
  }

  function deleteSelected(): boolean {
    if (!selected.value || selectedId.value === activeId.value) return false
    try {
      localStorage.removeItem(storagePrefix + selectedId.value)
      sessions.value = sessions.value.filter(session => session.id !== selectedId.value)
      selectedId.value = sessions.value[0]?.id ?? ''
      storageError.value = false
      return true
    } catch {
      storageError.value = true
      return false
    }
  }

  const canDelete = computed(() => Boolean(selected.value && selectedId.value !== activeId.value))

  return {
    sessions,
    selectedId,
    selected,
    intervalMs,
    recording,
    storageError,
    limitReached,
    canDelete,
    start,
    stop,
    gap,
    accept,
    importDeviceSessions,
    exportSelected,
    deleteSelected,
  }
}
