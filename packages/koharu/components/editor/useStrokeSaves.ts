import { useCallback, useEffect, useRef } from 'react'

import type { Canvas } from '@koharu/bridge/canvas'

/**
 * Saves released strokes one after another, so that each builds on the last and none is
 * refused while another is saved or a model works on one.
 */
export function useStrokeSaves(canvas: Canvas | null) {
  const queue = useRef<Promise<unknown>>(Promise.resolve())
  const open = useRef(true)

  useEffect(() => {
    open.current = true
    return () => {
      open.current = false
    }
  }, [])

  // Runs `task` once every stroke released so far is saved. What still waits when the
  // editor closes is dropped: its page went with the project.
  const afterStrokes = useCallback(<Result>(task: () => Promise<Result>): Promise<Result> => {
    const next = queue.current.then(() => {
      if (!open.current) throw new Error('the editor is closed')
      return task()
    })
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
