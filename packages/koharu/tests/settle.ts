import { act } from '@testing-library/react'

/** Lets updates queued while mounting land inside `act`. Base UI's scroll area measures itself one
 * microtask after it mounts, so a test that renders one and never waits must await this. */
export const settle = () => act(async () => {})
