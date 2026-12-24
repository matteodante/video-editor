/** Whether a key pressed on `target` edits text, so it is no shortcut. */
export function isTextField(target: unknown): boolean {
  const element = target as Partial<Element> | null | undefined
  return Boolean(element?.closest?.('input, textarea, [contenteditable="true"]'))
}
