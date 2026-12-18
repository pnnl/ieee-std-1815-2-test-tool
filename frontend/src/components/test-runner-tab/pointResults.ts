import type { ConformanceCheck, PicsProfile } from '@/api/generated'
import { flattenSection, type PointSection } from '@/profile/canonical'
import type { ConformanceTestResult } from './types'

export const POINT_CHECKS = [
  { check: 'written_to_outstation', label: 'Written to outstation' },
  { check: 'received_from_outstation', label: 'Received from outstation' },
  { check: 'expected_value', label: 'Expected value' },
  { check: 'within_profile_range', label: 'Within profile range' },
  {
    check: 'curve_readback_matches_profile',
    label: 'Curve readback matches profile',
  },
  {
    check: 'schedule_readback_matches_profile',
    label: 'Schedule readback matches profile',
  },
] as const satisfies ReadonlyArray<{ check: ConformanceCheck; label: string }>

type PointCheck = (typeof POINT_CHECKS)[number]['check']

export type PointResult = {
  passed: boolean
  messages: string[]
}

export type PointResultRow = {
  index: string
  name: string
  supportedByProfile: boolean
  checks: Partial<Record<PointCheck, PointResult>>
  expectedValueApplicable: boolean
  curveReadbackApplicable: boolean
  scheduleReadbackApplicable: boolean
}

const MULTIPLEX_SELECTOR_AI_INDICES = new Set([328, 2001, 3000])
const MULTIPLEX_SELECTOR_AO_INDICES = new Set([244, 2000, 3000])

const POINT_INDEX_PATTERN = /^(AI|AO|BI|BO)(0|[1-9]\d*)$/
const MAX_DNP3_POINT_INDEX = 65_535 // Point indices are unsigned 16-bit integers.

function isValidPointIndex(index: string): boolean {
  return (
    POINT_INDEX_PATTERN.test(index) &&
    Number(index.slice(2)) <= MAX_DNP3_POINT_INDEX
  )
}

export function buildPointResults(
  profile: PicsProfile,
  results: Record<string, ConformanceTestResult>,
): PointResultRow[] {
  const rows = new Map<string, PointResultRow>()
  const sections: PointSection[] = [
    'analog_inputs',
    'binary_inputs',
    'analog_outputs',
    'binary_outputs',
  ]

  for (const section of sections) {
    const points = flattenSection(profile, section).sort(
      (first, second) => first.point_index - second.point_index,
    )
    for (const point of points) {
      const index = `${point.kind.toUpperCase()}${point.point_index}`
      let row = rows.get(index)
      if (!row) {
        row = {
          index,
          name: point.name,
          supportedByProfile: true,
          checks: {},
          expectedValueApplicable: false,
          curveReadbackApplicable: false,
          scheduleReadbackApplicable: false,
        }
        rows.set(index, row)
      }
      if (point.kind === 'ai') {
        if (point.locator.group.startsWith('curve_')) {
          row.curveReadbackApplicable = true
        }
        if (
          point.locator.group.startsWith('schedule_') &&
          point.assoc_ao != null
        ) {
          row.scheduleReadbackApplicable = true
        }
      } else if (point.kind === 'bo') {
        row.expectedValueApplicable = true
      }
    }
  }

  const analogInputs = flattenSection(profile, 'analog_inputs').filter(
    (point) => point.kind === 'ai',
  )
  const analogInputsByIndex = new Map(
    analogInputs.map((point) => [`AI${point.point_index}`, point]),
  )
  const analogOutputs = flattenSection(profile, 'analog_outputs').filter(
    (point) => point.kind === 'ao',
  )
  const outputsByIndex = new Map(
    analogOutputs.map((point) => [`AO${point.point_index}`, point]),
  )

  for (const point of analogOutputs) {
    if (MULTIPLEX_SELECTOR_AO_INDICES.has(point.point_index)) continue
    const assocAi = point.assoc_ai
      ? analogInputsByIndex.get(point.assoc_ai)
      : undefined
    const isMultiplexedOrSelectorAi =
      assocAi != null &&
      (assocAi.locator.group.startsWith('curve_') ||
        assocAi.locator.group.startsWith('schedule_') ||
        MULTIPLEX_SELECTOR_AI_INDICES.has(assocAi.point_index))
    if (!isMultiplexedOrSelectorAi) {
      const row = rows.get(`AO${point.point_index}`)
      if (row) {
        row.expectedValueApplicable = true
      }
    }
  }

  function mergePair(
    inputIndex: string,
    outputIndex: string,
    markExpectedValue = false,
  ) {
    const inputRow = rows.get(inputIndex)
    const outputRow = rows.get(outputIndex)
    if (
      !inputRow ||
      !outputRow ||
      inputRow.index !== inputIndex ||
      outputRow.index !== outputIndex
    ) {
      return
    }
    inputRow.index = `${outputIndex} / ${inputIndex}`
    inputRow.expectedValueApplicable =
      markExpectedValue ||
      inputRow.expectedValueApplicable ||
      outputRow.expectedValueApplicable
    rows.set(outputIndex, inputRow)
  }

  for (const point of analogOutputs) {
    if (point.assoc_ai?.startsWith('AI')) {
      mergePair(point.assoc_ai, `AO${point.point_index}`)
    }
  }
  for (const point of analogInputs) {
    if (!point.assoc_ao?.startsWith('AO')) continue
    const output = outputsByIndex.get(point.assoc_ao)
    if (output && output.assoc_ai == null) {
      mergePair(`AI${point.point_index}`, point.assoc_ao)
    }
  }

  const binaryInputs = flattenSection(profile, 'binary_inputs').filter(
    (point) => point.kind === 'bi',
  )
  const binaryOutputs = flattenSection(profile, 'binary_outputs').filter(
    (point) => point.kind === 'bo',
  )
  const binaryOutputsByIndex = new Map(
    binaryOutputs.map((point) => [`BO${point.point_index}`, point]),
  )
  for (const point of binaryOutputs) {
    if (point.assoc_bi?.startsWith('BI')) {
      mergePair(point.assoc_bi, `BO${point.point_index}`, true)
    }
  }
  for (const point of binaryInputs) {
    if (!point.assoc_bo?.startsWith('BO')) continue
    const output = binaryOutputsByIndex.get(point.assoc_bo)
    if (output && output.assoc_bi == null) {
      mergePair(`BI${point.point_index}`, point.assoc_bo, true)
    }
  }

  // Unsupported can report points that are not in the submitted profile.
  const commentRows = new Map<string, PointResultRow>()
  for (const result of Object.values(results)) {
    for (const comment of result.comments) {
      const column = POINT_CHECKS.find(({ check }) => check === comment.check)
      if (!column) continue
      let row = rows.get(comment.index)
      if (!row) {
        const index = comment.index
        if (!isValidPointIndex(index)) continue
        row = commentRows.get(index)
        if (!row) {
          row = {
            index,
            name: comment.uid || index,
            supportedByProfile: false,
            checks: {},
            expectedValueApplicable: false,
            curveReadbackApplicable: false,
            scheduleReadbackApplicable: false,
          }
          commentRows.set(index, row)
        }
        if (column.check === 'curve_readback_matches_profile') {
          row.curveReadbackApplicable = true
        }
        if (column.check === 'schedule_readback_matches_profile') {
          row.scheduleReadbackApplicable = true
        }
      }
      if (column.check === 'expected_value') {
        row.expectedValueApplicable = true
      }
      const previous = row.checks[column.check]
      row.checks[column.check] = {
        passed: (previous?.passed ?? true) && comment.passed,
        messages: [
          ...(previous?.messages ?? []),
          row.index === comment.index
            ? comment.message
            : `${comment.index}: ${comment.message}`,
        ],
      }
    }
  }

  return [...new Set(rows.values()), ...commentRows.values()]
}
