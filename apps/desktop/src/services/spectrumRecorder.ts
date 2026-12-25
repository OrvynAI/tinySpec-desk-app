import {
  downloadSpectrumRecordsNative,
  onRecorderDownloadProgress,
  requestManagement,
} from './desktop'

export interface SpectrumRecorderStatus {
  intervalSeconds: number
  flushSamples: number
  batches: number
  records: number
  capacity: number
  retentionSeconds: number
  lastError: number
}

export interface DeviceSpectrumRecord {
  bootId: number
  firstSlotMs: number
  sampleIndex: number
  timestampMs: number
  elapsedMs: number
  intervalSeconds: number
  gainMilli: number
  integrationUs: number
  channels: number[]
}

function decodeWords(data: DataView, minWords: number): number[] {
  if (data.byteLength < minWords * 4) {
    throw new Error('Invalid spectrum recorder response length')
  }
  return Array.from({ length: minWords }, (_, i) => data.getUint32(i * 4, true))
}

export function decodeSpectrumRecorderStatus(data: DataView): SpectrumRecorderStatus {
  if (data.byteLength !== 13 * 4) {
    throw new Error('Invalid spectrum recorder status length')
  }
  const words = decodeWords(data, 13)
  return {
    intervalSeconds: words[0],
    flushSamples: words[1],
    batches: words[2],
    records: words[3],
    capacity: words[5],
    retentionSeconds: words[7],
    lastError: data.getInt32(8 * 4, true),
  }
}

export function decodeSpectrumRecorderPage(data: DataView, secondHalf: boolean) {
  const header = decodeWords(data, 18)
  const count = header[12]
  if (count > 4 || data.byteLength !== 72 + count * 36) {
    throw new Error('Invalid spectrum recorder page length')
  }
  const rows: Omit<DeviceSpectrumRecord, 'elapsedMs'>[] = []
  for (let frame = 0; frame < count; frame += 1) {
    const sampleIndex = frame + (secondHalf ? 4 : 0)
    const intervalSeconds = header[15]
    const firstSlotMs = header[14]
    rows.push({
      bootId: header[13],
      firstSlotMs,
      sampleIndex,
      timestampMs: (firstSlotMs + sampleIndex * intervalSeconds * 1000) >>> 0,
      intervalSeconds,
      gainMilli: header[16],
      integrationUs: header[17],
      channels: Array.from({ length: 18 }, (_, i) => data.getUint16(72 + frame * 36 + i * 2, true)),
    })
  }
  return {
    rows,
    count,
    nextBatch: header[9],
    nextRow: header[10],
    done: Boolean(header[11]),
  }
}

export async function readDeviceSpectrumRecorderStatus(): Promise<SpectrumRecorderStatus> {
  const data = await requestManagement({ action: 'recorderStatus' })
  return decodeSpectrumRecorderStatus(data)
}

export async function configureDeviceSpectrumRecorder(
  intervalSeconds: number,
  flushSamples: number,
): Promise<SpectrumRecorderStatus> {
  await requestManagement({ action: 'configure', interval: intervalSeconds, flush: flushSamples })
  const verified = await readDeviceSpectrumRecorderStatus()
  if (verified.intervalSeconds !== intervalSeconds || verified.flushSamples !== flushSamples) {
    throw new Error('Recorder configuration readback mismatch')
  }
  return verified
}

export async function readDeviceSpectrumRecords(
  active: () => boolean,
  onStatus?: (status: SpectrumRecorderStatus) => void,
  onProgress?: (loaded: number, total: number) => void,
): Promise<{
  status: SpectrumRecorderStatus
  records: DeviceSpectrumRecord[]
  sessions: Map<number, DeviceSpectrumRecord[]>
} | null> {
  if (typeof downloadSpectrumRecordsNative === 'function') {
    const unlisten = typeof onRecorderDownloadProgress === 'function'
      ? await onRecorderDownloadProgress((progress) => {
          if (progress.kind === 'spectrum' && active()) {
            onProgress?.(progress.loaded, progress.total)
          }
        })
      : () => {}
    try {
      const nativeResult = await downloadSpectrumRecordsNative()
      if (nativeResult) {
        if (!active()) return null
        onStatus?.(nativeResult.status)
        onProgress?.(nativeResult.records.length, nativeResult.status.records)
        const sessions = new Map<number, DeviceSpectrumRecord[]>()
        for (const record of nativeResult.records) {
          const bucket = sessions.get(record.bootId) ?? []
          bucket.push(record)
          sessions.set(record.bootId, bucket)
        }
        return {
          status: nativeResult.status,
          records: nativeResult.records,
          sessions,
        }
      }
    } finally {
      unlisten()
    }
  }

  const expected = await readDeviceSpectrumRecorderStatus()
  if (!active()) return null
  onStatus?.(expected)
  onProgress?.(0, expected.records)

  const rawRows: Omit<DeviceSpectrumRecord, 'elapsedMs'>[] = []
  let batch = 0
  let row = 0
  let secondHalf = false

  while (active()) {
    const data = await requestManagement({ action: 'readPage', batch, row, secondHalf })
    if (!active()) return null
    const page = decodeSpectrumRecorderPage(data, secondHalf)
    rawRows.push(...page.rows)
    onProgress?.(rawRows.length, expected.records)
    if (rawRows.length > expected.records) {
      throw new Error('Spectrum records changed during download')
    }
    if (page.done) break
    const sameCursor = batch === page.nextBatch && row === page.nextRow
    if (sameCursor && (secondHalf || page.count !== 4)) {
      throw new Error('Spectrum recorder cursor did not advance')
    }
    secondHalf = sameCursor
    batch = page.nextBatch
    row = page.nextRow
  }

  if (!active()) return null
  const finalStatus = await readDeviceSpectrumRecorderStatus()
  if (!active()) return null
  if (
    rawRows.length !== expected.records
    || finalStatus.records !== expected.records
    || finalStatus.batches !== expected.batches
  ) {
    throw new Error('Spectrum records changed during download')
  }

  const sessionStartByBoot = new Map<number, number>()
  const sessions = new Map<number, DeviceSpectrumRecord[]>()
  const records: DeviceSpectrumRecord[] = []

  for (const item of rawRows) {
    let baseTs = sessionStartByBoot.get(item.bootId)
    if (baseTs === undefined) {
      baseTs = item.timestampMs
      sessionStartByBoot.set(item.bootId, baseTs)
    }
    const elapsedMs = (item.timestampMs - baseTs) >>> 0
    const record: DeviceSpectrumRecord = { ...item, elapsedMs }
    records.push(record)
    const bucket = sessions.get(record.bootId) ?? []
    bucket.push(record)
    sessions.set(record.bootId, bucket)
  }

  return { status: finalStatus, records, sessions }
}

export async function startDeviceSpectrumRecording(): Promise<void> {
  await requestManagement({ action: 'start' })
}
