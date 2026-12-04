import { describe, expect, it } from 'vitest'
import { getLogMessageColor } from './logColor'

describe('Test Runner log color', () => {
  it.each([
    ['[Bounds] Scenario 1/2: Some checks are expected to fail.', '#f2f6f7'],
    [
      '[Bounds] Expecting 2 conformance results: 1 expected to fail.',
      '#f2f6f7',
    ],
    ['[Bounds] Timed out after 300 seconds.', '#ffc852'],
    ['[Bounds] Cancelled while waiting for results.', '#ffc852'],
    [
      '[x] CURVE_001 (Reference Indication, partial): FAIL (expected to fail)',
      '#83d45a',
    ],
    [
      '[ ] CURVE_001 (Reference Indication, partial): PASS (expected to fail)',
      '#fc7173',
    ],
  ])('colors %s according to its meaning', (message, color) => {
    expect(getLogMessageColor(message, 'test_runner')).toBe(color)
  })
})
