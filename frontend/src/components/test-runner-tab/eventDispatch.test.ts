import { describe, it, expect, vi, type Mock } from 'vitest'
import {
  dispatchTestRunnerEvent,
  type EventDispatchCallbacks,
} from './eventDispatch'
import { parseTestRunnerEvent, type TestRunnerEvent } from './types'

type MockedCallbacks = {
  [K in keyof EventDispatchCallbacks]: Mock<
    NonNullable<EventDispatchCallbacks[K]>
  >
}

function makeCallbacks(): MockedCallbacks {
  return {
    addLog: vi.fn<EventDispatchCallbacks['addLog']>(),
    setProcessStatus: vi.fn<EventDispatchCallbacks['setProcessStatus']>(),
    recordConformanceResult:
      vi.fn<EventDispatchCallbacks['recordConformanceResult']>(),
  }
}

describe('dispatchTestRunnerEvent', () => {
  it('renders per-scenario status with scenario name prefix', () => {
    const callbacks = makeCallbacks()
    const event: TestRunnerEvent = {
      event_type: 'scenario_status',
      source: 'test_runner',
      message: {
        event_type: 'scenario_status',
        message:
          'Failed to send scenario command: Failed to write to control station stdin: Broken pipe (os error 32)',
        scenario_id: 'configuration',
        scenario_name: 'Configuration',
        status: 'error',
      },
    }

    dispatchTestRunnerEvent(event, callbacks)

    expect(callbacks.addLog).toHaveBeenCalledTimes(1)
    expect(callbacks.addLog).toHaveBeenCalledWith(
      'test_runner',
      '[Configuration] error: Failed to send scenario command: Failed to write to control station stdin: Broken pipe (os error 32)',
    )
  })

  it('renders terminal all_complete envelope without scenario_id or scenario_name', () => {
    const callbacks = makeCallbacks()
    const event: TestRunnerEvent = {
      event_type: 'scenario_status',
      source: 'test_runner',
      message: {
        event_type: 'scenario_status',
        message: 'All scenarios complete',
        status: 'all_complete',
      },
    }

    dispatchTestRunnerEvent(event, callbacks)

    expect(callbacks.addLog).toHaveBeenCalledTimes(1)
    expect(callbacks.addLog).toHaveBeenCalledWith(
      'test_runner',
      'all_complete: All scenarios complete',
    )
  })

  it('accepts arbitrary future status values without code changes', () => {
    const callbacks = makeCallbacks()
    const event: TestRunnerEvent = {
      event_type: 'scenario_status',
      source: 'test_runner',
      message: {
        event_type: 'scenario_status',
        message: 'Scenario started',
        scenario_id: 'configuration',
        scenario_name: 'Configuration',
        status: 'running',
      },
    }

    dispatchTestRunnerEvent(event, callbacks)

    expect(callbacks.addLog).toHaveBeenCalledWith(
      'test_runner',
      '[Configuration] running: Scenario started',
    )
  })

  it('falls back to status alone when scenario_status message text is missing', () => {
    const callbacks = makeCallbacks()
    const event: TestRunnerEvent = {
      event_type: 'scenario_status',
      source: 'test_runner',
      message: {
        event_type: 'scenario_status',
        scenario_id: 'configuration',
        scenario_name: 'Configuration',
        status: 'passed',
      },
    }

    dispatchTestRunnerEvent(event, callbacks)

    expect(callbacks.addLog).toHaveBeenCalledWith(
      'test_runner',
      '[Configuration] passed',
    )
  })

  it('routes log events to addLog with the event source', () => {
    const callbacks = makeCallbacks()
    const event = parseTestRunnerEvent({
      event_type: 'log',
      source: 'control_station',
      message: { event_type: 'log', message: 'hello' },
    })

    expect(event).not.toBeNull()
    dispatchTestRunnerEvent(event!, callbacks)

    expect(callbacks.addLog).toHaveBeenCalledWith('control_station', 'hello')
  })

  it('forwards structured log level, summary_message, and collapse metadata', () => {
    const callbacks = makeCallbacks()
    const collapse = {
      key: 'ao_write_failed:OutOfRange',
      message: 'Control loop: AO writes failed: OutOfRange',
      example: 'AO32',
    }
    const event = parseTestRunnerEvent({
      event_type: 'log',
      source: 'control_station',
      message: {
        event_type: 'log',
        message:
          '[stderr] 2026-12-29T23:19:20Z ERROR Control loop: AO32 write failed',
        level: 'ERROR',
        summary_message: 'Control loop: AO32 write failed',
        collapse,
      },
    })

    expect(event).not.toBeNull()
    dispatchTestRunnerEvent(event!, callbacks)

    expect(callbacks.addLog).toHaveBeenCalledWith(
      'control_station',
      '[stderr] 2026-12-29T23:19:20Z ERROR Control loop: AO32 write failed',
      {
        level: 'ERROR',
        summaryMessage: 'Control loop: AO32 write failed',
        collapse,
      },
    )
  })

  it('routes status_update events to setProcessStatus', () => {
    const callbacks = makeCallbacks()
    const event: TestRunnerEvent = {
      event_type: 'status_update',
      source: 'test_runner',
      message: {
        event_type: 'status_update',
        process: 'control_station',
        status: 'running',
      },
    }

    dispatchTestRunnerEvent(event, callbacks)

    expect(callbacks.setProcessStatus).toHaveBeenCalledWith(
      'control_station',
      'running',
    )
  })

  it('returns null from parseTestRunnerEvent on unknown or malformed envelopes', () => {
    const parsed = parseTestRunnerEvent({
      event_type: 'mystery_meat',
      source: 'test_runner',
      message: { event_type: 'mystery_meat' },
    })

    expect(parsed).toBeNull()
  })
})
