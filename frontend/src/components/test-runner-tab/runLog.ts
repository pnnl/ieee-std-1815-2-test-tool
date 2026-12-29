import type { Scenario } from './scenarios'
import type { ConformanceTestResult, LogEntry } from './types'
import { deriveOutcome } from './testOutcome'

// Rust tracing prefixes include a timestamp, thread and (for DNP3) a span.
// Ignore tracing metadata when identifying warning messages.
const tracingLine =
  /^(?:\[(?:stderr|stdout)\] )?(?:\S+T\S+\s+)?(INFO|DEBUG|TRACE|WARN|ERROR)\s+(?:\S+\s+ThreadId\(\d+\)\s+)?(.*)$/

/**
 * Collapse verbose station tracing and duplicate warnings into a concise
 * run-summary log while preserving warning severity and example counts.
 */
export function summarizeLogs(logs: LogEntry[]): LogEntry[] {
  const summary: LogEntry[] = []
  const warnings = new Map<string, { row: number; indexes?: Set<string> }>()
  for (const log of logs) {
    if (log.diagnostic) continue
    const station =
      log.source === 'control_station' || log.source === 'outstation'
    const tracing = station ? tracingLine.exec(log.message) : null
    if (tracing && ['INFO', 'DEBUG', 'TRACE'].includes(tracing[1])) continue
    if (tracing?.[1] === 'WARN') {
      const message = tracing[2].replace(/^(?:\S+\{.*?\}:)+\s*/, '')
      const unknownPoint =
        /^Profile conformance: unknown (analog input|analog output|binary input|binary output) index (\d+)$/.exec(
          message,
        )
      const key = JSON.stringify([
        log.warningScope,
        log.source,
        unknownPoint ? ['unknownPoint', unknownPoint[1]] : message,
      ])
      const warning = warnings.get(key)
      if (warning) {
        const first = summary[warning.row]
        if (unknownPoint && warning.indexes) {
          warning.indexes.add(unknownPoint[2])
          if (warning.indexes.size > 1) {
            const indexes = first.warningExamples
              ? [...first.warningExamples.indexes]
              : [...warning.indexes]
            if (indexes.length < 3 && !indexes.includes(unknownPoint[2]))
              indexes.push(unknownPoint[2])
            summary[warning.row] = {
              ...first,
              message: `Profile conformance: unknown ${unknownPoint[1]} indexes`,
              repeatCount: undefined,
              warningExamples: {
                indexes,
                more: warning.indexes.size - indexes.length,
              },
            }
            continue
          }
        }
        summary[warning.row] = {
          ...first,
          repeatCount: (first.repeatCount ?? 0) + 1,
        }
        continue
      }
      warnings.set(key, {
        row: summary.length,
        indexes: unknownPoint ? new Set([unknownPoint[2]]) : undefined,
      })
      summary.push({ ...log, message, severity: 'warning' })
      continue
    }
    summary.push(log)
  }
  return summary
}

/** Format repeat or distinct-index annotations appended to collapsed warnings. */
export function formatLogAnnotation({
  repeatCount,
  warningExamples,
}: LogEntry): string | undefined {
  if (warningExamples) {
    const { indexes, more } = warningExamples
    return `Examples: ${indexes.join(', ')}${more ? `; ${more} more distinct ${more === 1 ? 'index' : 'indexes'}` : ''}`
  }
  if (repeatCount)
    return `${repeatCount} more ${repeatCount === 1 ? 'repeat' : 'repeats'}`
}

/** Format the terminal summary line for a single scenario using received results. */
export function formatScenarioOutcome(
  scenario: Scenario,
  results: Record<string, ConformanceTestResult>,
  outcome: string,
  reason?: string,
): string {
  const counts = { passed: 0, failed: 0, pending: 0 }
  for (const { test_id, should_pass } of scenario.expected_tests) {
    const actual = results[`${scenario.id}:${test_id}`]?.passed
    counts[deriveOutcome(actual, should_pass)]++
  }
  const { passed, failed, pending } = counts
  const missing = pending
    ? `, ${pending} result${pending === 1 ? '' : 's'} missing`
    : ''
  return `[${scenario.name}] ${outcome} — ${passed} matched expectations, ${failed} differed${missing}.${reason ? ` ${reason}` : ''}`
}

/** Return a log line when a conformance result differs from its expected outcome. */
export function formatUnexpectedResult(
  scenario: Scenario,
  result: ConformanceTestResult,
): string | undefined {
  const expected = scenario.expected_tests.find(
    ({ test_id }) => test_id === result.test,
  )
  if (
    !expected ||
    deriveOutcome(result.passed, expected.should_pass) !== 'failed'
  )
    return
  return `[${scenario.name}] ${result.test}: expected ${expected.should_pass ? 'PASS' : 'FAIL'}, got ${result.passed ? 'PASS' : 'FAIL'}.`
}
