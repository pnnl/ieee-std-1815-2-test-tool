import type { Scenario } from './scenarios'
import type { ConformanceTestResult, LogEntry } from './types'
import { deriveOutcome } from './testOutcome'

const MAX_EXAMPLE_INDEXES = 3

/**
 * Collapse verbose station tracing and duplicate warnings/errors into a concise
 * run-summary log while preserving severity and example counts.
 */
export function summarizeLogs(logs: LogEntry[]): LogEntry[] {
  const summary: LogEntry[] = []
  const grouped = new Map<string, { row: number; indexes?: Set<string> }>()
  for (const log of logs) {
    if (log.diagnostic) continue
    const station =
      log.source === 'control_station' || log.source === 'outstation'
    if (
      station &&
      log.level &&
      (log.level === 'INFO' || log.level === 'DEBUG' || log.level === 'TRACE')
    ) {
      continue
    }
    if (station && (log.level === 'WARN' || log.level === 'ERROR')) {
      const message = log.summaryMessage || log.message
      const collapse = log.collapse
      const key = JSON.stringify([
        log.warningScope,
        log.source,
        log.level,
        collapse ? ['collapse', collapse.key] : message,
      ])
      const existing = grouped.get(key)
      if (existing) {
        const first = summary[existing.row]
        if (collapse && existing.indexes) {
          existing.indexes.add(collapse.example)
          if (existing.indexes.size > 1) {
            const indexes = first.warningExamples
              ? [...first.warningExamples.indexes]
              : [...existing.indexes]
            if (
              indexes.length < MAX_EXAMPLE_INDEXES &&
              !indexes.includes(collapse.example)
            )
              indexes.push(collapse.example)
            summary[existing.row] = {
              ...first,
              message: collapse.message,
              repeatCount: undefined,
              warningExamples: {
                indexes,
                more: existing.indexes.size - indexes.length,
              },
            }
            continue
          }
        }
        summary[existing.row] = {
          ...first,
          repeatCount: (first.repeatCount ?? 0) + 1,
        }
        continue
      }
      grouped.set(key, {
        row: summary.length,
        indexes: collapse ? new Set([collapse.example]) : undefined,
      })
      summary.push({ ...log, message })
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
