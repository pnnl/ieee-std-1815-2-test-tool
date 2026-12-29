import { useRef, useState } from 'react'
import type { Scenario } from './scenarios'
import type {
  ConformanceTestResult,
  TestRunnerScenarioStatusMessage,
} from './types'
import { formatScenarioOutcome, formatUnexpectedResult } from './runLog'

export type RunFinishStatus = 'finished' | 'error' | 'stopped' | 'interrupted'

interface RunSessionState {
  scenarios: Scenario[]
  results: Record<string, ConformanceTestResult>
  activeScenario: Scenario | null
  warningScope: number
  completedScenarioIds: Set<string>
}

const RUN_FINISH_SUMMARIES: Record<RunFinishStatus, string> = {
  finished: 'Test run ended.',
  error: 'Test run could not start. See the setup messages above.',
  stopped: 'Test runner stopped.',
  interrupted: 'Run outcome unknown: connection to the test runner was lost.',
}

/** Create a fresh mutable run-session state for a new test run. */
function createRunSession(scenarios: Scenario[] = []): RunSessionState {
  return {
    scenarios,
    results: {},
    activeScenario: null,
    warningScope: 0,
    completedScenarioIds: new Set(),
  }
}

/**
 * Track per-run scenario progress, conformance results, and warning scopes
 * synchronously for SSE handlers while mirroring render state to React.
 */
export function useRunSession() {
  const sessionRef = useRef<RunSessionState>(createRunSession())
  const [activeScenario, setActiveScenario] = useState<Scenario | null>(null)
  const [testResults, setTestResults] = useState<
    Record<string, ConformanceTestResult>
  >({})

  /** Reset all run-session tracking and React state for a new test run. */
  function resetSession(scenarios: Scenario[]) {
    sessionRef.current = createRunSession(scenarios)
    setActiveScenario(null)
    setTestResults({})
  }

  /** Return the current warning-deduplication scope identifier. */
  function getWarningScope(): number {
    return sessionRef.current.warningScope
  }

  /** Return the enabled scenarios captured when the current run started. */
  function getRunScenarios(): Scenario[] {
    return sessionRef.current.scenarios
  }

  /** Mark a scenario terminal once and return its formatted outcome log line. */
  function endScenario(
    scenario: Scenario,
    outcome: string,
    reason?: string,
  ): string | undefined {
    const session = sessionRef.current
    if (session.completedScenarioIds.has(scenario.id)) return
    session.completedScenarioIds.add(scenario.id)
    if (session.activeScenario?.id === scenario.id) {
      session.activeScenario = null
      session.warningScope++
      setActiveScenario(null)
    }
    return formatScenarioOutcome(scenario, session.results, outcome, reason)
  }

  /** Record a conformance result and return a log line if it differs from expectations. */
  function recordConformanceResult(
    result: ConformanceTestResult,
  ): string | undefined {
    const session = sessionRef.current
    const resultKey = `${result.scenario_id}:${result.test}`
    const previous = session.results[resultKey]
    session.results = { ...session.results, [resultKey]: result }
    setTestResults(session.results)
    const scenario = session.scenarios.find(
      ({ id }) => id === result.scenario_id,
    )
    if (scenario && previous?.passed !== result.passed) {
      return formatUnexpectedResult(scenario, result)
    }
    return undefined
  }

  /** Apply a scenario lifecycle event and return any summary log line to emit. */
  function recordScenarioStatus(
    event: TestRunnerScenarioStatusMessage,
  ): string | undefined {
    const session = sessionRef.current
    const scenario = session.scenarios.find(
      ({ id }) => id === event.scenario_id,
    )
    if (!scenario) {
      if (event.status !== 'all_complete') {
        return `${event.scenario_name ? `[${event.scenario_name}] ` : ''}${event.status}${event.message ? `: ${event.message}` : ''}`
      }
      return undefined
    }
    switch (event.status) {
      case 'starting':
        session.warningScope++
        session.activeScenario = scenario
        setActiveScenario(scenario)
        return `[${scenario.name}] Starting — ${scenario.description}`
      case 'complete':
        return endScenario(scenario, 'Finished')
      case 'timeout':
        return endScenario(scenario, 'Timed out', event.message)
      case 'error':
        return endScenario(
          scenario,
          'Did not run (setup failed)',
          event.message,
        )
      default:
        return `[${scenario.name}] ${event.status}${event.message ? `: ${event.message}` : ''}`
    }
  }

  /** Finalize any active or unstarted scenarios and return terminal log lines. */
  function finishRun(status: RunFinishStatus): string[] {
    const session = sessionRef.current
    const messages: string[] = []
    if (session.activeScenario) {
      const message = endScenario(
        session.activeScenario,
        status === 'stopped' ? 'Stopped' : 'Interrupted',
      )
      if (message) messages.push(message)
    }
    for (const scenario of session.scenarios) {
      if (!session.completedScenarioIds.has(scenario.id)) {
        const message = endScenario(
          scenario,
          status === 'error'
            ? 'Did not run (run setup failed)'
            : status === 'stopped'
              ? 'Did not run (run stopped)'
              : 'No scenario outcome received',
        )
        if (message) messages.push(message)
      }
    }
    messages.push(RUN_FINISH_SUMMARIES[status])
    return messages
  }

  return {
    activeScenario,
    testResults,
    getWarningScope,
    getRunScenarios,
    resetSession,
    recordConformanceResult,
    recordScenarioStatus,
    finishRun,
  }
}
