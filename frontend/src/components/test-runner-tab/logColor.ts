import type { LogSource } from './types'

export function getLogMessageColor(message: string, source: LogSource) {
  // The runner's marker accounts for expected failures; honor it before
  // checking status words or diagnostic text in the message.
  if (message.startsWith('[x] ')) {
    return '#83d45a'
  }
  if (message.startsWith('[ ] ')) {
    return '#fc7173'
  }
  if (/^[A-Z][A-Z0-9_]*(?: \([^)]*\))?: PASS\b/.test(message)) {
    return '#83d45a'
  }

  if (source === 'test_runner') {
    if (/^\[[^\]]+\] (Scenario \d+\/|Expecting )/.test(message)) {
      return '#f2f6f7'
    }
    if (
      /^(?:\[[^\]]+\] )?(?:Timed out|Cancelled|Test run cancelled)\b/i.test(
        message,
      ) ||
      /^Scenario summary:.*\b[1-9]\d* timed out\b/.test(message)
    ) {
      return '#ffc852'
    }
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
