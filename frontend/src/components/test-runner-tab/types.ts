import type { ConformanceCheck } from '@/api/generated'

// Service statuses
export type ProcessName = 'test_runner' | 'control_station' | 'outstation'
export type ProcessStatus =
  | 'unknown'
  | 'starting'
  | 'compiling'
  | 'started'
  | 'running'
  | 'finished'
  | 'error'
  | 'stopped'
  | 'waiting'
  | 'not started'
  | 'stopping'
export type ProcessStatusMap = Map<ProcessName, ProcessStatus>

type TestRunnerStatusMessage = {
  event_type: 'status_update'
  status: ProcessStatus
  process: ProcessName
}

// Logs
export type LogSource = ProcessName | 'web_client'
export type LogLevel = 'TRACE' | 'DEBUG' | 'INFO' | 'WARN' | 'ERROR'

/** Metadata emitted by station logs so repeated per-point events collapse with examples. */
export type CollapsibleLog = {
  /** Grouping key within a scenario scope, source, and level. */
  key: string
  /** Plural summary text that replaces `summaryMessage` once 2+ distinct examples occur. */
  message: string
  /** Short per-occurrence label (e.g. `"AO32"`, `"BO1"`, `"122"`) listed in `Examples:`. */
  example: string
}

/** Optional structured metadata parsed from an incoming SSE `log` event. */
export type LogMetadata = {
  /** True for troubleshooting-only lines hidden in the Run Summary view. */
  diagnostic?: boolean
  /** Tracing level from structured station logs (`WARN`/`ERROR` collapse; `INFO`/`DEBUG`/`TRACE` hide). */
  level?: LogLevel
  /** Clean message without timestamp/thread prefix, shown in the Run Summary before collapsing. */
  summaryMessage?: string
  collapse?: CollapsibleLog
}

export type LogEntry = {
  id: string
  /** True when the producer marks an entry as troubleshooting detail hidden from the Run Summary. */
  diagnostic?: boolean
  /** Tracing level populated by the web server from structured station logs; also drives warning/error color. */
  level?: LogLevel
  /** Prefix-free message used by `summarizeLogs` unless 2+ distinct `collapse.example` values replace it with `collapse.message`. */
  summaryMessage?: string
  collapse?: CollapsibleLog
  /** Count of additional collapsed repeats after the first occurrence (starts at 1; applies to both WARN and ERROR). */
  repeatCount?: number
  /** Sampled distinct `collapse.example` labels and remaining count when 2+ distinct examples collapse (applies to both WARN and ERROR). */
  warningExamples?: { indexes: string[]; more: number }
  /** Monotonic per-scenario counter incremented on scenario start/end so deduplication never merges across scenarios (applies to both WARN and ERROR). */
  warningScope?: number
  timestamp: string
  source: LogSource
  /** Full diagnostic line as received, or the rewritten summary text on entries returned by `summarizeLogs`. */
  message: string
}

export type TestRunnerLogMessage = {
  message: string
  metadata?: LogMetadata
}

// `scenario_id` and `scenario_name` are present on per-scenario events but
// absent on terminal aggregate events (e.g. status `all_complete`). `message`
// is the human-readable description from the backend, optional because not
// every status carries one.
export type TestRunnerScenarioStatusMessage = {
  event_type: 'scenario_status'
  status: string
  scenario_id?: string
  scenario_name?: string
  message?: string
}

/**
 * Represents a single test result entry. Must be kept in sync with backend's ConformanceTestResult model.
 */
export type ConformanceTestResult = {
  event_type: 'conformance_test_result'
  test: string
  scenario_id: string
  timestamp: number
  // `passed` may be absent for seeded/placeholder entries before a real
  // result arrives. Incoming events from the backend will always set a
  // boolean for `passed` (validated by `isConformanceTestResult`).
  passed?: boolean | null
  comments: SunSpecComment[]
}

/**
 * Represents a comment associated with a test result. Must be kept in sync with backend's SunSpecComment model.
 */
export type SunSpecComment = {
  uid: string
  index: string // e.g AO25
  check: ConformanceCheck
  value: string
  message: string
  passed: boolean
}

// General events (discriminated union parsed at the SSE boundary).
export type TestRunnerEvent =
  | { source: LogSource; event_type: 'log'; message: TestRunnerLogMessage }
  | {
      source: LogSource
      event_type: 'status_update'
      message: TestRunnerStatusMessage
    }
  | {
      source: LogSource
      event_type: 'conformance_test_result'
      message: ConformanceTestResult
    }
  | {
      source: LogSource
      event_type: 'scenario_status'
      message: TestRunnerScenarioStatusMessage
    }

const VALID_LOG_LEVELS = new Set<string>([
  'TRACE',
  'DEBUG',
  'INFO',
  'WARN',
  'ERROR',
])

function isLogLevel(value: unknown): value is LogLevel {
  return typeof value === 'string' && VALID_LOG_LEVELS.has(value)
}

function isLogSource(value: unknown): value is LogSource {
  return isProcessName(value) || value === 'web_client'
}

function isCollapsibleLog(value: unknown): value is CollapsibleLog {
  if (typeof value !== 'object' || value === null) return false
  const obj = value as Record<string, unknown>
  return (
    typeof obj.key === 'string' &&
    typeof obj.message === 'string' &&
    typeof obj.example === 'string'
  )
}

function parseLogMessage(obj: unknown): TestRunnerLogMessage | null {
  if (typeof obj !== 'object' || obj === null) return null
  const o = obj as Record<string, unknown>
  if (typeof o.message !== 'string') return null

  const metadata: LogMetadata = {}
  if (o.diagnostic === true) metadata.diagnostic = true
  if (isLogLevel(o.level)) metadata.level = o.level
  if (typeof o.summary_message === 'string')
    metadata.summaryMessage = o.summary_message
  if (isCollapsibleLog(o.collapse)) metadata.collapse = o.collapse

  return Object.keys(metadata).length > 0
    ? { message: o.message, metadata }
    : { message: o.message }
}

export function isConformanceTestResult(
  obj: unknown,
): obj is ConformanceTestResult {
  if (typeof obj !== 'object' || obj === null) return false

  const o = obj as Record<string, unknown>
  return (
    o.event_type === 'conformance_test_result' &&
    typeof o.test === 'string' &&
    typeof o.timestamp === 'number' &&
    typeof o.passed === 'boolean' &&
    Array.isArray(o.comments)
  )
}

function isProcessStatus(value: unknown): value is ProcessStatus {
  return (
    value === 'unknown' ||
    value === 'starting' ||
    value === 'compiling' ||
    value === 'started' ||
    value === 'running' ||
    value === 'finished' ||
    value === 'error' ||
    value === 'stopped' ||
    value === 'waiting' ||
    value === 'not started' ||
    value === 'stopping'
  )
}

function isProcessName(value: unknown): value is ProcessName {
  return (
    value === 'test_runner' ||
    value === 'control_station' ||
    value === 'outstation'
  )
}

export function isStatusMessage(obj: unknown): obj is TestRunnerStatusMessage {
  if (typeof obj !== 'object' || obj === null) return false
  const o = obj as Record<string, unknown>
  return (
    o.event_type === 'status_update' &&
    isProcessStatus(o.status) &&
    isProcessName(o.process)
  )
}

export function isScenarioStatusMessage(
  obj: unknown,
): obj is TestRunnerScenarioStatusMessage {
  if (typeof obj !== 'object' || obj === null) return false
  const o = obj as Record<string, unknown>
  // `scenario_id`, `scenario_name`, and `message` are optional on the wire
  // (the terminal `all_complete` envelope omits id/name). Only validate them
  // when present; require `event_type` and `status` always.
  const idOk = o.scenario_id === undefined || typeof o.scenario_id === 'string'
  const nameOk =
    o.scenario_name === undefined || typeof o.scenario_name === 'string'
  const messageOk = o.message === undefined || typeof o.message === 'string'
  return (
    o.event_type === 'scenario_status' &&
    typeof o.status === 'string' &&
    idOk &&
    nameOk &&
    messageOk
  )
}
/**
 * Validate and narrow a raw parsed SSE JSON payload into a discriminated
 * `TestRunnerEvent`, returning `null` for unknown or malformed envelopes.
 */
export function parseTestRunnerEvent(raw: unknown): TestRunnerEvent | null {
  if (typeof raw !== 'object' || raw === null) return null
  const o = raw as Record<string, unknown>
  if (!isLogSource(o.source) || typeof o.event_type !== 'string') return null

  switch (o.event_type) {
    case 'log': {
      const message = parseLogMessage(o.message)
      return message ? { source: o.source, event_type: 'log', message } : null
    }
    case 'status_update':
      return isStatusMessage(o.message)
        ? { source: o.source, event_type: 'status_update', message: o.message }
        : null
    case 'conformance_test_result':
      return isConformanceTestResult(o.message)
        ? {
            source: o.source,
            event_type: 'conformance_test_result',
            message: o.message,
          }
        : null
    case 'scenario_status':
      return isScenarioStatusMessage(o.message)
        ? {
            source: o.source,
            event_type: 'scenario_status',
            message: o.message,
          }
        : null
    default:
      return null
  }
}
