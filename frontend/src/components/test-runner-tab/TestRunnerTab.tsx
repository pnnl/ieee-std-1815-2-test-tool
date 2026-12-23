import { useState, useRef, useEffect } from 'react'
import { Group, Panel, Separator } from 'react-resizable-panels'
import {
  ConformanceTestResult,
  LogSource,
  TestRunnerEvent,
  ProcessName,
  ProcessStatus,
  ProcessStatusMap,
  LogEntry,
  TestRunnerScenarioStatusMessage,
  isStatusMessage,
} from './types'
import {
  formatLogAnnotation,
  formatScenarioOutcome,
  formatUnexpectedResult,
  summarizeLogs,
} from './runLog'
import { dispatchTestRunnerEvent } from './eventDispatch'
import { formatLogsForDownload, getSourceLabel } from './downloadLogs'
import { triggerBundleDownload } from './exportBundle'
import { Clipboard, Download, ListVideo, Square, X } from 'lucide-react'
import styles from './TestRunnerTab.module.css'
import {
  type Preferences,
  type DeviceUnderTest,
  savePreferences,
  isReferenceOutstation,
} from '../../utils/preferences'

const PROCESS_STATUS_CLASSES: Partial<Record<ProcessStatus, string>> = {
  stopped: styles.statusStopped,
  unknown: styles.statusUnknown,
  starting: styles.statusStarting,
  compiling: styles.statusCompiling,
  started: styles.statusStarted,
  running: styles.statusRunning,
  finished: styles.statusFinished,
  error: styles.statusError,
}
import type { PicsProfile } from '@/api/generated'
import { toast } from 'sonner'
import TestResultsTree from './TestResultsTree'
import PointResultsTable from './PointResultsTable'
import { type Scenario, fetchScenarios } from './scenarios'
import { Button } from '../ui/button'
import { Input } from '../ui/input'

const START_TEST_RUN_LABEL = 'Start Test Run'

interface TestRunnerTabProps {
  profileData: PicsProfile
  preferences: Preferences
  currentProfileName?: string | null
}

function TestRunnerTab({
  profileData,
  preferences,
  currentProfileName = null,
}: TestRunnerTabProps) {
  const referenceOutstation = isReferenceOutstation(preferences.outstationIp)
  const [processStatuses, setProcessStatuses] = useState<ProcessStatusMap>(
    new Map([
      ['test_runner', 'not started'],
      ['control_station', 'not started'],
      ['outstation', 'not started'],
    ]),
  )
  const [jobId, setJobId] = useState<string | null>(null)
  const [logs, setLogs] = useState<LogEntry[]>([])
  const [logStart, setLogStart] = useState(0)
  const [showDiagnostics, setShowDiagnostics] = useState(false)
  const [activeScenario, setActiveScenario] = useState<Scenario | null>(null)
  const warningScope = useRef(0)
  const activeScenarioRef = useRef<Scenario | null>(null)
  const scenarioTerminals = useRef(new Set<string>())
  const runScenarios = useRef<Scenario[]>([])
  const resultsRef = useRef<Record<string, ConformanceTestResult>>({})
  const [logFilter, setLogFilter] = useState('')
  const [selectedSources, setSelectedSources] = useState<Set<LogSource>>(
    new Set(),
  )
  const [isStopping, setIsStopping] = useState(false)
  const [isConnecting, setIsConnecting] = useState(false)
  const eventSourceRef = useRef<EventSource | null>(null)
  const logContainerRef = useRef<HTMLDivElement | null>(null)
  const logIdCounterRef = useRef(0)
  const [testResults, setTestResults] = useState<
    Record<string, ConformanceTestResult>
  >({})
  const [scenarios, setScenarios] = useState<Scenario[]>([])
  const [enabledScenarios, setEnabledScenarios] = useState<
    Record<string, boolean>
  >(() => {
    return { ...preferences.enabledScenarios }
  })
  const [deviceUnderTest] = useState<DeviceUnderTest>(
    preferences.deviceUnderTest ?? 'outstation',
  )

  const LOG_SOURCES: LogSource[] = [
    'test_runner',
    'control_station',
    'outstation',
    'web_client',
  ]

  const toggleSource = (source: LogSource) => {
    const newSelected = new Set(selectedSources)
    if (newSelected.has(source)) {
      newSelected.delete(source)
    } else {
      newSelected.add(source)
    }
    setSelectedSources(newSelected)
  }

  const normalizedLogFilter = logFilter.toLowerCase()
  const visibleLogs = logs.slice(logStart)
  const filteredLogs = (
    showDiagnostics ? visibleLogs : summarizeLogs(visibleLogs)
  ).filter(
    (log) =>
      (selectedSources.size === 0 || selectedSources.has(log.source)) &&
      log.message.toLowerCase().includes(normalizedLogFilter),
  )

  function setProcessStatus(process: ProcessName, status: ProcessStatus) {
    setProcessStatuses((prev: ProcessStatusMap) => {
      const next = new Map(prev)
      next.set(process, status)
      return next
    })
  }

  // Auto-scroll to bottom when new logs arrive
  useEffect(() => {
    if (logContainerRef.current) {
      logContainerRef.current.scrollTop = logContainerRef.current.scrollHeight
    }
  }, [logs])

  useEffect(() => {
    let cancelled = false
    fetchScenarios(profileData)
      .then((fetched) => {
        if (cancelled) return
        setScenarios(fetched)
        setEnabledScenarios((prev) => {
          const defaults = Object.fromEntries(fetched.map((s) => [s.id, true]))
          return { ...defaults, ...prev }
        })
      })
      .catch((error) => {
        if (cancelled) return
        toast.error(
          'Failed to load scenarios: ' +
            (error instanceof Error ? error.message : 'Unknown error'),
        )
      })
    return () => {
      cancelled = true
    }
  }, [profileData])

  // Cleanup on unmount
  useEffect(() => {
    return () => {
      if (eventSourceRef.current) {
        eventSourceRef.current.close()
      }
    }
  }, [])

  const handleStart = async () => {
    if (!profileData) {
      toast.warning('Please load a profile before starting the test runner')
      return
    }

    if (!Object.values(enabledScenarios).some(Boolean)) {
      toast.warning(
        'Select at least one scenario before starting the test runner',
      )
      return
    }

    setIsConnecting(true)
    setLogs([])
    setLogStart(0)
    setJobId(null)
    logIdCounterRef.current = 0
    setTestResults({})
    resultsRef.current = {}
    setActiveScenario(null)
    activeScenarioRef.current = null
    warningScope.current = 0
    scenarioTerminals.current.clear()
    runScenarios.current = scenarios.filter(
      ({ id }) => enabledScenarios[id] === true,
    )
    setProcessStatus('test_runner', 'starting')

    try {
      // Automated scenarios run through the local reference control station.
      const controlStationConfig = {
        use_reference_control_station: true,
      }

      // Loopback selects the reference outstation; other IPs select an external one.
      const outstationConfig = {
        use_reference_outstation: referenceOutstation,
        ip_address: preferences.outstationIp,
        port: preferences.outstationPort,
      }

      const response = await fetch('/api/jobs', {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
        },
        body: JSON.stringify({
          control_station_config: controlStationConfig,
          outstation_config: outstationConfig,
          profile: profileData,
          scenario_ids: Object.entries(enabledScenarios)
            .filter(([, enabled]) => enabled)
            .map(([id]) => id),
          device_under_test: deviceUnderTest,
        }),
      })

      if (!response.ok) {
        toast.error('Failed to start test runner: ' + response.statusText)
        throw new Error('Failed to create job')
      }

      const data = await response.json()
      const newJobId = data.job_id
      setJobId(newJobId)

      // Connect to SSE stream
      const eventSource = new EventSource(`/api/jobs/${newJobId}/events`)
      eventSourceRef.current = eventSource

      eventSource.onopen = () => {
        setProcessStatus('test_runner', 'started')
        setIsConnecting(false)
        addLog('web_client', 'Connected to test runner.')
      }

      eventSource.onmessage = (event) => {
        try {
          const eventData: TestRunnerEvent = JSON.parse(event.data)
          handleEvent(eventData)

          if (
            eventData.event_type === 'status_update' &&
            isStatusMessage(eventData.message) &&
            eventData.message.process === 'test_runner'
          ) {
            const { status } = eventData.message
            if (
              status === 'finished' ||
              status === 'error' ||
              status === 'stopped'
            ) {
              finishRun(status)
              eventSource.close()
              eventSourceRef.current = null
              setIsConnecting(false)
            }
          }
        } catch (e) {
          console.error('Failed to parse event:', e)
        }
      }

      eventSource.onerror = (event: Event) => {
        console.error('SSE error:', event)
        // Close immediately on error to prevent unwanted reconnection loops
        eventSource.close()
        const connectionState =
          eventSource.readyState === EventSource.CONNECTING
            ? 'reconnecting'
            : eventSource.readyState === EventSource.CLOSED
              ? 'closed'
              : 'open'
        addLog(
          'web_client',
          `Test-runner event stream failed (connection state: ${connectionState}; your internet connection: ${navigator.onLine}).`,
        )
        eventSourceRef.current = null
        setIsConnecting(false)
        setProcessStatus('test_runner', 'error')
        finishRun('interrupted')
      }
    } catch (error) {
      const errorMessage =
        error instanceof Error ? error.message : 'Unknown error'
      toast.error('Error starting test runner: ' + errorMessage)
      setIsConnecting(false)
      setProcessStatus('test_runner', 'error')
      addLog('test_runner', `Setup failed: ${errorMessage}`)
      finishRun('error')
    }
  }

  const handleEvent = (eventData: TestRunnerEvent) => {
    dispatchTestRunnerEvent(eventData, {
      addLog,
      recordScenarioStatus,
      setProcessStatus,
      recordConformanceResult: (result) => {
        const resultKey = `${result.scenario_id}:${result.test}`
        const previous = resultsRef.current[resultKey]
        resultsRef.current = { ...resultsRef.current, [resultKey]: result }
        setTestResults(resultsRef.current)
        const scenario = runScenarios.current.find(
          ({ id }) => id === result.scenario_id,
        )
        if (scenario && previous?.passed !== result.passed) {
          const message = formatUnexpectedResult(scenario, result)
          if (message) addLog('test_runner', message)
        }
      },
      warnUnknown: (data) => {
        console.warn('Unknown event type or malformed message:', data)
      },
    })
  }

  function addLog(source: LogSource, message: string, diagnostic?: boolean) {
    const timestamp = new Date().toLocaleTimeString()
    const id = `${Date.now()}-${logIdCounterRef.current++}`
    const entry = {
      id,
      timestamp,
      source,
      message,
      ...(warningScope.current ? { warningScope: warningScope.current } : {}),
      ...(diagnostic ? { diagnostic } : {}),
    }
    setLogs((prev) => [...prev, entry])
  }

  function endScenario(scenario: Scenario, outcome: string, reason?: string) {
    if (scenarioTerminals.current.has(scenario.id)) return
    scenarioTerminals.current.add(scenario.id)
    if (activeScenarioRef.current?.id === scenario.id) {
      activeScenarioRef.current = null
      warningScope.current++
      setActiveScenario(null)
    }
    addLog(
      'test_runner',
      formatScenarioOutcome(scenario, resultsRef.current, outcome, reason),
    )
  }

  function recordScenarioStatus(event: TestRunnerScenarioStatusMessage) {
    const scenario = runScenarios.current.find(
      ({ id }) => id === event.scenario_id,
    )
    if (!scenario) {
      if (event.status !== 'all_complete') {
        addLog(
          'test_runner',
          `${event.scenario_name ? `[${event.scenario_name}] ` : ''}${event.status}${event.message ? `: ${event.message}` : ''}`,
        )
      }
      return
    }
    switch (event.status) {
      case 'starting':
        warningScope.current++
        activeScenarioRef.current = scenario
        setActiveScenario(scenario)
        addLog(
          'test_runner',
          `[${scenario.name}] Starting — ${scenario.description}`,
        )
        break
      case 'complete':
        endScenario(scenario, 'Finished')
        break
      case 'timeout':
        endScenario(scenario, 'Timed out', event.message)
        break
      case 'error':
        endScenario(scenario, 'Did not run (setup failed)', event.message)
        break
      default:
        addLog(
          'test_runner',
          `[${scenario.name}] ${event.status}${event.message ? `: ${event.message}` : ''}`,
        )
    }
  }

  function finishRun(status: 'finished' | 'error' | 'stopped' | 'interrupted') {
    const active = activeScenarioRef.current
    if (active)
      endScenario(active, status === 'stopped' ? 'Stopped' : 'Interrupted')
    for (const scenario of runScenarios.current) {
      if (!scenarioTerminals.current.has(scenario.id)) {
        endScenario(
          scenario,
          status === 'error'
            ? 'Did not run (run setup failed)'
            : status === 'stopped'
              ? 'Did not run (run stopped)'
              : 'No scenario outcome received',
        )
      }
    }
    const summary = {
      finished: 'Test run ended.',
      error: 'Test run could not start. See the setup messages above.',
      stopped: 'Test runner stopped.',
      interrupted:
        'Run outcome unknown: connection to the test runner was lost.',
    }
    addLog('test_runner', summary[status])
  }

  const handleStop = async () => {
    setIsStopping(true)
    setProcessStatus('test_runner', 'stopping')

    try {
      const response = await fetch(`/api/jobs/${jobId}`, {
        method: 'DELETE',
      })

      if (!response.ok) throw new Error('Failed to stop job')
      setProcessStatus('test_runner', 'stopped')
      setProcessStatus('control_station', 'stopped')
      setProcessStatus('outstation', 'stopped')
      if (eventSourceRef.current) finishRun('stopped')
    } catch (error) {
      if (eventSourceRef.current) setProcessStatus('test_runner', 'running')
      const message =
        'Error stopping job: ' +
        (error instanceof Error ? error.message : 'Unknown error')
      addLog('test_runner', message)
      toast.error(message)
      setIsStopping(false)
      return
    }
    eventSourceRef.current?.close()
    eventSourceRef.current = null
    setIsConnecting(false)
    setIsStopping(false)
  }

  // Derived runner state: hoisted above the handlers so handleToggleTestRun,
  // handleDownload, and the JSX return block all share one derived value.
  const runnerStatus = processStatuses.get('test_runner') || 'unknown'
  const runnerActive =
    runnerStatus === 'running' ||
    runnerStatus === 'starting' ||
    runnerStatus === 'started'
  const canDownload =
    Object.keys(testResults).length > 0 ||
    ['finished', 'error', 'stopped'].includes(runnerStatus)

  const handleToggleTestRun = async () => {
    if (runnerActive || isConnecting) {
      await handleStop()
    } else {
      await handleStart()
    }
  }

  const handleCopyLogs = () => {
    // Guard against a race where React state has not flushed the empty state yet.
    if (filteredLogs.length === 0) return
    // Serialize the on-screen filtered view so Copy matches what the user sees.
    const logText = formatLogsForDownload(filteredLogs)
    navigator.clipboard
      .writeText(logText)
      .then(() => {
        toast.success('Logs copied to clipboard')
      })
      .catch((error) => {
        toast.error(
          'Failed to copy logs: ' +
            (error instanceof Error ? error.message : 'Unknown error'),
        )
      })
  }

  const handleClearLogs = () => {
    setLogStart(logs.length)
  }

  const handleDownload = () => {
    if (!canDownload) return
    try {
      triggerBundleDownload({
        scenarios: runScenarios.current,
        results: testResults,
        logs: summarizeLogs(logs),
        diagnosticLogs: logs,
        profileData,
        profileName: currentProfileName,
        jobId,
        deviceUnderTest,
        hasStarted: runnerStatus !== 'not started',
      })
    } catch (error) {
      toast.error(
        'Failed to download bundle: ' +
          (error instanceof Error ? error.message : 'Unknown error'),
      )
    }
  }

  const getSourceClass = (source: LogSource) => {
    switch (source) {
      case 'control_station':
        return styles.logSourceControlStation
      case 'outstation':
        return styles.logSourceOutstation
      case 'test_runner':
        return styles.logSourceTestRunner
      case 'web_client':
        return styles.logSourceWebClient
    }
  }

  const renderedStatuses = []
  const processLabels: Record<ProcessName, string> = {
    test_runner: 'Test Runner',
    control_station: 'Reference Control Station',
    outstation: referenceOutstation
      ? 'Reference Outstation'
      : 'External Outstation',
  }
  const outstationEndpoint = `${referenceOutstation ? '127.0.0.1' : preferences.outstationIp}:${preferences.outstationPort}`
  const processDescriptions: Partial<Record<ProcessName, string>> = {
    control_station: 'Starts automatically for each run',
    outstation: referenceOutstation
      ? `Starts automatically · ${outstationEndpoint}`
      : outstationEndpoint,
  }

  for (const [processName, processStatus] of processStatuses.entries()) {
    const externalOutstation =
      processName === 'outstation' && !referenceOutstation
    const statusClass = externalOutstation
      ? styles.statusUnknown
      : (PROCESS_STATUS_CLASSES[processStatus] ?? '')
    renderedStatuses.push(
      <div key={processName}>
        <div className={styles.statusRow}>
          <span className={styles.statusLabel}>
            {processLabels[processName]}
            {statusClass && (
              <span
                aria-hidden="true"
                className={`${styles.statusIndicator} ${statusClass}`}
              />
            )}
          </span>
          <span className={styles.statusText}>
            {externalOutstation ? 'user-managed' : processStatus}
          </span>
        </div>
        {processDescriptions[processName] && (
          <p className={styles.statusDescription}>
            {processDescriptions[processName]}
          </p>
        )}
      </div>,
    )
  }

  const startIcon = runnerActive ? (
    <Square size={16} aria-hidden="true" />
  ) : (
    <ListVideo size={24} aria-hidden="true" />
  )

  const getLogMessageColor = ({ message, severity }: LogEntry) => {
    if (severity === 'warning') return '#ffc852'

    // The runner's marker accounts for expected failures; honor it before
    // checking status words or diagnostic text in the message.
    if (message.startsWith('[x] ')) {
      return '#83d45a'
    }
    if (message.startsWith('[ ] ')) {
      return '#fc7173'
    }
    if (/^[A-Z][A-Z0-9_]*: PASS\b/.test(message)) {
      return '#83d45a'
    }

    if (message.includes('✓')) {
      return '#83d45a' // Green for success
    } else if (
      message.includes('✗') ||
      message.toLowerCase().includes('error') ||
      message.toLowerCase().includes('fail') ||
      message.toLowerCase().includes('panic')
    ) {
      return '#fc7173' // Red for errors
    } else if (message.toLowerCase().includes('warn')) {
      return '#ffc852' // Orange for warnings
    } else if (message.toLowerCase().includes('success')) {
      return '#81ff43' // Green for success
    }

    return '#f2f6f7'
  }

  return (
    <div className={styles.testRunnerTab}>
      <Group className={styles.testRunnerBody} orientation="horizontal">
        <Panel
          id="test-runner-results"
          defaultSize="400px"
          minSize="250px"
          groupResizeBehavior="preserve-pixel-size"
        >
          <aside className={styles.testRunnerSidebar}>
            <div className={styles.jobInfo}>
              <div
                className={styles.statusList}
                aria-label="Test station status"
                aria-live="polite"
              >
                {renderedStatuses}
              </div>
              <p className={styles.statusHint}>
                Configure the outstation in Settings.
              </p>
            </div>

            <div className={styles.dutSection}>
              <span className={styles.dutLabel}>
                Device Under Test: outstation
              </span>
            </div>

            <div className={styles.testRunnerControls}>
              <button
                className={`${styles.btn} ${styles.startStopButton} ${runnerActive ? styles.btnDanger : styles.btnSuccess}`}
                onClick={handleToggleTestRun}
                disabled={isConnecting || isStopping}
                aria-label={
                  runnerActive ? 'Stop test run' : START_TEST_RUN_LABEL
                }
                aria-pressed={runnerActive}
              >
                {startIcon}&nbsp;&nbsp;&nbsp;
                {runnerActive ? 'Stop Test Run' : START_TEST_RUN_LABEL}
              </button>
            </div>

            {scenarios.length > 0 && (
              <TestResultsTree
                scenarios={scenarios}
                results={testResults}
                hasStarted={runnerActive}
                enabledScenarios={enabledScenarios}
                onToggleScenario={(id) =>
                  setEnabledScenarios((prev) => {
                    const updated = { ...prev, [id]: !prev[id] }
                    savePreferences({
                      ...preferences,
                      enabledScenarios: updated,
                    })
                    return updated
                  })
                }
                onSetAllScenarios={(enabled) =>
                  setEnabledScenarios(() => {
                    const updated = Object.fromEntries(
                      scenarios.map((scenario) => [scenario.id, enabled]),
                    )
                    savePreferences({
                      ...preferences,
                      enabledScenarios: updated,
                    })
                    return updated
                  })
                }
              />
            )}
          </aside>
        </Panel>

        <Separator
          className={styles.resizeHandle}
          aria-label="Resize test results and logs"
          title="Drag to resize test results and logs"
        />
        <Panel id="test-runner-logs" minSize="250px">
          <div className={styles.testRunnerLogs}>
            {deviceUnderTest === 'outstation' && (
              <PointResultsTable
                key={jobId}
                profile={profileData}
                results={testResults}
                scenarios={scenarios}
              />
            )}
            <div className={styles.logControls}>
              <div className={styles.logFilterGroup}>
                <span className={styles.filterLabel}>Filter:</span>
                {LOG_SOURCES.map((source) => (
                  <button
                    key={source}
                    className={`${styles.logFilterBtn} ${getSourceClass(source)} ${selectedSources.has(source) ? styles.active : ''}`}
                    onClick={() => toggleSource(source)}
                  >
                    {getSourceLabel(source)}
                  </button>
                ))}
              </div>
              <Input
                type="search"
                aria-label="Filter log messages"
                placeholder="Filter messages (case-insensitive)…"
                className="h-8 w-full sm:w-72"
                value={logFilter}
                onChange={(event) => setLogFilter(event.target.value)}
              />
              <Button
                variant="outline"
                size="xs"
                onClick={() => setShowDiagnostics(!showDiagnostics)}
              >
                {showDiagnostics
                  ? 'Hide full diagnostics'
                  : 'Show full diagnostics'}
              </Button>
              <span style={{ display: 'flex', gap: '8px' }}>
                <Button
                  variant="outline"
                  size="xs"
                  onClick={handleCopyLogs}
                  disabled={filteredLogs.length === 0}
                >
                  <Clipboard aria-hidden="true" /> Copy Logs
                </Button>
                <Button
                  variant="outline"
                  size="xs"
                  onClick={handleDownload}
                  disabled={!canDownload}
                >
                  <Download aria-hidden="true" /> Download
                </Button>
                <Button
                  variant="outline"
                  size="xs"
                  onClick={handleClearLogs}
                  disabled={visibleLogs.length === 0}
                >
                  <X aria-hidden="true" /> Clear Logs
                </Button>
              </span>
            </div>
            {activeScenario && (
              <p>
                [{activeScenario.name}]{' '}
                {
                  activeScenario.expected_tests.filter(
                    ({ test_id }) =>
                      testResults[`${activeScenario.id}:${test_id}`],
                  ).length
                }
                /{activeScenario.expected_tests.length} results received
              </p>
            )}
            <div className={styles.logContainer} ref={logContainerRef}>
              {visibleLogs.length === 0 ? (
                <div className={styles.logEmpty}>
                  <p>
                    No logs yet. Click &quot;{START_TEST_RUN_LABEL}&quot; to
                    begin the test runner.
                  </p>
                </div>
              ) : filteredLogs.length === 0 ? (
                <div className={styles.logEmpty}>
                  <p>No logs match the selected filters.</p>
                </div>
              ) : (
                filteredLogs.map((log) => {
                  const annotation = formatLogAnnotation(log)
                  return (
                    <div
                      key={log.id}
                      className={`${styles.logEntry} ${getSourceClass(log.source)}`}
                    >
                      <span className={styles.logTimestamp}>
                        {log.timestamp}
                      </span>{' '}
                      <span
                        className={`${styles.logSource} ${getSourceClass(log.source)}`}
                      >
                        [{getSourceLabel(log.source)}]
                      </span>{' '}
                      <span
                        style={{ color: getLogMessageColor(log) }}
                        className={styles.logMessage}
                      >
                        {log.message}
                      </span>
                      {annotation ? (
                        <>
                          {' '}
                          <span
                            className={styles.logAnnotation}
                            title="Added by the test runner"
                          >
                            [{annotation}]
                          </span>
                        </>
                      ) : null}
                    </div>
                  )
                })
              )}
            </div>
          </div>
        </Panel>
      </Group>
    </div>
  )
}

export default TestRunnerTab
