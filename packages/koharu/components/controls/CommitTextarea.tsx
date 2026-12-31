'use client'

import { useEffect, useRef, useState, type ComponentProps } from 'react'

import { Textarea } from '@koharu/ui/components/textarea'

type CommitTextareaProps = Omit<ComponentProps<typeof Textarea>, 'value' | 'onChange'> & {
  value: string
  delay?: number
  onCommit: (value: string) => void
}

export function CommitTextarea({ value, delay = 360, onCommit, ...props }: CommitTextareaProps) {
  const [draft, setDraft] = useState(value)
  const timer = useRef<number | null>(null)
  const composing = useRef(false)
  // What the document holds, or will once the last commit lands.
  const external = useRef(value)
  const pending = useRef<(() => void) | null>(null)

  useEffect(() => {
    external.current = value
    if (!composing.current && timer.current === null) setDraft(value)
  }, [value])

  // A field can go away without losing focus, as when the selection changes under it.
  useEffect(() => () => pending.current?.(), [])

  const commit = (next: string) => {
    if (timer.current !== null) window.clearTimeout(timer.current)
    timer.current = null
    pending.current = null
    if (next === external.current) return
    external.current = next
    onCommit(next)
  }

  const schedule = (next: string) => {
    if (timer.current !== null) window.clearTimeout(timer.current)
    pending.current = () => commit(next)
    timer.current = window.setTimeout(() => commit(next), delay)
  }

  return (
    <Textarea
      {...props}
      value={draft}
      onChange={(event) => {
        const next = event.currentTarget.value
        setDraft(next)
        if (!composing.current) schedule(next)
      }}
      onCompositionStart={() => {
        composing.current = true
      }}
      onCompositionEnd={(event) => {
        composing.current = false
        const next = event.currentTarget.value
        setDraft(next)
        schedule(next)
      }}
      onBlur={() => commit(draft)}
    />
  )
}
