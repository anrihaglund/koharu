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
