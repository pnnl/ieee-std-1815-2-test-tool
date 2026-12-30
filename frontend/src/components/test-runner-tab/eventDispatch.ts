import type {
  ConformanceTestResult,
  LogMetadata,
  LogSource,
  ProcessName,
  ProcessStatus,
  TestRunnerEvent,
  TestRunnerScenarioStatusMessage,
} from './types'

export interface EventDispatchCallbacks {
  addLog: (source: LogSource, message: string, metadata?: LogMetadata) => void
  recordScenarioStatus?: (message: TestRunnerScenarioStatusMessage) => void
  setProcessStatus: (process: ProcessName, status: ProcessStatus) => void
  recordConformanceResult: (result: ConformanceTestResult) => void
}

/**
 * Format a scenario_status message as a single log line. Both `scenario_id`
 * and `scenario_name` may be absent (e.g. for the terminal `all_complete`
 * envelope), so the formatter keys on `status` and prefixes with the
 * scenario name only when present.
 *
 * Examples:
 *   { status: 'error', scenario_name: 'Configuration', message: 'Broken pipe' }
 *     -> '[Configuration] error: Broken pipe'
 *   { status: 'all_complete', message: 'All scenarios complete' }
 *     -> 'all_complete: All scenarios complete'
 *   { status: 'passed', scenario_name: 'Configuration' }
 *     -> '[Configuration] passed'
 */
function formatScenarioStatusLog(
  message: TestRunnerScenarioStatusMessage,
): string {
  const prefix = message.scenario_name ? `[${message.scenario_name}] ` : ''
  const body = message.message
    ? `${message.status}: ${message.message}`
    : message.status
  return `${prefix}${body}`
}

/** Route a validated SSE event to the appropriate state callback. */
export function dispatchTestRunnerEvent(
  eventData: TestRunnerEvent,
  callbacks: EventDispatchCallbacks,
): void {
  switch (eventData.event_type) {
    case 'log':
      if (eventData.message.metadata) {
        callbacks.addLog(
          eventData.source,
          eventData.message.message,
          eventData.message.metadata,
        )
      } else {
        callbacks.addLog(eventData.source, eventData.message.message)
      }
      return
    case 'status_update':
      callbacks.setProcessStatus(
        eventData.message.process,
        eventData.message.status,
      )
      return
    case 'conformance_test_result':
      callbacks.recordConformanceResult(eventData.message)
      return
    case 'scenario_status':
      if (callbacks.recordScenarioStatus) {
        callbacks.recordScenarioStatus(eventData.message)
      } else {
        callbacks.addLog(
          'test_runner',
          formatScenarioStatusLog(eventData.message),
        )
      }
      return
  }
}
