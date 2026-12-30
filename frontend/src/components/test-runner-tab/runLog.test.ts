import { describe, expect, it } from 'vitest'
import { formatLogAnnotation, summarizeLogs } from './runLog'
import type { LogEntry } from './types'

function makeLog(message: string, overrides: Partial<LogEntry> = {}): LogEntry {
  return {
    id: `log-${Math.random().toString(36).slice(2)}`,
    timestamp: '3:19:20 PM',
    source: 'control_station',
    warningScope: 1,
    message,
    ...overrides,
  }
}

describe('summarizeLogs', () => {
  it('drops station INFO/DEBUG/TRACE logs and diagnostic entries', () => {
    const logs = [
      makeLog('[stderr] 2026-12-29T23:19:20Z INFO connected', {
        level: 'INFO',
        summaryMessage: 'connected',
      }),
      makeLog('[stderr] 2026-12-29T23:19:20Z TRACE frame', {
        level: 'TRACE',
        summaryMessage: 'frame',
      }),
      makeLog('[x] MON_001: PASS', {
        source: 'test_runner',
        diagnostic: true,
      }),
      makeLog('unstructured panic line'),
    ]

    const summary = summarizeLogs(logs)
    expect(summary).toHaveLength(1)
    expect(summary[0].message).toBe('unstructured panic line')
  })

  it('collapses exact duplicate station ERROR lines and preserves error severity', () => {
    const logs = [
      makeLog(
        '[stderr] 2026-12-29T23:19:20.146Z ERROR tokio-rt-worker ThreadId(09) Connection dropped',
        { level: 'ERROR', summaryMessage: 'Connection dropped' },
      ),
      makeLog(
        '[stderr] 2026-12-29T23:19:21.146Z ERROR tokio-rt-worker ThreadId(10) Connection dropped',
        { level: 'ERROR', summaryMessage: 'Connection dropped' },
      ),
      makeLog(
        '[stderr] 2026-12-29T23:19:22.146Z WARN tokio-rt-worker ThreadId(10) Connection dropped',
        { level: 'WARN', summaryMessage: 'Connection dropped' },
      ),
    ]

    const summary = summarizeLogs(logs)
    expect(summary).toHaveLength(2)
    expect(summary[0]).toMatchObject({
      message: 'Connection dropped',
      level: 'ERROR',
      repeatCount: 1,
    })
    expect(summary[1]).toMatchObject({
      message: 'Connection dropped',
      level: 'WARN',
    })
    expect(summary[1].repeatCount).toBeUndefined()
  })

  it('collapses AO write failures across distinct indexes and differing values by error reason', () => {
    const outOfRange =
      'command status value other than Success was returned: OutOfRange'
    const aoOutOfRange = (point: string) => ({
      key: `ao_write_failed:${outOfRange}`,
      message: `Control loop: AO writes failed: ${outOfRange}`,
      example: point,
    })
    const logs = [
      makeLog(
        `[stderr] 2026-12-29T23:19:20.145Z ERROR tokio-rt-worker ThreadId(10) Control loop: AO32 write of value -1 failed: ${outOfRange}`,
        {
          level: 'ERROR',
          summaryMessage: `Control loop: AO32 write of value -1 failed: ${outOfRange}`,
          collapse: aoOutOfRange('AO32'),
        },
      ),
      makeLog(
        `[stderr] 2026-12-29T23:19:20.146Z ERROR tokio-rt-worker ThreadId(09) Control loop: AO59 write of value -1 failed: ${outOfRange}`,
        {
          level: 'ERROR',
          summaryMessage: `Control loop: AO59 write of value -1 failed: ${outOfRange}`,
          collapse: aoOutOfRange('AO59'),
        },
      ),
      makeLog(
        `[stderr] 2026-12-29T23:19:20.148Z ERROR tokio-rt-worker ThreadId(10) Control loop: AO196 write of value -10 failed: ${outOfRange}`,
        {
          level: 'ERROR',
          summaryMessage: `Control loop: AO196 write of value -10 failed: ${outOfRange}`,
          collapse: aoOutOfRange('AO196'),
        },
      ),
      makeLog(
        `[stderr] 2026-12-29T23:19:20.149Z ERROR tokio-rt-worker ThreadId(06) Control loop: AO119 write of value -1 failed: ${outOfRange}`,
        {
          level: 'ERROR',
          summaryMessage: `Control loop: AO119 write of value -1 failed: ${outOfRange}`,
          collapse: aoOutOfRange('AO119'),
        },
      ),
      makeLog(
        `[stderr] 2026-12-29T23:19:20.150Z ERROR tokio-rt-worker ThreadId(06) Control loop: AO32 write of value -10 failed: ${outOfRange}`,
        {
          level: 'ERROR',
          summaryMessage: `Control loop: AO32 write of value -10 failed: ${outOfRange}`,
          collapse: aoOutOfRange('AO32'),
        },
      ),
      makeLog(
        '[stderr] 2026-12-29T23:19:20.151Z ERROR tokio-rt-worker ThreadId(06) Control loop: AO17 write of value -1 failed: transport closed',
        {
          level: 'ERROR',
          summaryMessage:
            'Control loop: AO17 write of value -1 failed: transport closed',
          collapse: {
            key: 'ao_write_failed:transport closed',
            message: 'Control loop: AO writes failed: transport closed',
            example: 'AO17',
          },
        },
      ),
    ]

    const summary = summarizeLogs(logs)
    expect(summary).toHaveLength(2)
    expect(summary[0]).toMatchObject({
      message: `Control loop: AO writes failed: ${outOfRange}`,
      level: 'ERROR',
      repeatCount: undefined,
      warningExamples: {
        indexes: ['AO32', 'AO59', 'AO196'],
        more: 1,
      },
    })
    expect(formatLogAnnotation(summary[0])).toBe(
      'Examples: AO32, AO59, AO196; 1 more distinct index',
    )
    expect(summary[1]).toMatchObject({
      message: 'Control loop: AO17 write of value -1 failed: transport closed',
      level: 'ERROR',
    })
  })

  it('uses repeatCount when the same AO index fails repeatedly', () => {
    const collapse = {
      key: 'ao_write_failed:OutOfRange',
      message: 'Control loop: AO writes failed: OutOfRange',
      example: 'AO32',
    }
    const logs = [
      makeLog(
        '[stderr] 2026-12-29T23:19:20.145Z ERROR tokio-rt-worker ThreadId(10) Control loop: AO32 write of value -1 failed: OutOfRange',
        {
          level: 'ERROR',
          summaryMessage:
            'Control loop: AO32 write of value -1 failed: OutOfRange',
          collapse,
        },
      ),
      makeLog(
        '[stderr] 2026-12-29T23:19:20.146Z ERROR tokio-rt-worker ThreadId(10) Control loop: AO32 write of value -10 failed: OutOfRange',
        {
          level: 'ERROR',
          summaryMessage:
            'Control loop: AO32 write of value -10 failed: OutOfRange',
          collapse,
        },
      ),
    ]

    const summary = summarizeLogs(logs)
    expect(summary).toHaveLength(1)
    expect(summary[0]).toMatchObject({
      message: 'Control loop: AO32 write of value -1 failed: OutOfRange',
      level: 'ERROR',
      repeatCount: 1,
    })
    expect(summary[0].warningExamples).toBeUndefined()
    expect(formatLogAnnotation(summary[0])).toBe('1 more repeat')
  })

  it('collapses BO LATCH_ON warnings across distinct indexes by error reason', () => {
    const logs = ['BO1', 'BO2', 'BO3', 'BO4', 'BO5'].map((point) =>
      makeLog(
        `[stderr] 2026-12-29T23:19:20.145Z WARN tokio-rt-worker ThreadId(10) Control loop: ${point} LATCH_ON failed: NotSupported`,
        {
          level: 'WARN',
          summaryMessage: `Control loop: ${point} LATCH_ON failed: NotSupported`,
          collapse: {
            key: 'bo_latch_failed:NotSupported',
            message: 'Control loop: BO LATCH_ON failed: NotSupported',
            example: point,
          },
        },
      ),
    )

    const summary = summarizeLogs(logs)
    expect(summary).toHaveLength(1)
    expect(summary[0]).toMatchObject({
      message: 'Control loop: BO LATCH_ON failed: NotSupported',
      level: 'WARN',
      repeatCount: undefined,
      warningExamples: {
        indexes: ['BO1', 'BO2', 'BO3'],
        more: 2,
      },
    })
    expect(formatLogAnnotation(summary[0])).toBe(
      'Examples: BO1, BO2, BO3; 2 more distinct indexes',
    )
  })

  it('keeps collapsing scoped per warningScope', () => {
    const logs = [
      makeLog(
        '[stderr] 2026-12-29T23:19:20.145Z ERROR tokio-rt-worker ThreadId(10) Control loop: AO1 write of value -1 failed: OutOfRange',
        {
          warningScope: 1,
          level: 'ERROR',
          summaryMessage:
            'Control loop: AO1 write of value -1 failed: OutOfRange',
          collapse: {
            key: 'ao_write_failed:OutOfRange',
            message: 'Control loop: AO writes failed: OutOfRange',
            example: 'AO1',
          },
        },
      ),
      makeLog(
        '[stderr] 2026-12-29T23:19:21.145Z ERROR tokio-rt-worker ThreadId(10) Control loop: AO2 write of value -1 failed: OutOfRange',
        {
          warningScope: 2,
          level: 'ERROR',
          summaryMessage:
            'Control loop: AO2 write of value -1 failed: OutOfRange',
          collapse: {
            key: 'ao_write_failed:OutOfRange',
            message: 'Control loop: AO writes failed: OutOfRange',
            example: 'AO2',
          },
        },
      ),
    ]

    const summary = summarizeLogs(logs)
    expect(summary).toHaveLength(2)
  })
})
