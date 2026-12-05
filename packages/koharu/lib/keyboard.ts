/** What the keyboard focused, as `:focus-visible` tells when the focus arrives. Chromium makes a
 * button a click focused match it too once a key is pressed, before a shortcut hears the key. */
let keyboardFocused: EventTarget | null = null

if (typeof document !== 'undefined') {
  document.addEventListener(
    'focusin',
    ({ target }) => {
      try {
        keyboardFocused =
          target instanceof Element && target.matches(':focus-visible') ? target : null
      } catch {
        keyboardFocused = null
      }
    },
    true,
  )
}

/** Space goes to what the keyboard focused, such as a button, a check box or a switch, so a
 * shortcut on Space leaves it that. A click's focus doesn't count, so Space still pans after a
 * click on a tool's button. */
export const pressesSpace = ({ target }: Pick<KeyboardEvent, 'target'>) =>
  target === keyboardFocused

const editable = (element: Element | null) =>
  element instanceof HTMLInputElement ||
  element instanceof HTMLTextAreaElement ||
  element instanceof HTMLSelectElement ||
  (element instanceof HTMLElement && element.isContentEditable)

/** Once a key is pressed, Chromium draws the focus ring on whatever a click focused earlier, such
 * as a page, a tool or a layer row. A shortcut that handles a key calls this first, so the focus
 * a click left behind goes away with the key press. Focus the keyboard moved there and a field
 * the person is typing in stay. */
export const releasePointerFocus = () => {
  if (typeof document === 'undefined') return
  const focused = document.activeElement
  if (!(focused instanceof HTMLElement) || focused === document.body) return
  if (focused === keyboardFocused || editable(focused)) return
  focused.blur()
}
