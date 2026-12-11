import {
  scenariosForProfile,
  type PicsProfile,
  type Scenario,
} from '@/api/generated'

export type { Scenario }

export async function fetchScenarios(
  profile: PicsProfile,
): Promise<Scenario[]> {
  const { data } = await scenariosForProfile({
    body: profile,
    throwOnError: true,
  })
  return data
}
