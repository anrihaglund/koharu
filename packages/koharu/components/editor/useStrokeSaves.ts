import { useCallback, useRef } from 'react'

import type { Canvas } from '@koharu/bridge/canvas'

/**
 * Saves released strokes one after another, so that each builds on the last and none is
 * refused while another is saved or a model works on one.
 */
export function useStrokeSaves(canvas: Canvas | null) {
  const queue = useRef<Promise<unknown>>(Promise.resolve())

  // Runs `task` once every stroke released so far is saved.
  const afterStrokes = useCallback(<Result>(task: () => Promise<Result>): Promise<Result> => {
    const next = queue.current.then(task)
    queue.current = next.catch(() => undefined)
    return next
  }, [])

  // `save` returns the revision that shows the stroke, or null to drop its preview at once.
  const saveStroke = useCallback(
    (stroke: number, save: () => Promise<number | null>) => {
      afterStrokes(async () => {
        let revision: number | null = null
        try {
          revision = await save()
        } finally {
          canvas?.settleStroke(stroke, revision)
        }
        // The command has reported its own failure.
      }).catch(() => undefined)
    },
    [afterStrokes, canvas],
  )

  return { afterStrokes, saveStroke }
}
